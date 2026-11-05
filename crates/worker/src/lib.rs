//! Worker protocol (`instaconvert.exe --worker`).
//!
//! stdin : one JSON line ([`Request`]), then the raw file bytes until EOF.
//! stdout: frames `[u32 LE length][bytes]`: zero or more JSON
//!         `Response::Progress` frames (`{ev:"start",pages}`, `{ev:"page",i,columns,rows,flags}`),
//!         then one final JSON [`Response`] (ok / error / probe), then the page
//!         images (8-bit grayscale PNG) actually used.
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
/// Largest input accepted (bytes).
pub const MAX_INPUT: usize = 512 * 1024 * 1024;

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
        res(c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status())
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
        ev: serde_json::Value,
    },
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
pub fn page_events(doc: &Document) -> Vec<serde_json::Value> {
    use serde_json::json;
    (0..doc.source.pages)
        .map(|i| {
            let tables: Vec<&model::Table> = doc.tables.iter().filter(|t| t.rows.iter().any(|r| r.page == i)).collect();
            let columns: Vec<serde_json::Value> =
                tables.first().map(|t| t.columns.iter().map(|c| json!({ "key": c.key, "header": c.header, "role": c.role })).collect()).unwrap_or_default();
            let rows: Vec<serde_json::Value> = tables
                .iter()
                .flat_map(|t| t.rows.iter().filter(|r| r.page == i))
                .map(|r| json!({ "id": r.id, "cells": r.cells.iter().map(|c| json!({ "col": c.col, "raw": c.raw })).collect::<Vec<_>>() }))
                .collect();
            let flags = doc.flags.iter().filter(|f| f.crop_ref.as_ref().is_some_and(|c| c.page == i)).count();
            json!({ "ev": "page", "i": i, "columns": columns, "rows": rows, "flags": flags })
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
pub fn convert_bytes_with(bytes: &[u8], req: &Request, lib_dir: &Path, on_event: &mut dyn FnMut(serde_json::Value)) -> Result<Output, (String, String)> {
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
    on_event(serde_json::json!({ "ev": "start", "pages": d.pages.len() }));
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

fn read_frame(r: &mut impl Read) -> std::io::Result<Option<Vec<u8>>> {
    let mut n = [0u8; 4];
    match r.read_exact(&mut n) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let n = u32::from_le_bytes(n) as usize;
    if n > MAX_INPUT {
        return Err(std::io::Error::other("frame too large"));
    }
    let mut b = vec![0u8; n];
    r.read_exact(&mut b)?;
    Ok(Some(b))
}

/// Run `exe --worker` sandboxed: send the request (+ bytes); progress events go
/// to `on_event`; returns the final answer's frames and the level used.
fn run_child(
    exe: &Path,
    req: &Request,
    bytes: &[u8],
    on_event: &mut dyn FnMut(serde_json::Value),
    cancel: &Cancel,
) -> Result<(Vec<Vec<u8>>, platform::sandbox::Level), (String, String)> {
    let internal = |d: String| ("internal".to_string(), d);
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
    let mut frames = Vec::new();
    let mut read_err = None;
    loop {
        match read_frame(&mut stdout) {
            Ok(Some(f)) => {
                // Progress frames come before the final answer.
                if frames.is_empty()
                    && let Ok(Response::Progress { ev }) = serde_json::from_slice::<Response>(&f)
                {
                    on_event(ev);
                    continue;
                }
                frames.push(f);
            }
            Ok(None) => break,
            Err(e) => {
                read_err = Some(e);
                break;
            }
        }
    }
    let _ = writer.join();
    let code = child.lock().unwrap_or_else(|e| e.into_inner()).wait().map_err(|e| internal(e.to_string()))?;
    if cancel.is_cancelled() {
        return Err(("cancelled".into(), String::new()));
    }
    if let Some(e) = read_err {
        return Err(internal(e.to_string()));
    }
    if frames.is_empty() {
        if code >= 0xC000_0000 {
            platform::crash::worker_died(code);
        }
        return Err(internal(format!("worker exited (0x{code:08x}) without an answer")));
    }
    Ok((frames, level))
}

/// Parent side: convert in the sandboxed worker.
pub fn convert_in_child(exe: &Path, bytes: &[u8], req: &Request) -> Result<Output, (String, String)> {
    convert_in_child_with(exe, bytes, req, &mut |_| {}, &Cancel::default())
}

/// [`convert_in_child`] with streaming events and cancellation.
pub fn convert_in_child_with(
    exe: &Path,
    bytes: &[u8],
    req: &Request,
    on_event: &mut dyn FnMut(serde_json::Value),
    cancel: &Cancel,
) -> Result<Output, (String, String)> {
    let internal = |d: String| ("internal".to_string(), d);
    let (frames, _level) = run_child(exe, req, bytes, on_event, cancel)?;
    match serde_json::from_slice::<Response>(&frames[0]).map_err(|e| internal(e.to_string()))? {
        Response::Ok { doc } => {
            let doc = *doc;
            if doc.schema != model::SCHEMA {
                return Err(internal("schema".into()));
            }
            Ok(Output { pages: frames[1..].to_vec(), doc })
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
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[0]["columns"][1]["key"], "amount");
        assert_eq!(ev[0]["rows"].as_array().unwrap().len(), 2);
        assert_eq!(ev[0]["rows"][0]["cells"][1]["raw"], "10.00");
        assert_eq!(ev[1]["rows"].as_array().unwrap().len(), 0);
        assert!(ProbeReport { connect: Some("denied: x".into()), ..Default::default() }.all_denied());
        assert!(!ProbeReport { spawn: Some("ok".into()), ..Default::default() }.all_denied());
    }
}
