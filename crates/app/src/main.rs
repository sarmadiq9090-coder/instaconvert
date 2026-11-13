//! instaconvert.exe
//!
//! - (no args) / `<files…>` / `--open <files…>`  the app window (single instance;
//!   a later launch hands its files to the running one over the instance pipe)
//! - `--serve [port]`   server only, for tests and browser development (no window, no mutex)
//! - `--worker`         the sandboxed conversion process (stdin → stdout), started by the app
//! - `--cli <file> [--out <path>] [--format xlsx|docx|txt] [--json]`  convert from a terminal
//! - `--cli owner-eval` / `--cli verify-metrics [path]`  the owner's own evaluation (`owner_eval`)
//! - `--selftest`       check the install: DLLs, registrations, sandbox, Store mode, updater
//! - `--version`
//! - `--update-check` / `--update-apply`  portable build only: the updater from a terminal (CI)
//! - `--after-update`   added by the updater when it starts the new version
//!
//! Builds: the portable build has the `updater` feature (default); the Store
//! (MSIX) build is `--no-default-features --features store` (no updater code).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod linked;
mod owner_eval;
#[cfg(windows)]
mod window;

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

/// The app's folder, read once at start (a rollback may later move the running
/// exe into `.update\trash`; the folder stays the one we started from).
fn exe_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("."))).clone()
}

fn main() -> anyhow::Result<()> {
    let mut args: Vec<String> = std::env::args().collect();
    let _ = exe_dir();
    if args.get(1).map(String::as_str) == Some(worker::ARG) {
        // The worker: nothing else runs in it (no crash hook: it cannot write files).
        std::process::exit(worker::serve_stdio(&exe_dir()));
    }
    let after_update = args.iter().any(|a| a == "--after-update");
    args.retain(|a| a != "--after-update");
    match args.get(1).map(String::as_str) {
        Some("--serve") => {
            let port = args.get(2).and_then(|p| p.parse().ok()).unwrap_or(8791);
            serve_only(port)
        }
        Some("--cli") => {
            platform::single_instance::attach_parent_console();
            std::process::exit(cli(&args[2..]))
        }
        Some("--selftest") => {
            platform::single_instance::attach_parent_console();
            std::process::exit(selftest())
        }
        Some("--version") => {
            platform::single_instance::attach_parent_console();
            if after_update {
                recover_if_alone();
            }
            println!("{} {} ({})", model::APP_NAME, env!("CARGO_PKG_VERSION"), if platform::store::STORE_BUILD { "store" } else { "portable" });
            Ok(())
        }
        #[cfg(feature = "updater")]
        Some(a @ ("--update-check" | "--update-apply")) => {
            platform::single_instance::attach_parent_console();
            if after_update {
                recover_if_alone();
            }
            std::process::exit(update_cli(a == "--update-apply"))
        }
        Some("--open") => run_window(args[2..].to_vec(), after_update),
        Some(a) if !a.starts_with("--") => run_window(args[1..].to_vec(), after_update),
        _ => run_window(Vec::new(), after_update),
    }
}

/// Finish or roll back an interrupted update. Only while holding the
/// single-instance mutex (and platform::update::recover also takes the install
/// lock, so it never touches a swap that is still running).
#[cfg(feature = "updater")]
fn recover_update(_mutex: &platform::single_instance::Guard) -> platform::update::Recovery {
    platform::update::recover(&exe_dir())
}

/// Command-line modes recover only when asked (`--after-update`, CI) and only
/// if they get the mutex at once: a normal launch is never blocked or turned
/// into a "second instance" by a CLI run.
fn recover_if_alone() {
    #[cfg(feature = "updater")]
    if let Some(g) = platform::single_instance::acquire() {
        recover_update(&g);
    }
}

fn state() -> anyhow::Result<server::AppState> {
    let paths = platform::data::Paths::resolve()?;
    platform::crash::install(&paths.crash);
    let _ = std::fs::create_dir_all(&paths.models);
    worker::set_read_dirs(vec![paths.models.clone()]);
    // In-process conversion (no sandbox) exists only in debug builds, on request.
    // Otherwise the exe must be found: never fall back to parsing in this process.
    let in_process = std::env::var_os("INSTACONVERT_IN_PROCESS").is_some() && cfg!(debug_assertions);
    let exe = if in_process {
        None
    } else {
        // The GUI-free worker next to us; a missing one fails each conversion closed (`sandbox`).
        let dir = std::env::current_exe().map_err(|e| anyhow::anyhow!("cannot locate instaconvert.exe: {e}"))?;
        Some(worker::worker_exe_in(dir.parent().unwrap_or(std::path::Path::new("."))))
    };
    Ok(server::AppState::new(paths, exe, exe_dir()))
}

fn serve_only(port: u16) -> anyhow::Result<()> {
    let st = state()?;
    let (token, key) = (st.token.clone(), st.launch_key.clone());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        if let Ok(port) = rx.recv() {
            // The token is printed so test harnesses can call the API.
            // The URL (with the launch key) and the token, for test harnesses and browsers.
            println!("{} listening on http://127.0.0.1:{port}/?k={key} token={token}", model::APP_NAME);
        }
    });
    tokio::runtime::Runtime::new()?.block_on(server::run(st, port, tx))
}

/// Paths as absolute strings (the receiver re-checks everything).
fn absolute(files: &[String]) -> Vec<String> {
    let cwd = std::env::current_dir().ok();
    files
        .iter()
        .map(|f| match (&cwd, std::path::Path::new(f).is_absolute()) {
            (Some(c), false) => c.join(f).display().to_string(),
            _ => f.clone(),
        })
        .collect()
}

fn run_window(files: Vec<String>, after_update: bool) -> anyhow::Result<()> {
    let files = absolute(&files);
    // After an update the old process may still be closing.
    let guard = if after_update { platform::single_instance::acquire_wait(Duration::from_secs(15)) } else { platform::single_instance::acquire() };
    let Some(_instance) = guard else {
        // Hand our files to the running instance, let it take the foreground.
        let msg = platform::pipe::Message { v: platform::pipe::VERSION, files, cwd: std::env::current_dir().ok().map(|d| d.display().to_string()) };
        if let Ok(r) = platform::pipe::send(&msg, Duration::from_secs(2)) {
            platform::single_instance::allow_foreground(r.pid);
        }
        platform::single_instance::focus_existing_window();
        return Ok(());
    };
    // We hold the mutex now: safe to finish/roll back an update.
    #[cfg(feature = "updater")]
    let updated = match recover_update(&_instance) {
        platform::update::Recovery::Updated(v) => Some(v),
        // The exe we run was put back to the previous version: start that one
        // (it waits for our mutex with --after-update) and leave.
        platform::update::Recovery::RolledBack { restart: true } => {
            let exe = exe_dir().join(model::ids::EXE);
            if platform::update::relaunch(&exe, &files).is_ok() {
                return Ok(());
            }
            None
        }
        _ => None,
    };
    #[cfg(not(feature = "updater"))]
    let updated: Option<String> = None;
    let st = state()?;
    if let Some(v) = updated {
        st.emit(serde_json::json!({ "type": "updated", "version": v }));
        if let Ok(mut u) = st.jobs.update.lock() {
            *u = serde_json::json!({ "phase": "updated", "version": v });
        }
    }
    if !files.is_empty() {
        st.enqueue(&files, None);
    }
    let webview_dir = st.paths.webview.clone();
    let key = st.launch_key.clone();
    let (tx, rx) = mpsc::channel();
    let server_state = st.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
        if let Err(e) = rt.block_on(server::run(server_state, 0, tx)) {
            eprintln!("server error: {e:#}");
        }
    });
    let port = rx.recv()?;
    #[cfg(windows)]
    return window::run(&format!("http://127.0.0.1:{port}/?k={key}"), &webview_dir, move |proxy| {
        let p = std::sync::Mutex::new(proxy.clone());
        server::set_exit_handler(move || {
            let _ = p.lock().map(|p| p.send_event(window::UserEvent::Exit));
        });
        let p = std::sync::Mutex::new(proxy);
        let st2 = st.clone();
        // A squatted pipe name only costs us the hand-over; the app still runs.
        if let Err(e) = platform::pipe::serve(move |m| {
            let cwd = m.cwd.as_deref().map(std::path::Path::new);
            let (accepted, rejected) = st2.enqueue(&m.files, cwd);
            st2.emit(serde_json::json!({ "type": "focus" }));
            let _ = p.lock().map(|p| p.send_event(window::UserEvent::Focus));
            platform::pipe::Reply { ok: true, accepted, rejected, pid: 0 }
        }) {
            eprintln!("instance pipe: {e}");
        }
    });
    #[cfg(not(windows))]
    {
        let _ = (webview_dir, st);
        println!("{} runs as a window on Windows only; UI at http://127.0.0.1:{port}/?k={key} (see --serve)", model::APP_NAME);
        loop {
            std::thread::park();
        }
    }
}

fn cli(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("owner-eval") => return owner_eval::cli_owner_eval(&args[1..], &exe_dir()),
        Some("verify-metrics") => return owner_eval::cli_verify_metrics(&args[1..]),
        _ => {}
    }
    let Some(input) = args.first() else {
        eprintln!("usage: instaconvert --cli <file> [--out <path>] [--format xlsx|docx|pptx|txt] [--mode fast|accurate] [--json] [--lang ar|en]");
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
    let mode = match opt("--mode").as_deref() {
        None | Some("fast") => model::Mode::Fast,
        Some("accurate") => model::Mode::Accurate,
        Some(other) => {
            eprintln!("unknown mode: {other}");
            return 2;
        }
    };
    let req = worker::Request { name, mode, password: opt("--password"), probe: None, keep_unread: false, owner_eval: false };
    // Untrusted bytes are parsed only in the sandboxed worker.
    let res = worker::convert_in_child(&worker::worker_exe_in(&exe_dir()), &bytes, &req);
    let mut out = match res {
        Ok(o) => o,
        Err((code, detail)) => {
            eprintln!("error: {code} {detail}");
            return 1;
        }
    };
    // Same rule as the app: the worker's answer is recomputed here, never trusted.
    server::distrust_worker_answer(&mut out.doc, &worker::sha256_hex(&bytes), req.name.clone(), out.pages.len());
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
        // Page images for the formats that need them (pdf, png, jpg) and review crops.
        let pages = server::state::Entry::new(out.doc.clone(), out.pages.clone());
        let mut buf = Vec::new();
        if let Err(e) = ex.export(&out.doc, &model::ExportOpts { lang, review: true, images: Some(&pages) }, &mut buf) {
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

/// `--update-check` (exit 0 up to date, 10 available) / `--update-apply`
/// (stage + swap, no restart; exit 0 updated or up to date).
#[cfg(feature = "updater")]
fn update_cli(apply: bool) -> i32 {
    let dir = exe_dir();
    let t = platform::fetch::Default;
    let a = match platform::update::check(&t, &dir) {
        Ok(Some(a)) => a,
        Ok(None) => {
            println!("up to date ({})", env!("CARGO_PKG_VERSION"));
            return 0;
        }
        Err(e) => {
            println!("error {}: {e}", e.code());
            return 1;
        }
    };
    println!("available {} ({} files, {} bytes)", a.version, a.changes.len(), a.download_bytes);
    if !apply {
        return 10;
    }
    let cancel = std::sync::atomic::AtomicBool::new(false);
    match platform::update::install(&t, &dir, &a, &cancel, &mut |_, _| {}) {
        Ok(()) => {
            println!("updated to {}", a.version);
            0
        }
        Err(e) => {
            println!("error {}: {e}", e.code());
            1
        }
    }
}

fn selftest() -> i32 {
    let dir = exe_dir();
    let mut ok = true;
    let mut say = |good: bool, what: &str| {
        println!("{} {what}", if good { "ok  " } else { "FAIL" });
        ok &= good;
    };
    let info = |what: &str| println!("info {what}");
    let pdfium = if cfg!(windows) { "pdfium.dll" } else { "libpdfium.so" };
    say(dir.join(pdfium).is_file(), pdfium);
    say(model::CHECKS.len() >= 7, &format!("{} checks registered", model::CHECKS.len()));
    say(model::exporters().len() >= 3, &format!("{} exporters registered", model::exporters().len()));

    // Build and Store mode.
    let packaged = platform::store::is_packaged();
    info(&format!("build {} {}", if platform::store::STORE_BUILD { "store" } else { "portable" }, env!("CARGO_PKG_VERSION")));
    info(&format!("packaged {}", platform::store::package_full_name().unwrap_or("no")));
    #[cfg(feature = "updater")]
    {
        say(!packaged, "updater compiled in: portable build, not packaged");
        match platform::update::enabled() {
            Ok(()) => info("updater enabled (signed manifests)"),
            Err(e) => info(&format!("updater refuses: {e}")),
        }
    }
    #[cfg(not(feature = "updater"))]
    say(true, "updater compiled out (Store build)");
    info(&format!("{} trusted release key(s)", platform::signed::trusted_keys().len()));
    match platform::data::Paths::resolve() {
        Ok(p) => {
            info(&format!("data {}", p.root.display()));
            if packaged && std::env::var_os(model::ids::DATA_ENV).is_none() {
                let s = p.root.display().to_string();
                say(s.contains("\\Packages\\") && s.contains("\\LocalCache\\"), "data in the package LocalCache");
            }
            if packaged {
                say(dir.join(model::ids::SHELL_DLL).is_file(), model::ids::SHELL_DLL);
                let st = platform::store::startup_state();
                say(
                    st.is_some_and(|s| !s.is_on()) || st.is_some_and(|s| s == platform::store::StartupState::EnabledByPolicy),
                    &format!("startup task present and off by default ({st:?})"),
                );
            }
            sandbox_test(&p.root, &mut say);
        }
        Err(e) => say(false, &format!("data folder: {e}")),
    }
    match platform::pipe::name() {
        Ok(n) => info(&format!("pipe {n}")),
        Err(e) => say(false, &format!("pipe name: {e}")),
    }
    if ok { 0 } else { 1 }
}

/// The worker must not connect a socket, read or write a user file, or start a process.
fn sandbox_test(data: &std::path::Path, say: &mut impl FnMut(bool, &str)) {
    // Known limit in a package: the worker's container is a child of the package's, and Windows
    // lets it read and write the package's own data folder, even past a deny entry (msix job).
    // So in a package the probe uses a user file, outside anything the app owns.
    let packaged = platform::store::is_packaged();
    if packaged {
        println!("info known limit: in a package the worker can reach this package's own data folder");
    }
    let home = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from);
    let data = home.as_deref().filter(|_| packaged).unwrap_or(data);
    let exe = worker::worker_exe_in(&exe_dir());
    say(exe.is_file(), &format!("{} next to the app", model::ids::WORKER_EXE));
    let listener = std::net::TcpListener::bind("127.0.0.1:0");
    let secret = data.join("selftest-secret.txt");
    let _ = std::fs::write(&secret, b"user data the worker must not read");
    let probe = worker::Probe {
        connect: listener.as_ref().ok().and_then(|l| l.local_addr().ok()).map(|a| a.to_string()),
        read_file: Some(secret.display().to_string()),
        write_file: Some(data.join("selftest-written.txt").display().to_string()),
        spawn: true,
        readers: false,
    };
    let control = worker::probe_here(&worker::Probe { write_file: None, ..probe.clone() });
    let meaningful = control.connect.as_deref() == Some("ok") && control.read_file.as_deref() == Some("ok");
    say(meaningful, &format!("sandbox probe control (unsandboxed): {control:?}"));
    match worker::probe_in_child(&exe, probe) {
        Ok((level, r)) => {
            let need = worker::required_level();
            say(level >= need, &format!("worker sandbox level {level:?} (needs {need:?})"));
            if cfg!(windows) {
                say(r.token.starts_with("appcontainer "), &format!("worker's own token: {}", r.token));
                say(r.all_denied(), &format!("worker cannot connect/read/write/spawn: {r:?}"));
            } else {
                println!("info no sandbox on this OS (development only): {r:?}");
            }
        }
        Err((code, d)) => say(false, &format!("worker probe failed: {code} {d}")),
    }
    readers_test(&exe, say);
    models_folder_test(&exe, say);
    // The readers must work from inside the sandbox, not only be registered here.
    let req =
        worker::Request { name: Some("selftest.png".into()), mode: model::Mode::Fast, password: None, probe: None, keep_unread: false, owner_eval: false };
    match worker::convert_in_child(&exe, &worker::synthetic_scan_png(), &req) {
        Ok(o) => {
            let cells = o.doc.tables.iter().flat_map(|t| &t.rows).flat_map(|r| &r.cells).filter(|c| !c.raw.trim().is_empty()).count();
            say(
                cells > 0,
                &format!("worker read a synthetic scan in the sandbox: {cells} cells, {} rows, {} open flags", o.doc.summary.rows, o.doc.summary.open),
            );
        }
        Err((code, d)) => say(false, &format!("worker could not read a synthetic scan in the sandbox: {code} {d}")),
    }
    // A file of the user's, outside anything the app owns.
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(std::path::PathBuf::from) {
        let (secret, written) = (home.join(".instaconvert-selftest-secret"), home.join(".instaconvert-selftest-written"));
        if std::fs::write(&secret, b"user data the worker must not read").is_ok() {
            let probe = worker::Probe { read_file: Some(secret.display().to_string()), write_file: Some(written.display().to_string()), ..Default::default() };
            match worker::probe_in_child(&exe, probe) {
                Ok((_, r)) if cfg!(windows) => say(r.all_denied() && !written.exists(), &format!("worker cannot read/write the user's home: {r:?}")),
                Ok(_) => {}
                Err((code, d)) => say(false, &format!("worker probe failed: {code} {d}")),
            }
            let _ = std::fs::remove_file(&secret);
            let _ = std::fs::remove_file(&written);
        }
    }
    let _ = std::fs::remove_file(&secret);
    let _ = std::fs::remove_file(data.join("selftest-written.txt"));
}

/// Every reader, asked inside the sandboxed worker: that is where they run, and this process
/// never loads ONNX Runtime or opens a model. Both builds ship the readers, the package in its
/// own `models` folder, so a missing one fails the selftest.
fn readers_test(exe: &std::path::Path, say: &mut impl FnMut(bool, &str)) {
    let r = match worker::probe_in_child(exe, worker::Probe { readers: true, ..Default::default() }) {
        Ok((_, r)) => r,
        Err((code, d)) => return say(false, &format!("the worker could not report its readers: {code} {d}")),
    };
    let runtime = r.runtime.as_deref().unwrap_or("no answer");
    say(runtime == "ok", &format!("worker loaded ONNX Runtime: {runtime}"));
    for e in model::ENGINES.iter() {
        say(r.readers.iter().any(|(id, ok)| id == e.id() && *ok), &format!("engine {}", e.id()));
    }
    vc_runtime_test(&r, say);
    // In a package the first folder searched must be the one that holds them.
    let folder = exe_dir().join("models").display().to_string().to_lowercase();
    for (name, path) in &r.models {
        let found = path.as_deref().unwrap_or("not found");
        if platform::store::is_packaged() {
            say(found.to_lowercase().starts_with(&folder), &format!("worker finds {name} in the package: {found}"));
        } else {
            println!("info worker finds {name}: {found}");
        }
    }
}

/// Where the worker's C++ runtime really came from, asked after ONNX Runtime loaded. In a package
/// this tells the truth on any PC: a framework path means a clean PC works too, and a System32
/// path means the worker found only what a clean PC does not have.
fn vc_runtime_test(r: &worker::ProbeReport, say: &mut impl FnMut(bool, &str)) {
    use worker::VcSource;
    if !cfg!(windows) {
        return;
    }
    let packaged = platform::store::is_packaged();
    println!("info worker package identity: {}", r.package.as_deref().unwrap_or("none"));
    println!("info worker VC runtime preload: {}", r.vc_preload.as_deref().unwrap_or("no answer"));
    for name in worker::VC_RUNTIME_DLLS {
        let path = r.vc_runtime.iter().find(|(n, _)| n == name).and_then(|(_, p)| p.as_deref());
        let source = VcSource::of(path);
        let line = format!("worker VC runtime {name} {}: {}", source.label(), path.unwrap_or("-"));
        if packaged {
            say(source == VcSource::Framework, &line);
        } else {
            println!("info {line}");
        }
    }
}

/// `<exe dir>\models` must be readable and not writable from the sandbox. A package always has
/// the folder; a portable install has it when it ships the readers.
fn models_folder_test(exe: &std::path::Path, say: &mut impl FnMut(bool, &str)) {
    let folder = exe_dir().join("models");
    if !folder.is_dir() {
        if platform::store::is_packaged() {
            say(false, &format!("{} is missing from the package", folder.display()));
        }
        return;
    }
    let Some(file) = models::spec("onnxruntime").map(|s| folder.join(s.file)) else { return };
    let written = folder.join("selftest-written.txt");
    let probe = worker::Probe { read_file: Some(file.display().to_string()), write_file: Some(written.display().to_string()), ..Default::default() };
    match worker::probe_in_child(exe, probe) {
        Ok((_, r)) => {
            // The read shows the path is right, so a refused write is the sandbox's doing.
            say(r.read_file.as_deref() == Some("ok"), &format!("worker can read the models folder: {:?}", r.read_file));
            let denied = r.write_file.as_deref().is_some_and(|w| w.starts_with("denied"));
            say(denied && !written.exists(), &format!("worker cannot write into the models folder: {:?}", r.write_file));
        }
        Err((code, d)) => say(false, &format!("worker probe failed: {code} {d}")),
    }
    let _ = std::fs::remove_file(&written);
}
