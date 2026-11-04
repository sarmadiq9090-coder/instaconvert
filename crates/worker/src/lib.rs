//! Worker protocol (`instaconvert.exe --worker`).
//!
//! stdin : one JSON line ([`Request`]), then the raw file bytes until EOF.
//! stdout: frames `[u32 LE length][bytes]`: frame 0 is a JSON [`Response`];
//!         frames 1..=n are the page images (8-bit grayscale PNG) actually used.
//! The worker opens no files and no sockets; the parent puts it in a Job object
//! (kill-on-close, memory cap, no children). The password arrives only on stdin
//! and is never logged or stored.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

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

/// The conversion itself (also used in-process by tests and `--cli`).
pub fn convert_bytes(bytes: &[u8], req: &Request, lib_dir: &Path) -> Result<Output, (String, String)> {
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
    let source = Source { sha256: sha256_hex(bytes), kind: d.kind, pages: d.pages.len() as u32, locked: d.locked, name: req.name.clone() };
    let (doc, images) = pipeline::convert(&d.pages, &pipeline::Options { mode: req.mode, source });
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
    if bytes.len() > MAX_INPUT {
        let r = Response::Error { code: "too_big".into(), detail: String::new() };
        let _ = frame(&mut out, &serde_json::to_vec(&r).unwrap_or_default());
        return 0;
    }
    match convert_bytes(bytes, &req, lib_dir) {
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

/// Parent side: run `exe --worker` in a Job object and collect its answer.
pub fn convert_in_child(exe: &Path, bytes: &[u8], req: &Request) -> Result<Output, (String, String)> {
    let internal = |d: String| ("internal".to_string(), d);
    let job = platform::job::Job::new(platform::job::WORKER_MEMORY_BYTES).map_err(|e| internal(e.to_string()))?;
    let mut cmd = Command::new(exe);
    cmd.arg(ARG).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).env_clear();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
        if let Some(root) = std::env::var_os("SystemRoot") {
            cmd.env("SystemRoot", root); // needed by Windows DLL loading
        }
    }
    let mut child = cmd.spawn().map_err(|e| internal(e.to_string()))?;
    job.assign(&child).map_err(|e| internal(e.to_string()))?;
    let mut stdin = child.stdin.take().ok_or_else(|| internal("stdin".into()))?;
    let header = serde_json::to_vec(req).map_err(|e| internal(e.to_string()))?;
    let payload = bytes.to_vec();
    let writer = std::thread::spawn(move || -> std::io::Result<()> {
        stdin.write_all(&header)?;
        stdin.write_all(b"\n")?;
        stdin.write_all(&payload)
    });
    let mut stdout = child.stdout.take().ok_or_else(|| internal("stdout".into()))?;
    let mut buf = Vec::new();
    stdout.read_to_end(&mut buf).map_err(|e| internal(e.to_string()))?;
    let _ = writer.join();
    let status = child.wait().map_err(|e| internal(e.to_string()))?;
    let mut frames = Vec::new();
    let mut i = 0usize;
    while i + 4 <= buf.len() {
        let n = u32::from_le_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]) as usize;
        i += 4;
        if i + n > buf.len() {
            return Err(internal("truncated worker output".into()));
        }
        frames.push(buf[i..i + n].to_vec());
        i += n;
    }
    let Some(first) = frames.first() else {
        return Err(internal(format!("worker exited ({status}) without an answer")));
    };
    match serde_json::from_slice::<Response>(first).map_err(|e| internal(e.to_string()))? {
        Response::Ok { doc } => {
            let doc = *doc;
            if doc.schema != model::SCHEMA {
                return Err(internal("schema".into()));
            }
            Ok(Output { pages: frames[1..].to_vec(), doc })
        }
        Response::Error { code, detail } => Err((code, detail)),
    }
}
