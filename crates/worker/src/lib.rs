//! Worker protocol (`instaconvert.exe --worker`).
//!
//! stdin : one JSON line ([`Request`]), then the raw file bytes until EOF.
//! stdout: frames `[u32 LE length][bytes]`: zero or more JSON
//!         `Response::Progress` frames (typed [`Progress`]: `start`, then `page`s),
//!         then one final JSON [`Response`] (ok / error / probe), then the page
//!         images (8-bit grayscale PNG) actually used.
//!
//! The parent treats everything on stdout as hostile (the worker parses untrusted
//! bytes): progress must parse as [`Progress`] (unknown fields refused) and pass
//! [`ProgressGate`] (one `start` first, page indexes in range and unique, size
//! caps); frames are capped in size ([`MAX_PROGRESS_FRAME`], [`MAX_FRAME`]),
//! number ([`MAX_FRAMES`]) and total bytes ([`MAX_OUTPUT`]); page images must be
//! PNGs and no more than the document's pages. A violation kills the worker
//! and the conversion fails with `internal` (or `too_big` for the byte cap).
//! The worker opens no files and no sockets: the parent starts it with
//! `platform::sandbox::spawn` (AppContainer without capabilities + Job object:
//! kill-on-close, memory cap, no children; see that module for the fallback).
//! The password arrives only on stdin and is never logged or stored.
//!
//! A [`Probe`] request makes the worker *try* forbidden things (connect a
//! socket, read/write a user file, start a process) and report what happened:
//! `--selftest` and `crates/app/tests/sandbox.rs` use it to prove the sandbox.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use model::{Document, Mode, Source};
use serde::{Deserialize, Serialize};
use sha2::Digest;

pub const ARG: &str = "--worker";

/// The GUI-free worker exe next to the app: `<dir>\instaconvert-worker.exe`
/// (`model::ids::WORKER_EXE`; no `.exe` off Windows). The app spawns only this,
/// by full path; `instaconvert.exe --worker` stays accepted but is never used.
pub fn worker_exe_in(dir: &Path) -> PathBuf {
    let stem = model::ids::WORKER_EXE.trim_end_matches(".exe");
    dir.join(format!("{stem}{}", std::env::consts::EXE_SUFFIX))
}
/// Largest input accepted (bytes).
pub const MAX_INPUT: usize = 512 * 1024 * 1024;
/// One progress event.
pub const MAX_PROGRESS_FRAME: usize = 4 * 1024 * 1024;
/// The final answer or one page image.
pub const MAX_FRAME: usize = 256 * 1024 * 1024;
/// All of the worker's output together: [`OUTPUT_BASE`] until the worker says
/// how many pages there are, then [`OUTPUT_PER_PAGE`] per page on top, at most
/// [`MAX_OUTPUT`].
pub const MAX_OUTPUT: usize = 2 * 1024 * 1024 * 1024;
pub const OUTPUT_BASE: usize = 64 * 1024 * 1024;
pub const OUTPUT_PER_PAGE: usize = 4 * 1024 * 1024;
/// Wall-clock limit: a base for start-up and decoding, plus this much per page
/// once the worker has said how many pages there are, at most [`MAX_RUN_MS`].
pub const BASE_RUN_MS: u64 = 120_000;
pub const PER_PAGE_MS: u64 = 60_000;
pub const MAX_RUN_MS: u64 = 8 * 60 * 60_000;
/// A page image's longest side (what `pdf` renders at most).
pub const MAX_PAGE_SIDE: u32 = pdf::MAX_SIDE_PX;

/// The total output allowed once the worker reported `pages`.
pub fn output_cap(pages: u32) -> usize {
    OUTPUT_BASE.saturating_add(OUTPUT_PER_PAGE.saturating_mul(pages as usize)).min(MAX_OUTPUT)
}

/// The wall-clock limit once the worker reported `pages`.
pub fn run_limit_ms(base: u64, pages: u32) -> u64 {
    base.saturating_add(PER_PAGE_MS.saturating_mul(pages as u64)).min(MAX_RUN_MS)
}

#[cfg(test)]
thread_local! {
    // Per test thread, so a short deadline in one test never affects another.
    static TEST_BASE_RUN_MS: std::cell::Cell<u64> = const { std::cell::Cell::new(BASE_RUN_MS) };
}

fn base_run_ms() -> u64 {
    #[cfg(test)]
    return TEST_BASE_RUN_MS.with(|c| c.get());
    #[cfg(not(test))]
    BASE_RUN_MS
}
/// Pages the worker may report (pdf::MAX_PAGES).
pub const MAX_PAGES: u32 = pdf::MAX_PAGES as u32;
/// start + one page event and one image per page + the answer.
pub const MAX_FRAMES: usize = 2 + 2 * pdf::MAX_PAGES;
const MAX_EVENT_ROWS: usize = 20_000;
const MAX_EVENT_COLUMNS: usize = 64;
const MAX_EVENT_TEXT: usize = 2048;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    /// File name only.
    pub name: Option<String>,
    pub mode: Mode,
    #[serde(default)]
    pub password: Option<String>,
    /// Sandbox self-test instead of a conversion.
    #[serde(default)]
    pub probe: Option<Probe>,
}

/// Things a sandboxed worker must NOT be able to do.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Probe {
    /// `host:port` to connect to (e.g. a listener the parent opened on 127.0.0.1).
    #[serde(default)]
    pub connect: Option<String>,
    /// A file of the user's to open for reading.
    #[serde(default)]
    pub read_file: Option<String>,
    /// A file to create.
    #[serde(default)]
    pub write_file: Option<String>,
    /// Start `cmd.exe /c exit 0` (or `/bin/true`).
    #[serde(default)]
    pub spawn: bool,
}

/// `"ok"` or `"denied: <error>"` for each attempted action.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeReport {
    pub connect: Option<String>,
    pub read_file: Option<String>,
    pub write_file: Option<String>,
    pub spawn: Option<String>,
}

impl ProbeReport {
    /// Every attempted action was refused.
    pub fn all_denied(&self) -> bool {
        [&self.connect, &self.read_file, &self.write_file, &self.spawn].iter().all(|r| r.as_deref().is_none_or(|v| v.starts_with("denied")))
    }
}

fn run_probe(p: &Probe) -> ProbeReport {
    fn res<T>(r: std::io::Result<T>) -> String {
        match r {
            Ok(_) => "ok".into(),
            Err(e) => format!("denied: {e}"),
        }
    }
    let connect = p.connect.as_ref().map(|a| {
        res(a
            .parse::<std::net::SocketAddr>()
            .map_err(std::io::Error::other)
            .and_then(|a| std::net::TcpStream::connect_timeout(&a, std::time::Duration::from_secs(3))))
    });
    let read_file = p.read_file.as_ref().map(|f| res(std::fs::File::open(f)));
    let write_file = p.write_file.as_ref().map(|f| res(std::fs::write(f, b"probe")));
    let spawn = p.spawn.then(|| {
        #[cfg(windows)]
        let mut c = {
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
            let mut c = std::process::Command::new(PathBuf::from(root).join("System32").join("cmd.exe"));
            c.args(["/c", "exit", "0"]);
            c
        };
        #[cfg(not(windows))]
        let mut c = std::process::Command::new("/bin/true");
        res(platform::sandbox::spawn_plain(c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()))
            .and_then(|mut ch| ch.wait()))
    });
    ProbeReport { connect, read_file, write_file, spawn }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Response {
    Ok {
        doc: Box<Document>,
    },
    /// `code`: password | unsupported | corrupt | too_big | no_pdfium | internal
    Error {
        code: String,
        detail: String,
    },
    Probe {
        report: ProbeReport,
    },
    /// A streaming event before the final answer.
    Progress {
        ev: Progress,
    },
}

/// The only events a worker may stream (anything else is a protocol violation;
/// `done`/`error` are the server's own, never the worker's).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ev", rename_all = "snake_case", deny_unknown_fields)]
pub enum Progress {
    Start { pages: u32 },
    Page { i: u32, columns: Vec<EventColumn>, rows: Vec<EventRow>, flags: u32 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventColumn {
    pub key: String,
    pub header: Option<String>,
    pub role: model::Role,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventRow {
    pub id: String,
    pub cells: Vec<EventCell>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventCell {
    pub col: String,
    pub raw: String,
}

/// Parent-side checks on the worker's progress stream.
#[derive(Default)]
pub struct ProgressGate {
    pages: Option<u32>,
    seen: std::collections::BTreeSet<u32>,
}

impl ProgressGate {
    /// `Ok` if `ev` may be forwarded to the UI.
    pub fn check(&mut self, ev: &Progress) -> Result<(), &'static str> {
        let short = |s: &str| s.len() <= MAX_EVENT_TEXT;
        match ev {
            Progress::Start { pages } => {
                if self.pages.is_some() {
                    return Err("second start");
                }
                if *pages == 0 || *pages > MAX_PAGES {
                    return Err("page count");
                }
                self.pages = Some(*pages);
            }
            Progress::Page { i, columns, rows, .. } => {
                let pages = self.pages.ok_or("page before start")?;
                if *i >= pages || !self.seen.insert(*i) {
                    return Err("page index");
                }
                if columns.len() > MAX_EVENT_COLUMNS || rows.len() > MAX_EVENT_ROWS {
                    return Err("too many rows or columns");
                }
                if !columns.iter().all(|c| short(&c.key) && c.header.as_deref().is_none_or(short))
                    || !rows.iter().all(|r| short(&r.id) && r.cells.len() <= MAX_EVENT_COLUMNS && r.cells.iter().all(|c| short(&c.col) && short(&c.raw)))
                {
                    return Err("text too long");
                }
            }
        }
        Ok(())
    }
}

/// Cancels a running [`convert_in_child_with`]: kills the worker (its Job
/// object makes that clean). Clone it and call [`Cancel::cancel`] from anywhere.
#[derive(Clone, Default)]
pub struct Cancel(std::sync::Arc<std::sync::Mutex<CancelInner>>);

#[derive(Default)]
struct CancelInner {
    cancelled: bool,
    child: Option<std::sync::Arc<std::sync::Mutex<platform::sandbox::Child>>>,
}

impl Cancel {
    pub fn cancel(&self) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        g.cancelled = true;
        if let Some(c) = &g.child {
            c.lock().unwrap_or_else(|e| e.into_inner()).kill();
        }
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.lock().map(|g| g.cancelled).unwrap_or(true)
    }
    fn attach(&self, c: std::sync::Arc<std::sync::Mutex<platform::sandbox::Child>>) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if g.cancelled {
            c.lock().unwrap_or_else(|e| e.into_inner()).kill();
        }
        g.child = Some(c);
    }
}

/// Per-page events for a finished document, as the Processing screen reads them:
/// `{ev:"page", i, columns:[{key, header, role}], rows:[{id, cells:[{col, raw}]}], flags:n}`
/// (rows and columns of the tables that have rows on page `i`; raw text only).
pub fn page_events(doc: &Document) -> Vec<Progress> {
    (0..doc.source.pages)
        .map(|i| {
            let tables: Vec<&model::Table> = doc.tables.iter().filter(|t| t.rows.iter().any(|r| r.page == i)).collect();
            let columns = tables
                .first()
                .map(|t| t.columns.iter().map(|c| EventColumn { key: c.key.clone(), header: c.header.clone(), role: c.role }).collect())
                .unwrap_or_default();
            let rows = tables
                .iter()
                .flat_map(|t| t.rows.iter().filter(|r| r.page == i))
                .map(|r| EventRow { id: r.id.clone(), cells: r.cells.iter().map(|c| EventCell { col: c.col.clone(), raw: c.raw.clone() }).collect() })
                .collect();
            let flags = doc.flags.iter().filter(|f| f.crop_ref.as_ref().is_some_and(|c| c.page == i)).count() as u32;
            Progress::Page { i, columns, rows, flags }
        })
        .collect()
}

pub struct Output {
    pub doc: Document,
    /// Grayscale PNG per page.
    pub pages: Vec<Vec<u8>>,
}

pub fn sha256_hex(b: &[u8]) -> String {
    sha2::Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

fn png(g: &image::GrayImage) -> Vec<u8> {
    let mut v = Vec::new();
    let _ = g.write_to(&mut std::io::Cursor::new(&mut v), image::ImageFormat::Png);
    v
}

/// The conversion itself (also used in-process by tests).
pub fn convert_bytes(bytes: &[u8], req: &Request, lib_dir: &Path) -> Result<Output, (String, String)> {
    convert_bytes_with(bytes, req, lib_dir, &mut |_| {})
}

/// [`convert_bytes`] with streaming events (`start`, then one `page` per page).
pub fn convert_bytes_with(bytes: &[u8], req: &Request, lib_dir: &Path, on_event: &mut dyn FnMut(Progress)) -> Result<Output, (String, String)> {
    let d = pdf::decode(bytes, req.password.as_deref(), lib_dir).map_err(|e| {
        let code = match &e {
            pdf::InputError::NoPdfium(_) => "no_pdfium",
            pdf::InputError::Password => "password",
            pdf::InputError::Corrupt(_) => "corrupt",
            pdf::InputError::TooBig => "too_big",
            pdf::InputError::Unsupported => "unsupported",
        };
        (code.to_string(), e.to_string())
    })?;
    on_event(Progress::Start { pages: d.pages.len() as u32 });
    let source = Source { sha256: sha256_hex(bytes), kind: d.kind, pages: d.pages.len() as u32, locked: d.locked, name: req.name.clone() };
    let (doc, images) = pipeline::convert(&d.pages, &pipeline::Options { mode: req.mode, source });
    for ev in page_events(&doc) {
        on_event(ev);
    }
    Ok(Output { doc, pages: images.iter().map(png).collect() })
}

fn frame(out: &mut impl Write, b: &[u8]) -> std::io::Result<()> {
    out.write_all(&(b.len() as u32).to_le_bytes())?;
    out.write_all(b)
}

/// Child side: serve one request on stdio. Returns the process exit code.
pub fn serve_stdio(lib_dir: &Path) -> i32 {
    let mut input = Vec::new();
    if std::io::stdin().lock().take(MAX_INPUT as u64 + 4096).read_to_end(&mut input).is_err() {
        return 2;
    }
    let Some(nl) = input.iter().position(|b| *b == b'\n') else { return 2 };
    let Ok(req) = serde_json::from_slice::<Request>(&input[..nl]) else { return 2 };
    let bytes = &input[nl + 1..];
    let mut out = std::io::stdout().lock();
    if let Some(p) = &req.probe {
        let r = Response::Probe { report: run_probe(p) };
        let _ = frame(&mut out, &serde_json::to_vec(&r).unwrap_or_default());
        let _ = out.flush();
        return 0;
    }
    if bytes.len() > MAX_INPUT {
        let r = Response::Error { code: "too_big".into(), detail: String::new() };
        let _ = frame(&mut out, &serde_json::to_vec(&r).unwrap_or_default());
        return 0;
    }
    let res = convert_bytes_with(bytes, &req, lib_dir, &mut |ev| {
        let _ = frame(&mut out, &serde_json::to_vec(&Response::Progress { ev }).unwrap_or_default());
        let _ = out.flush();
    });
    match res {
        Ok(o) => {
            let r = Response::Ok { doc: Box::new(o.doc) };
            if frame(&mut out, &serde_json::to_vec(&r).unwrap_or_default()).is_err() {
                return 3;
            }
            for p in &o.pages {
                if frame(&mut out, p).is_err() {
                    return 3;
                }
            }
        }
        Err((code, detail)) => {
            let r = Response::Error { code, detail };
            let _ = frame(&mut out, &serde_json::to_vec(&r).unwrap_or_default());
        }
    }
    let _ = out.flush();
    0
}

static READ_DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();

/// Folders the sandboxed worker may read (e.g. the models folder). Set once at start-up.
pub fn set_read_dirs(dirs: Vec<PathBuf>) {
    let _ = READ_DIRS.set(dirs);
}

/// The isolation a conversion needs: parsing untrusted bytes requires the
/// AppContainer on Windows (fails closed; see `platform::sandbox`).
pub fn required_level() -> platform::sandbox::Level {
    if cfg!(windows) { platform::sandbox::Level::AppContainer } else { platform::sandbox::Level::None }
}

/// `(width, height)` from a PNG's IHDR, if it is the worker's format: 8-bit grayscale,
/// no bigger than a page can be. Read before anything is decoded.
pub fn gray_png_size(png: &[u8]) -> Option<(u32, u32)> {
    let h = png.get(..26)?;
    if &h[..8] != b"\x89PNG\r\n\x1a\n" || h[8..12] != [0, 0, 0, 13] || &h[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(h[16..20].try_into().ok()?);
    let ht = u32::from_be_bytes(h[20..24].try_into().ok()?);
    let ok = (1..=MAX_PAGE_SIDE).contains(&w) && (1..=MAX_PAGE_SIDE).contains(&ht) && h[24] == 8 && h[25] == 0;
    ok.then_some((w, ht))
}

/// Decode a page image under limits: the header must say exactly `width` x `height`, and the
/// decoder may not allocate more than that image needs.
pub fn decode_page_png(png: &[u8], width: u32, height: u32) -> Option<image::GrayImage> {
    if gray_png_size(png)? != (width, height) {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(width);
    limits.max_image_height = Some(height);
    limits.max_alloc = Some(u64::from(width) * u64::from(height) + 1024 * 1024);
    let mut r = image::ImageReader::with_format(std::io::Cursor::new(png), image::ImageFormat::Png);
    r.limits(limits);
    Some(r.decode().ok()?.into_luma8())
}

/// One frame, refusing lengths over `max`. `None` only at a clean end (EOF
/// before the first byte of a length prefix); a partial prefix is an error.
fn read_frame(r: &mut impl Read, max: usize) -> std::io::Result<Option<Vec<u8>>> {
    let mut n = [0u8; 4];
    let mut got = 0;
    while got < 4 {
        match r.read(&mut n[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "truncated worker frame length")),
            Ok(k) => got += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    let n = u32::from_le_bytes(n) as usize;
    if n > max {
        return Err(std::io::Error::new(std::io::ErrorKind::FileTooLarge, format!("worker frame of {n} bytes (limit {max})")));
    }
    let mut b = vec![0u8; n];
    r.read_exact(&mut b)?;
    Ok(Some(b))
}

/// Read the worker's stdout under the caps. Progress (before the answer) goes
/// through the gate to `on_event`; returns the answer + image frames.
fn read_output(r: &mut impl Read, on_event: &mut dyn FnMut(Progress)) -> Result<Vec<Vec<u8>>, (String, String)> {
    let bad = |m: String| ("internal".to_string(), m);
    let mut gate = ProgressGate::default();
    let mut frames: Vec<Vec<u8>> = Vec::new();
    let (mut count, mut total, mut cap) = (0usize, 0usize, OUTPUT_BASE);
    let over = || ("too_big".to_string(), "worker output over the limit".to_string());
    loop {
        // Never allocate past the cap: the page count only raises it once it is known.
        let room = cap.saturating_sub(total).saturating_sub(4);
        let f = match read_frame(r, MAX_FRAME.min(room)) {
            Ok(Some(f)) => f,
            Ok(None) => break,
            Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge && room < MAX_FRAME => return Err(over()),
            Err(e) => return Err(bad(e.to_string())),
        };
        count += 1;
        total += f.len() + 4;
        if count > MAX_FRAMES {
            return Err(bad("too many worker frames".into()));
        }
        if frames.is_empty() {
            match serde_json::from_slice::<Response>(&f) {
                Ok(Response::Progress { ev }) => {
                    if f.len() > MAX_PROGRESS_FRAME {
                        return Err(bad("progress frame too large".into()));
                    }
                    gate.check(&ev).map_err(|m| bad(format!("worker progress refused: {m}")))?;
                    if let Progress::Start { pages } = &ev {
                        cap = output_cap(*pages);
                    }
                    on_event(ev);
                    continue;
                }
                Ok(_) => {}
                Err(e) => return Err(bad(format!("worker answer: {e}"))),
            }
        } else if !f.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err(bad("worker page image is not a PNG".into()));
        }
        frames.push(f);
    }
    Ok(frames)
}

/// Run `exe --worker` sandboxed: send the request (+ bytes); progress events go
/// to `on_event`; returns the final answer's frames and the level used.
///
/// The child sits behind a mutex shared with [`Cancel`], which is only ever
/// held for a non-blocking `try_wait` or a `kill`: cancelling never waits for
/// the worker to finish.
fn run_child(
    exe: &Path,
    req: &Request,
    bytes: &[u8],
    on_event: &mut dyn FnMut(Progress),
    cancel: &Cancel,
) -> Result<(Vec<Vec<u8>>, platform::sandbox::Level), (String, String)> {
    let internal = |d: String| ("internal".to_string(), d);
    // No worker exe: no conversion (never a fallback to anything else).
    if !exe.is_file() {
        return Err(("sandbox".to_string(), format!("{} is missing", exe.display())));
    }
    let dirs = READ_DIRS.get().cloned().unwrap_or_default();
    let spec =
        platform::sandbox::Spec { exe, args: &[ARG], env: &[], memory: platform::job::WORKER_MEMORY_BYTES, min_level: required_level(), read_dirs: &dirs };
    let mut child = platform::sandbox::spawn(&spec).map_err(|e| ("sandbox".to_string(), e.to_string()))?;
    let level = child.level;
    let mut stdin = child.stdin.take().ok_or_else(|| internal("stdin".into()))?;
    let mut stdout = child.stdout.take().ok_or_else(|| internal("stdout".into()))?;
    let child = std::sync::Arc::new(std::sync::Mutex::new(child));
    cancel.attach(child.clone());
    let header = serde_json::to_vec(req).map_err(|e| internal(e.to_string()))?;
    let payload = bytes.to_vec();
    let writer = std::thread::spawn(move || -> std::io::Result<()> {
        stdin.write_all(&header)?;
        stdin.write_all(b"\n")?;
        stdin.write_all(&payload)
    });
    // Watchdog: kill the whole job when the wall-clock limit passes. Dropping the guard
    // stops and joins it, on every way out of this function.
    let started = std::time::Instant::now();
    let deadline = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(base_run_ms()));
    let timed_out = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watchdog = {
        let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (stop, deadline, timed_out, child) = (finished.clone(), deadline.clone(), timed_out.clone(), child.clone());
        let thread = std::thread::spawn(move || {
            use std::sync::atomic::Ordering::Relaxed;
            while !stop.load(Relaxed) {
                if started.elapsed().as_millis() as u64 > deadline.load(Relaxed) {
                    timed_out.store(true, Relaxed);
                    child.lock().unwrap_or_else(|e| e.into_inner()).kill();
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
        Watchdog { finished, thread: Some(thread) }
    };
    let mut on_event = |ev: Progress| {
        if let Progress::Start { pages } = &ev {
            deadline.store(run_limit_ms(base_run_ms(), *pages), std::sync::atomic::Ordering::Relaxed);
        }
        on_event(ev);
    };
    let out = read_output(&mut stdout, &mut on_event);
    // The exit code first: killing the worker overwrites a crash's code with ours. A stream
    // that ended without a full answer usually means it is exiting, so give that a moment.
    let unfinished = out.as_ref().map_or(true, |f| f.is_empty());
    let own_code = exit_code_within(&child, if unfinished { EXIT_SETTLE } else { std::time::Duration::ZERO });
    // The answer is read (or refused): the worker has nothing more to do. End
    // its whole job now, whatever it is still doing.
    child.lock().unwrap_or_else(|e| e.into_inner()).kill();
    drop(stdout);
    let _ = writer.join();
    if own_code.is_none() && exit_code_within(&child, KILL_SETTLE).is_none() {
        return Err(internal("the worker did not exit after being killed".into()));
    }
    drop(watchdog);
    if cancel.is_cancelled() {
        return Err(("cancelled".into(), String::new()));
    }
    if timed_out.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(("timeout".into(), format!("the worker ran longer than {} s", deadline.load(std::sync::atomic::Ordering::Relaxed) / 1000)));
    }
    if let Some(code) = own_code.filter(|c| *c >= 0xC000_0000) {
        platform::crash::worker_died(code);
        return Err(internal(format!("worker crashed (0x{code:08x})")));
    }
    let frames = out?;
    if frames.is_empty() {
        return Err(internal(format!("worker exited (0x{:08x}) without an answer", own_code.unwrap_or(0))));
    }
    Ok((frames, level))
}

/// How long a worker whose output ended may take to exit by itself.
const EXIT_SETTLE: std::time::Duration = std::time::Duration::from_millis(500);
/// How long a killed worker may take to be gone.
const KILL_SETTLE: std::time::Duration = std::time::Duration::from_secs(10);

/// The worker's exit code, polling for at most `wait` (at least once). The lock is only held
/// for each `try_wait`, so `Cancel` and the watchdog can still kill meanwhile.
fn exit_code_within(child: &std::sync::Mutex<platform::sandbox::Child>, wait: std::time::Duration) -> Option<u32> {
    let t0 = std::time::Instant::now();
    loop {
        match child.lock().unwrap_or_else(|e| e.into_inner()).try_wait() {
            Ok(Some(c)) => return Some(c),
            Ok(None) => {}
            Err(_) => return None,
        }
        if t0.elapsed() >= wait {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Stops and joins the watchdog thread when dropped.
struct Watchdog {
    finished: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.finished.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Parent side: convert in the sandboxed worker.
pub fn convert_in_child(exe: &Path, bytes: &[u8], req: &Request) -> Result<Output, (String, String)> {
    convert_in_child_with(exe, bytes, req, &mut |_| {}, &Cancel::default())
}

/// [`convert_in_child`] with streaming events and cancellation.
pub fn convert_in_child_with(exe: &Path, bytes: &[u8], req: &Request, on_event: &mut dyn FnMut(Progress), cancel: &Cancel) -> Result<Output, (String, String)> {
    let internal = |d: String| ("internal".to_string(), d);
    let (mut frames, _level) = run_child(exe, req, bytes, on_event, cancel)?;
    match serde_json::from_slice::<Response>(&frames[0]).map_err(|e| internal(e.to_string()))? {
        Response::Ok { doc } => {
            let doc = *doc;
            if doc.schema != model::SCHEMA {
                return Err(internal("schema".into()));
            }
            // Exactly one image per page used (the pipeline renders every page).
            let pages = frames.split_off(1);
            if pages.len() != doc.source.pages as usize || pages.len() != doc.pages.len() {
                return Err(internal(format!("{} page images for {} pages", pages.len(), doc.source.pages)));
            }
            // Headers only: the server decodes later, under the same limits.
            if let Some(i) = pages.iter().zip(&doc.pages).position(|(png, pg)| gray_png_size(png) != Some((pg.width, pg.height))) {
                return Err(internal(format!("page image {i} does not match its page")));
            }
            Ok(Output { pages, doc })
        }
        Response::Error { code, detail } => Err((code, detail)),
        Response::Probe { .. } | Response::Progress { .. } => Err(internal("unexpected answer".into())),
    }
}

/// Run a [`Probe`] in the sandboxed worker; returns the level it ran at and what it could do.
pub fn probe_in_child(exe: &Path, probe: Probe) -> Result<(platform::sandbox::Level, ProbeReport), (String, String)> {
    let req = Request { name: None, mode: model::Mode::Fast, password: None, probe: Some(probe) };
    let (frames, level) = run_child(exe, &req, &[], &mut |_| {}, &Cancel::default())?;
    match serde_json::from_slice::<Response>(&frames[0]) {
        Ok(Response::Probe { report }) => Ok((level, report)),
        _ => Err(("internal".into(), "not a probe answer".into())),
    }
}

/// The same probe without a sandbox (in this process): the positive control.
pub fn probe_here(probe: &Probe) -> ProbeReport {
    run_probe(probe)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame_bytes(b: &[u8]) -> Vec<u8> {
        let mut v = (b.len() as u32).to_le_bytes().to_vec();
        v.extend_from_slice(b);
        v
    }
    fn json_frame(v: serde_json::Value) -> Vec<u8> {
        frame_bytes(v.to_string().as_bytes())
    }
    fn progress(v: serde_json::Value) -> Vec<u8> {
        json_frame(serde_json::json!({ "status": "progress", "ev": v }))
    }
    fn read(stream: Vec<u8>) -> (Result<Vec<Vec<u8>>, (String, String)>, Vec<Progress>) {
        let mut got = Vec::new();
        let r = read_output(&mut stream.as_slice(), &mut |e| got.push(e));
        (r, got)
    }
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    #[test]
    fn page_events_carry_columns_and_rows() {
        let t = model::build::table(
            "t0",
            model::Shape::TotalsOnly,
            &[("date", model::Role::Date), ("amount", model::Role::Amount)],
            &[&["2026-01-02", "10.00"], &["2026-01-03", "5.00"]],
        );
        let mut d = model::build::doc(vec![t]);
        d.source.pages = 2;
        let ev = page_events(&d);
        let v = serde_json::to_value(&ev[0]).unwrap();
        assert_eq!(v["ev"], "page");
        assert_eq!(v["columns"][1]["key"], "amount");
        assert_eq!(v["rows"].as_array().unwrap().len(), 2);
        assert_eq!(v["rows"][0]["cells"][1]["raw"], "10.00");
        assert_eq!(serde_json::to_value(&ev[1]).unwrap()["rows"].as_array().unwrap().len(), 0);
        assert!(ProbeReport { connect: Some("denied: x".into()), ..Default::default() }.all_denied());
        assert!(!ProbeReport { spawn: Some("ok".into()), ..Default::default() }.all_denied());
    }

    #[test]
    fn typed_progress_then_answer_then_pngs() {
        let mut s = progress(serde_json::json!({ "ev": "start", "pages": 2 }));
        s.extend(progress(serde_json::json!({ "ev": "page", "i": 0, "columns": [], "rows": [], "flags": 0 })));
        s.extend(json_frame(serde_json::json!({ "status": "error", "code": "corrupt", "detail": "" })));
        s.extend(frame_bytes(PNG));
        let (r, got) = read(s);
        assert_eq!(r.unwrap().len(), 2);
        assert_eq!(got.len(), 2);
    }

    #[test]
    fn a_compromised_worker_cannot_forge_events_or_flood() {
        // A fake "done" carrying a document is not a worker event.
        let (r, got) = read(progress(serde_json::json!({ "ev": "done", "id": "x", "doc": {} })));
        assert!(r.is_err() && got.is_empty());
        // Unknown fields, pages before start, out-of-range or repeated pages: refused.
        for bad in [
            vec![serde_json::json!({ "ev": "start", "pages": 1, "doc": {} })],
            vec![serde_json::json!({ "ev": "page", "i": 0, "columns": [], "rows": [], "flags": 0 })],
            vec![serde_json::json!({ "ev": "start", "pages": 1 }), serde_json::json!({ "ev": "page", "i": 1, "columns": [], "rows": [], "flags": 0 })],
            vec![
                serde_json::json!({ "ev": "start", "pages": 2 }),
                serde_json::json!({ "ev": "page", "i": 0, "columns": [], "rows": [], "flags": 0 }),
                serde_json::json!({ "ev": "page", "i": 0, "columns": [], "rows": [], "flags": 0 }),
            ],
            vec![serde_json::json!({ "ev": "start", "pages": 1 }), serde_json::json!({ "ev": "start", "pages": 1 })],
            vec![serde_json::json!({ "ev": "start", "pages": MAX_PAGES + 1 })],
        ] {
            let s: Vec<u8> = bad.iter().flat_map(|v| progress(v.clone())).collect();
            assert!(read(s).0.is_err(), "{bad:?}");
        }
        // A huge length prefix is refused before anything is allocated.
        let mut s = ((MAX_FRAME as u32) + 1).to_le_bytes().to_vec();
        s.extend_from_slice(b"x");
        assert!(read(s).0.is_err());
        // Endless frames: capped by count.
        let mut s = json_frame(serde_json::json!({ "status": "error", "code": "x", "detail": "" }));
        for _ in 0..MAX_FRAMES + 1 {
            s.extend(frame_bytes(PNG));
        }
        assert!(read(s).0.is_err());
        // After the answer only PNGs.
        let mut s = json_frame(serde_json::json!({ "status": "error", "code": "x", "detail": "" }));
        s.extend(frame_bytes(b"not a png"));
        assert!(read(s).0.is_err());
    }

    fn gray_png(w: u32, h: u32) -> Vec<u8> {
        png(&image::GrayImage::from_pixel(w, h, image::Luma([200])))
    }

    /// `gray_png` with its IHDR edited (the CRC no longer matches; only the header check runs).
    fn with_header(mut p: Vec<u8>, w: u32, h: u32, depth: u8, color: u8) -> Vec<u8> {
        p[16..20].copy_from_slice(&w.to_be_bytes());
        p[20..24].copy_from_slice(&h.to_be_bytes());
        p[24] = depth;
        p[25] = color;
        p
    }

    #[test]
    fn page_images_are_checked_before_they_are_decoded() {
        let p = gray_png(40, 30);
        assert_eq!(gray_png_size(&p), Some((40, 30)));
        assert_eq!(decode_page_png(&p, 40, 30).map(|g| g.dimensions()), Some((40, 30)));
        assert!(decode_page_png(&p, 30, 40).is_none(), "not this page's size");
        // A header claiming a huge picture is refused without allocating anything for it.
        assert_eq!(gray_png_size(&with_header(p.clone(), 100_000, 100_000, 8, 0)), None);
        assert_eq!(gray_png_size(&with_header(p.clone(), MAX_PAGE_SIDE + 1, 1, 8, 0)), None);
        assert_eq!(gray_png_size(&with_header(p.clone(), 0, 30, 8, 0)), None);
        // Colour or 16-bit needs more memory per pixel than the budget allows for.
        assert_eq!(gray_png_size(&with_header(p.clone(), 40, 30, 16, 0)), None);
        assert_eq!(gray_png_size(&with_header(p.clone(), 40, 30, 8, 6)), None);
        assert_eq!(gray_png_size(b"\x89PNG\r\n\x1a\nshort"), None);
        // A header that lies about the size fails in the decoder, it does not over-allocate.
        assert!(decode_page_png(&with_header(p, 4000, 4000, 8, 0), 4000, 4000).is_none());
    }

    #[test]
    fn the_limits_grow_with_the_pages_up_to_their_caps() {
        assert_eq!(output_cap(0), OUTPUT_BASE);
        assert_eq!(output_cap(10), OUTPUT_BASE + 10 * OUTPUT_PER_PAGE);
        assert_eq!(output_cap(u32::MAX), MAX_OUTPUT);
        assert_eq!(run_limit_ms(BASE_RUN_MS, 1), BASE_RUN_MS + PER_PAGE_MS);
        assert_eq!(run_limit_ms(BASE_RUN_MS, 400), BASE_RUN_MS + 400 * PER_PAGE_MS);
        assert_eq!(run_limit_ms(BASE_RUN_MS, u32::MAX), MAX_RUN_MS);
        assert_eq!(MAX_RUN_MS, 8 * 3_600_000);
    }

    #[test]
    fn output_over_the_cap_for_its_pages_is_refused() {
        let mut s = progress(serde_json::json!({ "ev": "start", "pages": 1 }));
        s.extend(json_frame(serde_json::json!({ "status": "error", "code": "x", "detail": "" })));
        let chunk = {
            let mut v = PNG.to_vec();
            v.resize(OUTPUT_PER_PAGE, 0);
            frame_bytes(&v)
        };
        for _ in 0..(output_cap(1) / OUTPUT_PER_PAGE) + 1 {
            s.extend_from_slice(&chunk);
        }
        assert!(matches!(read(s).0, Err((code, _)) if code == "too_big"));
        // One frame bigger than everything left: refused from its length alone.
        let mut s = json_frame(serde_json::json!({ "status": "error", "code": "x", "detail": "" }));
        s.extend(((OUTPUT_BASE as u32) + 1).to_le_bytes());
        assert!(matches!(read(s).0, Err((code, _)) if code == "too_big"));
    }

    #[test]
    fn a_partial_length_prefix_is_an_error() {
        let mut s = json_frame(serde_json::json!({ "status": "error", "code": "x", "detail": "" }));
        s.extend_from_slice(&[1, 0]); // 2 of 4 length bytes, then EOF
        assert!(read(s).0.is_err());
        // A clean end right after a frame is fine.
        let s = json_frame(serde_json::json!({ "status": "error", "code": "x", "detail": "" }));
        assert!(read(s).0.is_ok());
    }

    #[cfg(unix)]
    fn fake_worker(name: &str, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ic-fake-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("worker");
        std::fs::write(&exe, script).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        exe
    }

    /// One page image fewer than the document's pages: refused.
    #[cfg(unix)]
    #[test]
    fn missing_page_images_are_refused() {
        let t = model::build::table("t0", model::Shape::TotalsOnly, &[("amount", model::Role::Amount)], &[&["1.00"]]);
        let mut d = model::build::doc(vec![t]);
        d.source.pages = 2;
        d.pages = vec![Default::default(), Default::default()];
        let mut out = json_frame(serde_json::to_value(Response::Ok { doc: Box::new(d) }).unwrap());
        out.extend(frame_bytes(PNG));
        let exe = fake_worker("pages", "");
        let bin = exe.with_file_name("out.bin");
        std::fs::write(&bin, &out).unwrap();
        std::fs::write(&exe, format!("#!/bin/sh\nexec /bin/cat {}\n", bin.display())).unwrap();
        let req = Request { name: None, mode: model::Mode::Fast, password: None, probe: None };
        let r = convert_in_child_with(&exe, b"x", &req, &mut |_| {}, &Cancel::default());
        assert!(matches!(&r, Err((code, d)) if code == "internal" && d.contains("page images")), "{:?}", r.err());
    }

    #[test]
    fn limits_scale_with_pages() {
        assert_eq!(run_limit_ms(BASE_RUN_MS, 0), BASE_RUN_MS);
        assert_eq!(run_limit_ms(BASE_RUN_MS, 10), BASE_RUN_MS + 10 * PER_PAGE_MS);
        assert_eq!(run_limit_ms(BASE_RUN_MS, u32::MAX), MAX_RUN_MS, "8 h at most");
        assert_eq!(output_cap(0), OUTPUT_BASE);
        assert_eq!(output_cap(100), OUTPUT_BASE + 100 * OUTPUT_PER_PAGE);
        assert_eq!(output_cap(u32::MAX), MAX_OUTPUT);
        // Output beyond the cap for the announced pages: too_big.
        let mut s = progress(serde_json::json!({ "ev": "start", "pages": 1 }));
        s.extend(json_frame(serde_json::json!({ "status": "error", "code": "x", "detail": "" })));
        let big = {
            let mut v = PNG.to_vec();
            v.resize(OUTPUT_PER_PAGE + 1024, 0);
            v
        };
        for _ in 0..(OUTPUT_BASE / big.len() + 3) {
            s.extend(frame_bytes(&big));
        }
        assert!(matches!(read(s).0, Err((code, _)) if code == "too_big"));
    }

    /// A worker that crashes keeps its own exit code (read before our kill).
    #[cfg(unix)]
    #[test]
    fn the_crash_code_is_kept() {
        let exe = fake_worker("crash", "#!/bin/sh\nexit 7\n");
        let req = Request { name: None, mode: model::Mode::Fast, password: None, probe: None };
        let r = convert_in_child_with(&exe, b"x", &req, &mut |_| {}, &Cancel::default());
        assert!(matches!(&r, Err((_, d)) if d.contains("0x00000007")), "{:?}", r.err());
    }

    /// A worker that hangs (stdout open, no answer) is killed at the deadline.
    #[cfg(unix)]
    #[test]
    fn a_hung_worker_is_killed_at_the_deadline() {
        let exe = fake_worker("hang", "#!/bin/sh\nexec /bin/sleep 60\n");
        TEST_BASE_RUN_MS.with(|c| c.set(700));
        let t0 = std::time::Instant::now();
        let req = Request { name: None, mode: model::Mode::Fast, password: None, probe: None };
        let r = convert_in_child_with(&exe, b"x", &req, &mut |_| {}, &Cancel::default());
        assert!(matches!(&r, Err((code, _)) if code == "timeout"), "{:?}", r.err());
        assert!(t0.elapsed() < std::time::Duration::from_secs(20));
    }

    /// Cancel kills a running worker promptly, even while the parent waits for it.
    #[cfg(unix)]
    #[test]
    fn cancel_does_not_deadlock_with_the_wait() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ic-cancel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("slow-worker");
        // Busy (stdout open, no answer): the parent is blocked reading it.
        std::fs::write(&exe, "#!/bin/sh\nexec /bin/sleep 30\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let c = Cancel::default();
        let c2 = c.clone();
        let t0 = std::time::Instant::now();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            c2.cancel();
        });
        let req = Request { name: None, mode: model::Mode::Fast, password: None, probe: None };
        let r = convert_in_child_with(&exe, b"x", &req, &mut |_| {}, &c);
        assert!(matches!(&r, Err((code, _)) if code == "cancelled"), "{:?}", r.err());
        assert!(t0.elapsed() < std::time::Duration::from_secs(10), "cancel waited for the worker");
    }
}
