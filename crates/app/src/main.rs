//! instaconvert.exe
//!
//! - (no args)          the app window (single instance)
//! - `--serve [port]`   server only, for tests and browser development (no window, no mutex)
//! - `--worker`         the sandboxed conversion process (stdin → stdout), started by the app
//! - `--cli <file> [--out <path>] [--format xlsx|docx|txt] [--json]`  convert from a terminal
//! - `--selftest`       check the package is complete (DLLs, models, registrations)

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod linked;
#[cfg(windows)]
mod window;

use std::path::PathBuf;
use std::sync::mpsc;

fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("."))
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some(worker::ARG) => std::process::exit(worker::serve_stdio(&exe_dir())),
        Some("--serve") => {
            let port = args.get(2).and_then(|p| p.parse().ok()).unwrap_or(8791);
            serve_only(port)
        }
        Some("--cli") => std::process::exit(cli(&args[2..])),
        Some("--selftest") => std::process::exit(selftest()),
        _ => run_window(),
    }
}

fn state() -> anyhow::Result<server::AppState> {
    let paths = platform::data::Paths::resolve()?;
    platform::crash::install(&paths.crash);
    let in_process = std::env::var_os("INSTACONVERT_IN_PROCESS").is_some() && cfg!(debug_assertions);
    let exe = if in_process { None } else { std::env::current_exe().ok() };
    Ok(server::AppState::new(paths, exe, exe_dir()))
}

fn serve_only(port: u16) -> anyhow::Result<()> {
    let st = state()?;
    let token = st.token.clone();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        if let Ok(port) = rx.recv() {
            // The token is printed so test harnesses can call the API.
            println!("{} listening on http://127.0.0.1:{port}/ token={token}", model::APP_NAME);
        }
    });
    tokio::runtime::Runtime::new()?.block_on(server::run(st, port, tx))
}

fn run_window() -> anyhow::Result<()> {
    let Some(_instance) = platform::single_instance::acquire() else {
        return Ok(()); // the running window was focused
    };
    let st = state()?;
    let webview_dir = st.paths.webview.clone();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
        if let Err(e) = rt.block_on(server::run(st, 0, tx)) {
            eprintln!("server error: {e:#}");
        }
    });
    let port = rx.recv()?;
    #[cfg(windows)]
    return window::run(&format!("http://127.0.0.1:{port}/"), &webview_dir);
    #[cfg(not(windows))]
    {
        let _ = webview_dir;
        println!("{} runs as a window on Windows only; UI at http://127.0.0.1:{port}/ (see --serve)", model::APP_NAME);
        loop {
            std::thread::park();
        }
    }
}

fn cli(args: &[String]) -> i32 {
    let Some(input) = args.first() else {
        eprintln!("usage: instaconvert --cli <file> [--out <path>] [--format xlsx|docx|txt] [--json] [--lang ar|en]");
        return 2;
    };
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let bytes = match std::fs::read(input) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{input}: {e}");
            return 2;
        }
    };
    let name = std::path::Path::new(input).file_name().map(|n| n.to_string_lossy().into_owned());
    let req = worker::Request { name, mode: model::Mode::Fast, password: opt("--password") };
    let out = match worker::convert_bytes(&bytes, &req, &exe_dir()) {
        Ok(o) => o,
        Err((code, detail)) => {
            eprintln!("error: {code} {detail}");
            return 1;
        }
    };
    if args.iter().any(|a| a == "--json") {
        println!("{}", serde_json::to_string_pretty(&out.doc).unwrap_or_default());
    }
    if let Some(path) = opt("--out") {
        let fmt = opt("--format").unwrap_or_else(|| path.rsplit('.').next().unwrap_or("xlsx").to_string());
        let Some(ex) = model::exporter(&fmt) else {
            eprintln!("unknown format {fmt}");
            return 2;
        };
        let lang = model::Lang::parse(&opt("--lang").unwrap_or_else(|| "ar".into()));
        let mut buf = Vec::new();
        if let Err(e) = ex.export(&out.doc, &model::ExportOpts { lang, review: true, images: None }, &mut buf) {
            eprintln!("export: {e}");
            return 1;
        }
        if let Err(e) = std::fs::write(&path, buf) {
            eprintln!("{path}: {e}");
            return 1;
        }
    }
    let s = &out.doc.summary;
    eprintln!("rows={} open={} state={:?} diff={}", s.rows, s.open, s.state, s.diff.clone().unwrap_or_default());
    0
}

fn selftest() -> i32 {
    let dir = exe_dir();
    let mut ok = true;
    let mut say = |good: bool, what: &str| {
        println!("{} {what}", if good { "ok  " } else { "FAIL" });
        ok &= good;
    };
    let pdfium = if cfg!(windows) { "pdfium.dll" } else { "libpdfium.so" };
    say(dir.join(pdfium).is_file(), pdfium);
    say(model::CHECKS.len() >= 7, &format!("{} checks registered", model::CHECKS.len()));
    say(model::exporters().len() >= 3, &format!("{} exporters registered", model::exporters().len()));
    for e in model::ENGINES.iter() {
        say(e.available(), &format!("engine {}", e.id()));
    }
    if ok { 0 } else { 1 }
}
