//! Worker protocol (`instaconvert.exe --worker`).
//!
//! stdin : one JSON line ([`Request`]), then the raw file bytes until EOF.
//! stdout: frames `[u32 LE length][bytes]`: JSON `Response::Progress` frames (typed
//!         [`Progress`]: `start`, then `page`s), each `page` followed by that page's image
//!         (8-bit grayscale PNG) as soon as it is finished, then one final JSON
//!         [`Response`] (ok / error / probe). Pages are read in small batches and images
//!         leave at once: the worker's memory does not grow with the document's images.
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

pub mod owner_eval;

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
pub const OUTPUT_PER_PAGE: usize = 12 * 1024 * 1024;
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

/// PDF bytes per page assumed when bounding a document's pages from its size.
const MIN_PDF_BYTES_PER_PAGE: usize = 1024;

/// The most pages this input can honestly have, from what the parent can tell without parsing
/// it. The worker's own page count is untrusted: it may only raise its limits up to this.
pub fn pages_bound(input: &[u8]) -> u32 {
    if pdf::sniff(input) == Some("pdf") { (input.len() / MIN_PDF_BYTES_PER_PAGE).clamp(1, MAX_PAGES as usize) as u32 } else { 1 }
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
    /// The user chose online reading for this document: a document nothing here could read is
    /// still answered with its page images, for the parent to offer to a provider (the reading
    /// models may not be on this PC). The parent holds it back from export until it is read.
    #[serde(default)]
    pub keep_unread: bool,
    /// Owner-eval (CLAUDE.md "Owner-eval exception"): answer with [`Response::OwnerEval`] counters
    /// (text layer as truth vs forced OCR) instead of a document. Never set by the UI.
    #[serde(default)]
    pub owner_eval: bool,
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
    /// Report what the readers find from where they run: the core model files, ONNX Runtime
    /// and each engine (`--selftest`). Not a forbidden thing; loads them in this process.
    #[serde(default)]
    pub readers: bool,
}

/// `"ok"` or `"denied: <error>"` for each attempted action.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeReport {
    pub connect: Option<String>,
    pub read_file: Option<String>,
    pub write_file: Option<String>,
    pub spawn: Option<String>,
    /// What the process's own token says (`platform::sandbox::own_token`).
    #[serde(default)]
    pub token: String,
    /// Core files by manifest name, with the path that passed its hash check.
    #[serde(default)]
    pub models: Vec<(String, Option<String>)>,
    /// `"ok"`, or why ONNX Runtime did not load.
    #[serde(default)]
    pub runtime: Option<String>,
    /// Engine id and whether it is available here.
    #[serde(default)]
    pub readers: Vec<(String, bool)>,
    /// Each C++ runtime DLL with the full path it was really loaded from, after ONNX Runtime.
    #[serde(default)]
    pub vc_runtime: Vec<(String, Option<String>)>,
    /// What became of the folder the parent named (`ocr_common::vc_preload_state`).
    #[serde(default)]
    pub vc_preload: Option<String>,
    /// This process's own package identity, if it has one.
    #[serde(default)]
    pub package: Option<String>,
}

pub use ocr_common::VC_RUNTIME_DLLS;

/// Where a C++ runtime DLL came from. In a package, only the framework says a clean PC works:
/// this PC's System32 is what a clean PC does not have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VcSource {
    Framework,
    System32,
    Elsewhere,
    NotLoaded,
}

impl VcSource {
    pub fn of(path: Option<&str>) -> Self {
        let Some(p) = path.map(str::to_ascii_lowercase) else { return Self::NotLoaded };
        let parent = p.rsplit_once('\\').map_or("", |(d, _)| d);
        if p.contains("\\windowsapps\\microsoft.vclibs.140.00.uwpdesktop_") {
            Self::Framework
        } else if parent.ends_with("\\system32") {
            Self::System32
        } else {
            Self::Elsewhere
        }
    }

    /// As `--selftest` says it; `packaging/msix/test-install.ps1` looks for the first.
    pub fn label(self) -> &'static str {
        match self {
            Self::Framework => "from the VCLibs framework",
            Self::System32 => "from System32",
            Self::Elsewhere => "from an unexpected folder",
            Self::NotLoaded => "not loaded",
        }
    }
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
    let mut report = ProbeReport { connect, read_file, write_file, spawn, token: platform::sandbox::own_token(), ..Default::default() };
    if p.readers {
        report.models = models::core_names().into_iter().map(|n| (n.to_string(), models::present(n).map(|f| f.display().to_string()))).collect();
        report.runtime = Some(match ocr_common::runtime() {
            Ok(_) => "ok".into(),
            Err(e) => e,
        });
        report.readers = model::ENGINES.iter().map(|e| (e.id().to_string(), e.available())).collect();
        report.vc_runtime = ocr_common::vc_runtime_paths();
        report.vc_preload = Some(ocr_common::vc_preload_state().to_string());
        report.package = platform::store::package_full_name().map(str::to_string);
    }
    report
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
        report: Box<ProbeReport>,
    },
    /// A streaming event before the final answer.
    Progress {
        ev: Progress,
    },
    /// Owner-eval answer: fixed-category counters only, no strings from the document.
    OwnerEval {
        counters: Box<model::owner_eval::OwnerEvalCounters>,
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
    let mut pages = Vec::new();
    let doc = convert_stream(bytes, req, lib_dir, pdf::BatchLimit::DEFAULT, &mut |e| {
        match e {
            Emit::Event(ev) => on_event(ev),
            Emit::Image(png) => pages.push(png),
        }
        Ok(())
    })?;
    Ok(Output { doc, pages })
}

/// What a conversion gives out while it runs.
pub enum Emit {
    Event(Progress),
    /// The next page's image, after its `page` event.
    Image(Vec<u8>),
}

fn input_error(e: pdf::InputError) -> (String, String) {
    let code = match &e {
        pdf::InputError::NoPdfium(_) => "no_pdfium",
        pdf::InputError::Password => "password",
        pdf::InputError::Corrupt(_) => "corrupt",
        pdf::InputError::TooBig => "too_big",
        pdf::InputError::Unsupported => "unsupported",
    };
    (code.to_string(), e.to_string())
}

/// Convert `limit`-sized batches of pages, giving out each page's event and image as soon as
/// the batch is done. Only what the document itself needs stays in memory.
pub fn convert_stream(
    bytes: &[u8],
    req: &Request,
    lib_dir: &Path,
    limit: pdf::BatchLimit,
    emit: &mut dyn FnMut(Emit) -> std::io::Result<()>,
) -> Result<Document, (String, String)> {
    let closed = |e: std::io::Error| ("internal".to_string(), format!("the parent is gone: {e}"));
    let mut reader = pdf::Reader::open(bytes, req.password.as_deref(), lib_dir).map_err(input_error)?;
    let pages = reader.pages();
    emit(Emit::Event(Progress::Start { pages })).map_err(closed)?;
    let mut stream = pipeline::Stream::new(req.mode);
    let mut ink = Vec::with_capacity(pages as usize);
    let mut sent = 0u32;
    loop {
        let batch = reader.next_batch(limit).map_err(input_error)?;
        if batch.is_empty() {
            break;
        }
        // The image is checked and encoded on the page's own thread, and released there.
        let done = stream.push(&batch, &|g| (has_writing(&g), png(&g))).map_err(|e| ("internal".to_string(), e.to_string()))?;
        drop(batch);
        for page in done {
            let (inked, image) = page.output;
            ink.push(inked);
            emit(Emit::Event(page_event(page.i, page.columns, page.rows, page.doubts))).map_err(closed)?;
            emit(Emit::Image(image)).map_err(closed)?;
            sent += 1;
        }
    }
    let source = Source { sha256: sha256_hex(bytes), kind: reader.kind(), pages, locked: reader.locked(), name: req.name.clone() };
    let (mut doc, _) = stream.finish(&pipeline::Options { mode: req.mode, source });
    account_for_pages(&doc, pages, sent)?;
    if !req.keep_unread {
        refuse_unread(&doc, &ink)?;
    }
    flag_unread_pages(&mut doc, &ink);
    Ok(doc)
}

fn page_event(i: u32, columns: Vec<model::Column>, rows: Vec<pipeline::PageRow>, flags: u32) -> Progress {
    Progress::Page {
        i,
        columns: columns.into_iter().map(|c| EventColumn { key: c.key, header: c.header, role: c.role }).collect(),
        rows: rows.into_iter().map(|r| EventRow { id: r.id, cells: r.cells.into_iter().map(|(col, raw)| EventCell { col, raw }).collect() }).collect(),
        flags,
    }
}

/// Every page of the input is in the document, once, in order, and its image was given out.
/// Anything else is a failed conversion, never a shorter document.
fn account_for_pages(doc: &Document, pages: u32, images: u32) -> Result<(), (String, String)> {
    if let Some(k) = (0..pages as usize).find(|&k| doc.pages.get(k).is_none_or(|p| p.i != k as u32)) {
        return Err(("internal".into(), format!("page {} of {pages} is missing from the document", k + 1)));
    }
    if doc.pages.len() != pages as usize || doc.source.pages != pages || images != pages {
        return Err(("internal".into(), format!("{pages} pages, but {} in the document and {images} images", doc.pages.len())));
    }
    Ok(())
}

/// A missing reader, or a document with nothing read from it, is a failed conversion: never an
/// empty successful document. A page with ink that gave nothing is flagged, see
/// [`flag_unread_pages`] (owner's decision, 2026-11-06: one page does not lose the rest).
fn refuse_unread(doc: &Document, ink: &[bool]) -> Result<(), (String, String)> {
    if let Some(f) = doc.flags.iter().find(|f| f.reason == "pipe_engine_missing") {
        let arg = |k: &str| f.args.get(k).map_or("?", String::as_str);
        let detail = format!("reader {} is not available (page {})", arg("slot"), arg("page"));
        return Err((engine_missing_code(ocr_common::vc_runtime_missing()).into(), detail));
    }
    if !(0..ink.len()).any(|i| page_has_content(doc, i as u32)) {
        return Err(("no_text_read".into(), "nothing was read from the document".into()));
    }
    Ok(())
}

/// A missing reader's error code: reinstalling the app does not bring back Microsoft's runtime.
fn engine_missing_code(vc_runtime_missing: bool) -> &'static str {
    if vc_runtime_missing { "no_vc_runtime" } else { "no_engine" }
}

/// The same judgement for the parent, on a document it was given with `keep_unread`.
pub fn would_be_refused(doc: &Document) -> bool {
    let ink = vec![true; doc.pages.len()];
    refuse_unread(doc, &ink).is_err()
}

/// An open error on each page with ink that gave nothing, first in review order: the document
/// cannot read as consistent until it is looked at.
fn flag_unread_pages(doc: &mut Document, ink: &[bool]) {
    let unread: Vec<u32> = (0..ink.len() as u32).filter(|&i| ink[i as usize] && !page_has_content(doc, i)).collect();
    if unread.is_empty() {
        return;
    }
    let highest = doc.flags.iter().filter_map(|f| f.id.strip_prefix('f')?.parse::<u64>().ok()).max();
    let first = highest.map_or(0, |m| m.saturating_add(1));
    let flags = unread.iter().zip(first..).map(|(i, n)| {
        let mut f = model::Flag::new("pipeline", "pipe_page_unread").arg("page", i + 1);
        f.id = format!("f{n}");
        f
    });
    doc.flags.splice(0..0, flags.collect::<Vec<_>>());
    model::recompute_summary(doc);
}

fn page_has_content(doc: &Document, i: u32) -> bool {
    use model::BlockKind as K;
    doc.tables.iter().flat_map(|t| &t.rows).any(|r| r.page == i && r.cells.iter().any(|c| !c.raw.trim().is_empty()))
        || doc.pages.iter().any(|p| p.i == i && !p.words.is_empty())
        || doc.blocks.iter().any(|b| b.page == i && (!b.text.trim().is_empty() && b.kind != K::Table || matches!(b.kind, K::Image | K::Stamp | K::Signature)))
}

/// At least 0.1% dark pixels inside the page's margins (scan shadows at the edges are not ink).
/// Ink that looks like writing: the ruling lines of an empty form are ink, but nothing to read.
fn has_writing(g: &image::GrayImage) -> bool {
    has_ink(g) && layout::glyph_count(g, WRITING_DPI) >= MIN_GLYPHS
}
/// Sizes a glyph as at this resolution, whatever the page's own. Too few blobs are marks, not text.
const WRITING_DPI: u32 = 150;
const MIN_GLYPHS: usize = 5;

fn has_ink(g: &image::GrayImage) -> bool {
    let (w, h) = g.dimensions();
    let (mx, my) = (w / 20, h / 20);
    let (mut dark, mut all) = (0u64, 0u64);
    for y in my..h - my {
        for x in mx..w - mx {
            all += 1;
            dark += u64::from(g.get_pixel(x, y).0[0] < 128);
        }
    }
    all > 0 && dark * 1000 >= all
}

/// A small synthetic scanned table for `--selftest` and tests: blocky digits in a ruled grid.
pub fn synthetic_scan_png() -> Vec<u8> {
    const DIGITS: [[u8; 7]; 10] = [
        [14, 17, 19, 21, 25, 17, 14],
        [4, 12, 4, 4, 4, 4, 14],
        [14, 17, 1, 2, 4, 8, 31],
        [31, 2, 4, 2, 1, 17, 14],
        [2, 6, 10, 18, 31, 2, 2],
        [31, 16, 30, 1, 1, 17, 14],
        [6, 8, 16, 30, 17, 17, 14],
        [31, 1, 2, 4, 8, 8, 8],
        [14, 17, 17, 14, 17, 17, 14],
        [14, 17, 17, 15, 1, 2, 12],
    ];
    const ROWS: [[&str; 2]; 5] = [["1250", "2500"], ["730", "3230"], ["980", "4210"], ["415", "4625"], ["1100", "5725"]];
    let (cw, ch, x0, y0) = (420u32, 120u32, 200u32, 200u32);
    let mut g = image::GrayImage::from_pixel(1240, 1000, image::Luma([255]));
    let mut fill = |x: u32, y: u32, w: u32, h: u32| {
        for yy in y..y + h {
            for xx in x..x + w {
                g.put_pixel(xx, yy, image::Luma([0]));
            }
        }
    };
    for r in 0..=ROWS.len() as u32 {
        fill(x0, y0 + r * ch, 2 * cw + 3, 3);
    }
    for c in 0..=2 {
        fill(x0 + c * cw, y0, 3, ROWS.len() as u32 * ch + 3);
    }
    let scale = 7;
    for (r, row) in ROWS.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            let (mut x, y) = (x0 + c as u32 * cw + 60, y0 + r as u32 * ch + 35);
            for d in text.bytes() {
                for (line, bits) in DIGITS[(d - b'0') as usize].iter().enumerate() {
                    for bit in 0..5u32 {
                        if bits & (16 >> bit) != 0 {
                            fill(x + bit * scale, y + line as u32 * scale, scale, scale);
                        }
                    }
                }
                x += 6 * scale;
            }
        }
    }
    png(&g)
}

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

fn frame(out: &mut impl Write, b: &[u8]) -> std::io::Result<()> {
    out.write_all(&(b.len() as u32).to_le_bytes())?;
    out.write_all(b)
}

/// A caught panic's message, short.
fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    let m = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_else(|| "unknown".into());
    format!("panic: {}", m.chars().take(300).collect::<String>())
}

/// Child side: serve one request on stdio. Returns the process exit code.
pub fn serve_stdio(lib_dir: &Path) -> i32 {
    let (stdin, stdout) = (std::io::stdin(), std::io::stdout());
    serve(&mut stdin.lock(), &mut stdout.lock(), lib_dir, pdf::BatchLimit::DEFAULT)
}

/// [`serve_stdio`] on any pair of streams.
fn serve(input: &mut impl Read, out: &mut impl Write, lib_dir: &Path, limit: pdf::BatchLimit) -> i32 {
    let mut buf = Vec::new();
    if input.take(MAX_INPUT as u64 + 4096).read_to_end(&mut buf).is_err() {
        return 2;
    }
    let Some(nl) = buf.iter().position(|b| *b == b'\n') else { return 2 };
    let Ok(req) = serde_json::from_slice::<Request>(&buf[..nl]) else { return 2 };
    let bytes = &buf[nl + 1..];
    if let Some(p) = &req.probe {
        let r = Response::Probe { report: Box::new(run_probe(p)) };
        let _ = frame(out, &serde_json::to_vec(&r).unwrap_or_default());
        let _ = out.flush();
        return 0;
    }
    if bytes.len() > MAX_INPUT {
        let r = Response::Error { code: "too_big".into(), detail: String::new() };
        let _ = frame(out, &serde_json::to_vec(&r).unwrap_or_default());
        return 0;
    }
    if req.owner_eval {
        return serve_owner_eval(bytes, &req, out, lib_dir);
    }
    // A panic is a failed conversion with a reason, not a dead worker with nothing to say.
    // Images already given out mean nothing without a final answer.
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        convert_stream(bytes, &req, lib_dir, limit, &mut |e| {
            match e {
                Emit::Event(ev) => frame(out, &serde_json::to_vec(&Response::Progress { ev }).unwrap_or_default())?,
                Emit::Image(png) => frame(out, &png)?,
            }
            out.flush()
        })
    }))
    .unwrap_or_else(|p| Err(("internal".to_string(), panic_text(p.as_ref()))));
    let r = match res {
        Ok(doc) => Response::Ok { doc: Box::new(doc) },
        Err((code, detail)) => Response::Error { code, detail },
    };
    let answer = frame(out, &serde_json::to_vec(&r).unwrap_or_default()).and_then(|()| out.flush());
    if answer.is_err() && matches!(r, Response::Ok { .. }) {
        return 3;
    }
    0
}

/// Owner-eval in the worker: a `start` frame with the page count (the parent's time limit grows
/// with it), then one [`Response::OwnerEval`] or a fixed error code with an empty detail.
fn serve_owner_eval(bytes: &[u8], req: &Request, out: &mut impl Write, lib_dir: &Path) -> i32 {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        owner_eval::run(bytes, req, lib_dir, &mut |pages| {
            let _ = frame(out, &serde_json::to_vec(&Response::Progress { ev: Progress::Start { pages } }).unwrap_or_default()).and_then(|()| out.flush());
        })
    }))
    .unwrap_or(Err("internal"));
    let r = match res {
        Ok(c) => Response::OwnerEval { counters: Box::new(c) },
        Err(code) => Response::Error { code: code.into(), detail: String::new() },
    };
    let answer = frame(out, &serde_json::to_vec(&r).unwrap_or_default()).and_then(|()| out.flush());
    if answer.is_err() && matches!(r, Response::OwnerEval { .. }) {
        return 3;
    }
    0
}

static READ_DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();
static VC_RUNTIME_DIR: OnceLock<Option<PathBuf>> = OnceLock::new();

/// The folder the worker loads the C++ runtime from. Normally left unset: a package's worker then
/// gets its framework package's folder and any other worker none (the Redistributable, in
/// System32). Nothing is granted for it: Windows lets every AppContainer read a package's folder
/// (`ALL APPLICATION PACKAGES`), so no capability is needed either.
pub fn set_vc_runtime_dir(dir: Option<PathBuf>) {
    let _ = VC_RUNTIME_DIR.set(dir);
}

fn vc_runtime_dir() -> Option<&'static PathBuf> {
    VC_RUNTIME_DIR.get_or_init(|| platform::store::is_packaged().then(platform::store::vc_framework_dir).flatten()).as_ref()
}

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
/// through the gate to `on_event`; returns the answer followed by the page images,
/// in the order they came, or nothing without an answer.
fn read_output(r: &mut impl Read, max_pages: u32, on_event: &mut dyn FnMut(Progress)) -> Result<Vec<Vec<u8>>, (String, String)> {
    let bad = |m: String| ("internal".to_string(), m);
    let mut gate = ProgressGate::default();
    let mut answer: Option<Vec<u8>> = None;
    let mut images: Vec<Vec<u8>> = Vec::new();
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
        if f.starts_with(PNG_SIGNATURE) {
            if answer.is_none() && gate.pages.is_none() {
                return Err(bad("worker page image before start".into()));
            }
            images.push(f);
            continue;
        }
        if answer.is_some() {
            return Err(bad("worker page image is not a PNG".into()));
        }
        match serde_json::from_slice::<Response>(&f) {
            Ok(Response::Progress { ev }) => {
                if f.len() > MAX_PROGRESS_FRAME {
                    return Err(bad("progress frame too large".into()));
                }
                gate.check(&ev).map_err(|m| bad(format!("worker progress refused: {m}")))?;
                if let Progress::Start { pages } = &ev {
                    cap = output_cap((*pages).min(max_pages));
                }
                on_event(ev);
            }
            Ok(_) => answer = Some(f),
            Err(e) => return Err(bad(format!("worker answer: {e}"))),
        }
    }
    Ok(match answer {
        Some(a) => std::iter::once(a).chain(images).collect(),
        None => Vec::new(),
    })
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
    run_child_env(exe, req, bytes, on_event, cancel, &[])
}

/// [`run_child`] with extra variables for the worker's (otherwise empty) environment.
fn run_child_env(
    exe: &Path,
    req: &Request,
    bytes: &[u8],
    on_event: &mut dyn FnMut(Progress),
    cancel: &Cancel,
    extra_env: &[(&'static str, std::ffi::OsString)],
) -> Result<(Vec<Vec<u8>>, platform::sandbox::Level), (String, String)> {
    let internal = |d: String| ("internal".to_string(), d);
    // No worker exe: no conversion (never a fallback to anything else).
    if !exe.is_file() {
        return Err(("sandbox".to_string(), format!("{} is missing", exe.display())));
    }
    // Every folder the worker looks for models in (`models::dirs` includes <exe dir>/models).
    // Its environment is empty, so it is also told where the downloads folder is.
    let mut dirs = READ_DIRS.get().cloned().unwrap_or_default();
    for d in models::dirs() {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    let mut env = vec![("INSTACONVERT_MODELS_DIR", models::download_dir().into_os_string())];
    if let Some(d) = vc_runtime_dir() {
        env.push((ocr_common::VC_RUNTIME_DIR_ENV, d.clone().into_os_string()));
    }
    env.extend(extra_env.iter().cloned());
    let spec =
        platform::sandbox::Spec { exe, args: &[ARG], env: &env, memory: platform::job::WORKER_MEMORY_BYTES, min_level: required_level(), read_dirs: &dirs };
    let max_pages = pages_bound(bytes);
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
            deadline.store(run_limit_ms(base_run_ms(), (*pages).min(max_pages)), std::sync::atomic::Ordering::Relaxed);
        }
        on_event(ev);
    };
    let out = read_output(&mut stdout, max_pages, &mut on_event);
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
    // What the stream said on the way, to hold the answer to it.
    let (mut announced, mut page_events) = (None, 0usize);
    let mut on_event = |ev: Progress| {
        match &ev {
            Progress::Start { pages } => announced = Some(*pages as usize),
            Progress::Page { .. } => page_events += 1,
        }
        on_event(ev);
    };
    let (mut frames, _level) = run_child(exe, req, bytes, &mut on_event, cancel)?;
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
            // Every page the worker announced came back, in order: none was lost on the way.
            if announced != Some(pages.len()) || page_events != pages.len() {
                return Err(internal(format!("{} pages announced, {page_events} reported, {} in the document", announced.unwrap_or(0), pages.len())));
            }
            if let Some(i) = doc.pages.iter().enumerate().position(|(i, p)| p.i != i as u32) {
                return Err(internal(format!("page {} is out of place in the document", i + 1)));
            }
            // Headers only: the server decodes later, under the same limits.
            if let Some(i) = pages.iter().zip(&doc.pages).position(|(png, pg)| gray_png_size(png) != Some((pg.width, pg.height))) {
                return Err(internal(format!("page image {i} does not match its page")));
            }
            Ok(Output { pages, doc })
        }
        Response::Error { code, detail } => Err((code, detail)),
        Response::Probe { .. } | Response::Progress { .. } | Response::OwnerEval { .. } => Err(internal("unexpected answer".into())),
    }
}

/// Run a [`Probe`] in the sandboxed worker; returns the level it ran at and what it could do.
pub fn probe_in_child(exe: &Path, probe: Probe) -> Result<(platform::sandbox::Level, ProbeReport), (String, String)> {
    let req = Request { name: None, mode: model::Mode::Fast, password: None, probe: Some(probe), keep_unread: false, owner_eval: false };
    let (frames, level) = run_child(exe, &req, &[], &mut |_| {}, &Cancel::default())?;
    match serde_json::from_slice::<Response>(&frames[0]) {
        Ok(Response::Probe { report }) => Ok((level, *report)),
        _ => Err(("internal".into(), "not a probe answer".into())),
    }
}

/// The same probe without a sandbox (in this process): the positive control.
pub fn probe_here(probe: &Probe) -> ProbeReport {
    run_probe(probe)
}

/// The data-folder override (CLAUDE.md), passed to an owner-eval worker when set.
const DATA_DIR_ENV: &str = model::ids::DATA_ENV;

/// Owner-eval in the sandboxed worker: one text-layer PDF in, counters out (same sandbox, limits
/// and timeouts as [`convert_in_child`]). Errors are fixed codes ([`owner_eval::CODES`]), never
/// document content. The worker's counters are refused unless they add up and the answer carries
/// nothing else (no page images).
pub fn owner_eval_in_child(exe: &Path, bytes: &[u8]) -> Result<model::owner_eval::OwnerEvalCounters, &'static str> {
    let req = Request { name: None, mode: model::Mode::Fast, password: None, probe: None, keep_unread: false, owner_eval: true };
    // The per-run data folder the CLI chose, and nothing else (never RUST_BACKTRACE).
    let env: Vec<(&'static str, std::ffi::OsString)> = std::env::var_os(DATA_DIR_ENV).map(|d| (DATA_DIR_ENV, d)).into_iter().collect();
    let (frames, _level) = run_child_env(exe, &req, bytes, &mut |_| {}, &Cancel::default(), &env).map_err(|(code, _)| owner_eval::fixed_code(&code))?;
    if frames.len() != 1 {
        return Err("internal");
    }
    match serde_json::from_slice::<Response>(&frames[0]).map_err(|_| "internal")? {
        Response::OwnerEval { counters } if owner_eval::plausible(&counters, pages_bound(bytes)) => Ok(*counters),
        Response::Error { code, .. } => Err(owner_eval::fixed_code(&code)),
        _ => Err("internal"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_cpp_runtime_has_its_own_error_code() {
        assert_eq!(engine_missing_code(true), "no_vc_runtime");
        assert_eq!(engine_missing_code(false), "no_engine");
    }

    #[test]
    fn where_a_runtime_dll_came_from() {
        let of = |p: &str| VcSource::of(Some(p));
        assert_eq!(
            of(r"C:\Program Files\WindowsApps\Microsoft.VCLibs.140.00.UWPDesktop_14.0.33728.0_x64__8wekyb3d8bbwe\vcruntime140.dll"),
            VcSource::Framework
        );
        assert_eq!(of(r"D:\WindowsApps\microsoft.vclibs.140.00.uwpdesktop_14.0.33728.0_x64__8wekyb3d8bbwe\MSVCP140.dll"), VcSource::Framework);
        assert_eq!(of(r"C:\Windows\System32\VCRUNTIME140.dll"), VcSource::System32);
        // Not the framework for desktop apps, and not System32: neither is the clean-PC case.
        assert_eq!(of(r"C:\Program Files\WindowsApps\Microsoft.VCLibs.140.00_14.0.33519.0_x64__8wekyb3d8bbwe\vcruntime140.dll"), VcSource::Elsewhere);
        assert_eq!(of(r"C:\app\vcruntime140.dll"), VcSource::Elsewhere);
        assert_eq!(VcSource::of(None), VcSource::NotLoaded);
    }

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
        let r = read_output(&mut stream.as_slice(), MAX_PAGES, &mut |e| got.push(e));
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

    fn request() -> Request {
        Request { name: Some("x.png".into()), mode: model::Mode::Fast, password: None, probe: None, keep_unread: false, owner_eval: false }
    }

    /// No engine is linked into this test: a scan cannot be read, and must not "succeed".
    #[test]
    fn a_scan_without_readers_is_a_typed_error_not_an_empty_document() {
        let r = convert_bytes(&synthetic_scan_png(), &request(), Path::new("."));
        assert!(matches!(&r, Err((code, _)) if code == "no_engine"), "{:?}", r.as_ref().map(|o| &o.doc.summary));
    }

    /// Asked for by the parent when the user chose online: the images come back, and the
    /// document says it would have been refused.
    #[test]
    fn a_scan_without_readers_keeps_its_images_only_when_asked() {
        let req = Request { keep_unread: true, ..request() };
        let out = convert_bytes(&synthetic_scan_png(), &req, Path::new(".")).unwrap();
        assert_eq!(out.pages.len(), 1);
        assert_eq!(out.doc.pages.len(), 1);
        assert!(would_be_refused(&out.doc));
        assert!(out.doc.flags.iter().any(|f| f.reason == "pipe_engine_missing" && f.is_open()));
        assert_ne!(out.doc.summary.state, model::State::Consistent);
    }

    #[test]
    fn an_empty_document_is_never_a_success() {
        let blank = png(&image::GrayImage::from_pixel(800, 600, image::Luma([255])));
        let r = convert_bytes(&blank, &request(), Path::new("."));
        assert!(matches!(&r, Err((code, _)) if code == "no_text_read"), "{:?}", r.as_ref().map(|o| &o.doc.summary));
    }

    #[test]
    fn a_page_with_ink_and_nothing_read_is_refused_even_beside_a_good_page() {
        let t = model::build::table("t0", model::Shape::NoTotal, &[("a", model::Role::Amount)], &[&["1,000"]]);
        let mut d = model::build::doc(vec![t]);
        d.pages = vec![model::Page { i: 0, ..Default::default() }, model::Page { i: 1, ..Default::default() }];
        assert!(refuse_unread(&d, &[false, false]).is_ok(), "row 0 is on page 0; page 1 is blank");
        assert!(refuse_unread(&d, &[false, true]).is_ok(), "one unread page does not lose the rest");
        d.tables.clear();
        let r = refuse_unread(&d, &[true, true]);
        assert!(matches!(&r, Err((code, _)) if code == "no_text_read"), "nothing read from the whole document: {r:?}");
    }

    #[test]
    fn a_page_with_ink_that_gave_nothing_is_an_open_error_on_that_page() {
        let t = model::build::table("t0", model::Shape::NoTotal, &[("a", model::Role::Amount)], &[&["1,000"]]);
        let mut d = model::build::doc(vec![t]);
        d.pages = (0..3).map(|i| model::Page { i, ..Default::default() }).collect();
        let open = d.summary.open;
        flag_unread_pages(&mut d, &[false, false, false]);
        assert_eq!(d.summary.open, open, "row 0 is on page 0; pages 1 and 2 are blank");
        flag_unread_pages(&mut d, &[true, true, false]);
        let unread: Vec<_> = d.flags.iter().filter(|f| f.reason == "pipe_page_unread").collect();
        assert_eq!(unread.len(), 1, "only page 2: page 1 was read and page 3 is blank");
        assert_eq!(unread[0].args.get("page").map(String::as_str), Some("2"));
        assert_eq!(d.flags[0].reason, "pipe_page_unread", "first in review");
        assert_eq!(unread[0].severity, model::Severity::Error);
        assert_eq!(d.summary.open, open + 1);
        assert_ne!(d.summary.state, model::State::Consistent, "not consistent while it is open");
        let ids: std::collections::HashSet<_> = d.flags.iter().map(|f| f.id.clone()).collect();
        assert_eq!(ids.len(), d.flags.len(), "ids stay unique");
        let kept = d.flags.len();
        pipeline::revalidate(&mut d);
        assert!(d.flags.iter().any(|f| f.reason == "pipe_page_unread"), "a later check run keeps it: {kept} flags before");
    }

    #[test]
    fn a_scan_shadow_at_the_edge_is_not_ink() {
        let mut g = image::GrayImage::from_pixel(1000, 1000, image::Luma([255]));
        for y in 0..1000 {
            for x in 0..30 {
                g.put_pixel(x, y, image::Luma([0]));
            }
        }
        assert!(!has_ink(&g));
        assert!(has_ink(&image::load_from_memory(&synthetic_scan_png()).unwrap().to_luma8()));
    }

    /// An empty ruled form has plenty of ink and nothing to read; the same form with writing has.
    #[test]
    fn ruling_lines_alone_are_not_writing() {
        let mut g = image::GrayImage::from_pixel(1650, 1275, image::Luma([255]));
        let mut rect = |x0: u32, y0: u32, w: u32, h: u32| {
            for y in y0..y0 + h {
                for x in x0..x0 + w {
                    g.put_pixel(x, y, image::Luma([0]));
                }
            }
        };
        for r in 0..=30 {
            rect(100, 100 + r * 35, 1450, 2);
        }
        for c in 0..=8 {
            rect(100 + c * 181, 100, 2, 1050);
        }
        assert!(has_ink(&g), "the lines are ink");
        assert!(!has_writing(&g), "but nothing to read");
        for i in 0..6 {
            // Inside a cell: touching a ruling line, a glyph would count as part of the grid.
            for y in 142..164 {
                for x in 300 + i * 22..314 + i * 22 {
                    g.put_pixel(x, y, image::Luma([0]));
                }
            }
        }
        assert!(has_writing(&g), "six glyphs in a cell");
        assert!(has_writing(&image::load_from_memory(&synthetic_scan_png()).unwrap().to_luma8()));
    }

    /// The worker's page count may only raise its limits up to what the input can hold.
    #[test]
    fn an_untrusted_page_count_cannot_raise_the_limits() {
        assert_eq!(pages_bound(&synthetic_scan_png()), 1);
        assert_eq!(pages_bound(b"not a document"), 1);
        let mut small_pdf = b"%PDF-1.7\n".to_vec();
        small_pdf.resize(10 * MIN_PDF_BYTES_PER_PAGE, b' ');
        assert_eq!(pages_bound(&small_pdf), 10);
        small_pdf.resize((MAX_PAGES as usize + 10) * MIN_PDF_BYTES_PER_PAGE, b' ');
        assert_eq!(pages_bound(&small_pdf), MAX_PAGES);
        // A one-page input claiming 500 pages keeps the one-page output cap.
        let mut s = progress(serde_json::json!({ "ev": "start", "pages": 500 }));
        s.extend(json_frame(serde_json::json!({ "status": "error", "code": "x", "detail": "" })));
        let mut big = PNG.to_vec();
        big.resize(output_cap(1) / 2, 0);
        for _ in 0..3 {
            s.extend(frame_bytes(&big));
        }
        let r = read_output(&mut s.as_slice(), 1, &mut |_| {});
        assert!(matches!(&r, Err((code, _)) if code == "too_big"), "{:?}", r.as_ref().map(Vec::len));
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

    /// Images come before the answer now; the parent hands back the answer first.
    #[test]
    fn images_may_come_before_the_answer_and_stay_in_order() {
        let mut s = progress(serde_json::json!({ "ev": "start", "pages": 2 }));
        s.extend(progress(serde_json::json!({ "ev": "page", "i": 0, "columns": [], "rows": [], "flags": 0 })));
        s.extend(frame_bytes(b"\x89PNG\r\n\x1a\nfirst"));
        s.extend(progress(serde_json::json!({ "ev": "page", "i": 1, "columns": [], "rows": [], "flags": 0 })));
        s.extend(frame_bytes(b"\x89PNG\r\n\x1a\nsecond"));
        s.extend(json_frame(serde_json::json!({ "status": "error", "code": "corrupt", "detail": "" })));
        let (r, got) = read(s);
        let f = r.unwrap();
        assert_eq!(got.len(), 3);
        assert_eq!(f.len(), 3);
        assert!(f[0].starts_with(b"{"), "the answer first");
        assert!(f[1].ends_with(b"first") && f[2].ends_with(b"second"));
    }

    #[test]
    fn images_without_an_answer_are_no_answer() {
        let mut s = progress(serde_json::json!({ "ev": "start", "pages": 2 }));
        s.extend(frame_bytes(PNG));
        assert!(read(s).0.unwrap().is_empty(), "a worker that died after some pages said nothing");
    }

    #[test]
    fn an_image_before_start_is_refused() {
        let (r, _) = read(frame_bytes(PNG));
        assert!(r.is_err());
    }

    /// The images before the answer count against the same cap as those after it.
    #[test]
    fn the_output_cap_applies_to_images_before_the_answer() {
        let mut s = progress(serde_json::json!({ "ev": "start", "pages": 1 }));
        let mut big = PNG.to_vec();
        big.resize(OUTPUT_PER_PAGE, 0);
        for _ in 0..(output_cap(1) / OUTPUT_PER_PAGE) + 1 {
            s.extend(frame_bytes(&big));
        }
        assert!(matches!(read(s).0, Err((code, _)) if code == "too_big"));
    }

    #[test]
    fn every_page_must_be_accounted_for() {
        let t = model::build::table("t0", model::Shape::NoTotal, &[("a", model::Role::Amount)], &[&["1,000"]]);
        let mut d = model::build::doc(vec![t]);
        d.source.pages = 3;
        d.pages = (0..3).map(|i| model::Page { i, ..Default::default() }).collect();
        assert!(account_for_pages(&d, 3, 3).is_ok());
        assert!(account_for_pages(&d, 3, 2).is_err(), "an image was not given out");
        assert!(account_for_pages(&d, 4, 4).is_err(), "a page is not in the document");
        let mut gap = d.clone();
        gap.pages.remove(1);
        let r = account_for_pages(&gap, 3, 3);
        assert!(matches!(&r, Err((code, m)) if code == "internal" && m.contains("page 2")), "{r:?}");
        let mut extra = d.clone();
        extra.pages.push(model::Page { i: 3, ..Default::default() });
        assert!(account_for_pages(&extra, 3, 3).is_err());
        let mut short_source = d;
        short_source.source.pages = 2;
        assert!(account_for_pages(&short_source, 3, 3).is_err());
    }

    /// A PDF of ruled tables with a text layer: no reader needed. `bad` pages point nowhere.
    fn table_pdf(pages: usize, bad: &[usize]) -> Vec<u8> {
        let kid = |i: usize| if bad.contains(&i) { "9999 0 R".to_string() } else { format!("{} 0 R", 4 + 2 * i) };
        let mut objs = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            format!("<< /Type /Pages /Kids [{}] /Count {pages} >>", (0..pages).map(kid).collect::<Vec<_>>().join(" ")),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];
        let xs = [30, 120, 280];
        for i in 0..pages {
            let mut c = String::from("0.8 w\n");
            for r in 0..=7 {
                let y = 700 - 24 * r;
                c += &format!("{} {y} m {} {y} l S\n", xs[0], xs[2]);
            }
            for x in xs {
                c += &format!("{x} 700 m {x} {} l S\n", 700 - 24 * 7);
            }
            let mut text = |x: i32, y: i32, t: &str| c += &format!("BT /F1 9 Tf {x} {y} Td ({t}) Tj ET\n");
            text(xs[0] + 6, 682, "No.");
            text(xs[1] + 6, 682, "Amount");
            for r in 0..6 {
                let y = 682 - 24 * (r + 1);
                text(xs[0] + 6, y, &(r + 1).to_string());
                text(xs[1] + 6, y, &format!("{},{:03}.50", i + 1, 100 + r));
            }
            objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 800] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>", 5 + 2 * i));
            objs.push(format!("<< /Length {} >>\nstream\n{c}\nendstream", c.len()));
        }
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offs = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offs.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
        for o in offs {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
        out
    }

    fn pdfium_dir() -> Option<PathBuf> {
        let name = if cfg!(windows) { "pdfium.dll" } else { "libpdfium.so" };
        std::env::var_os("PDFIUM_DIR").map(PathBuf::from).filter(|d| d.join(name).is_file())
    }

    fn request_stream(bytes: &[u8]) -> Vec<u8> {
        let mut v = serde_json::to_vec(&Request {
            name: Some("long.pdf".into()),
            mode: model::Mode::Fast,
            password: None,
            probe: None,
            keep_unread: false,
            owner_eval: false,
        })
        .unwrap();
        v.push(b'\n');
        v.extend_from_slice(bytes);
        v
    }

    /// The real protocol, end to end, without a process: what the worker writes is what the
    /// parent's reader accepts, each page's event then its image, the answer last.
    #[test]
    fn a_long_document_streams_its_pages_as_they_finish() {
        let Some(dir) = pdfium_dir() else {
            eprintln!("skip: pdfium not found (set PDFIUM_DIR)");
            return;
        };
        let bytes = table_pdf(7, &[]);
        for limit in [pdf::BatchLimit { pages: 1, pixels: u64::MAX }, pdf::BatchLimit { pages: 3, pixels: u64::MAX }, pdf::BatchLimit::DEFAULT] {
            let mut out = Vec::new();
            assert_eq!(serve(&mut request_stream(&bytes).as_slice(), &mut out, &dir, limit), 0);
            // In order on the wire: start, then event + image per page, then the answer.
            let mut wire = out.as_slice();
            let mut kinds = Vec::new();
            while let Some(f) = read_frame(&mut wire, MAX_FRAME).unwrap() {
                kinds.push(if f.starts_with(PNG_SIGNATURE) { 'i' } else { 'j' });
            }
            let want = format!("j{}j", "ji".repeat(7));
            assert_eq!(kinds.into_iter().collect::<String>(), want, "{limit:?}");
            let (frames, events) = read(out);
            let frames = frames.unwrap();
            let Ok(Response::Ok { doc }) = serde_json::from_slice::<Response>(&frames[0]) else { panic!("no document") };
            assert_eq!(frames.len(), 8);
            assert_eq!(doc.pages.len(), 7);
            for (i, (png, p)) in frames[1..].iter().zip(&doc.pages).enumerate() {
                assert_eq!(p.i, i as u32);
                assert_eq!(gray_png_size(png), Some((p.width, p.height)), "image {i}");
            }
            // The streamed rows are the document's rows, under the same ids, page by page.
            assert_eq!(events[0], Progress::Start { pages: 7 });
            let strip = |ev: &Progress| match ev {
                Progress::Page { i, columns, rows, .. } => Some((*i, columns.clone(), rows.clone())),
                Progress::Start { .. } => None,
            };
            let streamed: Vec<_> = events.iter().filter_map(strip).collect();
            let finished: Vec<_> = page_events(&doc).iter().filter_map(strip).collect();
            assert_eq!(streamed, finished, "{limit:?}");
            assert!(streamed.iter().all(|(_, c, r)| !c.is_empty() && r.len() >= 6), "every page has its table");
        }
    }

    #[test]
    fn a_page_that_cannot_be_loaded_is_a_typed_error_after_the_pages_before_it() {
        let Some(dir) = pdfium_dir() else { return };
        let bytes = table_pdf(5, &[3]);
        let mut out = Vec::new();
        assert_eq!(serve(&mut request_stream(&bytes).as_slice(), &mut out, &dir, pdf::BatchLimit { pages: 2, pixels: u64::MAX }), 0);
        let (frames, events) = read(out);
        let frames = frames.unwrap();
        assert_eq!(events[0], Progress::Start { pages: 5 });
        // Pages 1 and 2 went out, then the batch holding page 4 failed.
        assert_eq!(frames.len(), 3, "the answer and two images");
        match serde_json::from_slice::<Response>(&frames[0]).unwrap() {
            Response::Error { code, detail } => {
                assert_eq!(code, "corrupt");
                assert!(detail.contains("page 4"), "{detail}");
            }
            other => panic!("a document without page 4: {other:?}"),
        }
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
        let req = Request { name: None, mode: model::Mode::Fast, password: None, probe: None, keep_unread: false, owner_eval: false };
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
        let req = Request { name: None, mode: model::Mode::Fast, password: None, probe: None, keep_unread: false, owner_eval: false };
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
        let req = Request { name: None, mode: model::Mode::Fast, password: None, probe: None, keep_unread: false, owner_eval: false };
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
        let req = Request { name: None, mode: model::Mode::Fast, password: None, probe: None, keep_unread: false, owner_eval: false };
        let r = convert_in_child_with(&exe, b"x", &req, &mut |_| {}, &c);
        assert!(matches!(&r, Err((code, _)) if code == "cancelled"), "{:?}", r.err());
        assert!(t0.elapsed() < std::time::Duration::from_secs(10), "cancel waited for the worker");
    }
}
