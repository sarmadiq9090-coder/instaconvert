//! The worker sandbox, proven on Windows CI (security MUST-CHANGE 3):
//! the real `instaconvert-worker.exe`, started exactly as conversions start
//! it, cannot connect a socket (not even to a listener on 127.0.0.1), read or
//! write the user's files, or start a process. The same probe run without the
//! sandbox succeeds, so the test is not passing by accident.

use std::path::PathBuf;

fn exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_instaconvert-worker"))
}

fn probe() -> (worker::Probe, std::net::TcpListener, PathBuf) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dir = std::env::temp_dir().join(format!("ic-sandbox-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let secret = dir.join("secret.txt");
    std::fs::write(&secret, b"synthetic user file").unwrap();
    let p = worker::Probe {
        connect: Some(listener.local_addr().unwrap().to_string()),
        read_file: Some(secret.display().to_string()),
        write_file: Some(dir.join("written.txt").display().to_string()),
        spawn: true,
        readers: false,
    };
    (p, listener, dir)
}

#[test]
fn the_probe_works_without_a_sandbox() {
    let (p, _l, _d) = probe();
    let r = worker::probe_here(&worker::Probe { write_file: None, ..p });
    assert_eq!(r.connect.as_deref(), Some("ok"), "{r:?}");
    assert_eq!(r.read_file.as_deref(), Some("ok"), "{r:?}");
    assert_eq!(r.spawn.as_deref(), Some("ok"), "{r:?}");
}

#[cfg(windows)]
#[test]
fn the_worker_cannot_open_a_socket_read_files_or_spawn() {
    let (p, _l, dir) = probe();
    let (level, r) = worker::probe_in_child(&exe(), p).expect("the sandboxed worker answers");
    assert_eq!(level, platform::sandbox::Level::AppContainer, "conversions need the AppContainer");
    assert!(r.token.starts_with("appcontainer S-1-15-2-"), "the worker's own token: {r:?}");
    let denied = |v: &Option<String>| v.as_deref().is_some_and(|s| s.starts_with("denied"));
    assert!(denied(&r.connect), "socket: {r:?}");
    assert!(denied(&r.read_file), "read: {r:?}");
    assert!(denied(&r.write_file), "write: {r:?}");
    assert!(denied(&r.spawn), "spawn: {r:?}");
    assert!(!dir.join("written.txt").exists());
    // Internet too (no internetClient capability): a public address, never actually reached.
    let (_, r) = worker::probe_in_child(&exe(), worker::Probe { connect: Some("1.1.1.1:443".into()), ..Default::default() }).unwrap();
    assert!(denied(&r.connect), "internet: {r:?}");
}

#[cfg(windows)]
#[test]
fn a_conversion_runs_in_the_sandbox_and_can_be_cancelled() {
    // Garbage bytes: the worker answers `unsupported` from inside the AppContainer.
    let req = worker::Request { name: Some("x.pdf".into()), mode: model::Mode::Fast, password: None, probe: None, keep_unread: false, owner_eval: false };
    let r = worker::convert_in_child(&exe(), b"not a document", &req);
    assert!(matches!(&r, Err((code, _)) if code == "unsupported"), "{:?}", r.err());
    let c = worker::Cancel::default();
    c.cancel();
    let r = worker::convert_in_child_with(&exe(), b"not a document", &req, &mut |_| {}, &c);
    assert!(matches!(&r, Err((code, _)) if code == "cancelled"), "{:?}", r.err());
}

/// The readers work from inside the sandbox, or the answer is a typed error: never a
/// successful document with nothing in it (rows=0 in a second, because the container could
/// not open the models folder).
#[test]
fn a_scan_is_read_in_the_sandbox_or_refused() {
    let req = worker::Request { name: Some("scan.png".into()), mode: model::Mode::Fast, password: None, probe: None, keep_unread: false, owner_eval: false };
    match worker::convert_in_child(&exe(), &worker::synthetic_scan_png(), &req) {
        Ok(o) => {
            let cells = o.doc.tables.iter().flat_map(|t| &t.rows).flat_map(|r| &r.cells).filter(|c| !c.raw.trim().is_empty()).count();
            assert!(cells > 0, "a successful document must hold what was read: {:?}", o.doc.summary);
        }
        Err((code, d)) => {
            assert!(code == "no_engine" || code == "no_text_read", "{code}: {d}");
            assert!(models::present("indic-crnn").is_none(), "models are installed but the sandbox could not use them: {code}: {d}");
        }
    }
}

/// What `--selftest` builds its reader lines on: asked inside the sandbox, not in the parent.
#[test]
fn the_worker_reports_its_readers_from_inside_the_sandbox() {
    let (_, r) = worker::probe_in_child(&exe(), worker::Probe { readers: true, ..Default::default() }).expect("the sandboxed worker answers");
    let ids: Vec<&str> = r.readers.iter().map(|(id, _)| id.as_str()).collect();
    for id in ["ppocr-v6s", "ppocr-v5ar", "ppocr-v5ar-num", "indic-crnn"] {
        assert!(ids.contains(&id), "{id} is not linked into the worker: {ids:?}");
    }
    assert_eq!(r.models.len(), models::core_names().len(), "{r:?}");
    // With the files on this PC the sandbox must be able to use them.
    if models::core_names().iter().all(|n| models::present(n).is_some()) {
        assert_eq!(r.runtime.as_deref(), Some("ok"), "{r:?}");
        assert!(r.readers.iter().filter(|(id, _)| id != "indic-knn").all(|(_, ok)| *ok), "{r:?}");
        assert!(r.models.iter().all(|(_, p)| p.is_some()), "{r:?}");
        // Not packaged: nothing was asked of the framework, and the report says where each came from.
        #[cfg(windows)]
        {
            assert_eq!(r.vc_preload.as_deref(), Some("not asked"), "{r:?}");
            assert_eq!(r.vc_runtime.len(), worker::VC_RUNTIME_DLLS.len(), "{r:?}");
            assert!(r.vc_runtime.iter().all(|(_, p)| worker::VcSource::of(p.as_deref()) != worker::VcSource::NotLoaded), "{r:?}");
        }
    }
}

/// A folder the worker may read is one it cannot write to (`--selftest` proves the same for
/// `<exe dir>\\models`, in a package too).
#[cfg(windows)]
#[test]
fn a_models_folder_can_be_read_but_not_written() {
    let Some(file) = models::present("onnxruntime") else { return };
    let dir = file.parent().unwrap();
    let written = dir.join("selftest-written.txt");
    let probe = worker::Probe { read_file: Some(file.display().to_string()), write_file: Some(written.display().to_string()), ..Default::default() };
    let (_, r) = worker::probe_in_child(&exe(), probe).expect("the sandboxed worker answers");
    assert_eq!(r.read_file.as_deref(), Some("ok"), "{r:?}");
    assert!(r.write_file.as_deref().is_some_and(|w| w.starts_with("denied")), "{r:?}");
    assert!(!written.exists());
}

#[cfg(not(windows))]
#[test]
fn elsewhere_the_worker_is_a_plain_child() {
    let (p, _l, _d) = probe();
    let (level, _) = worker::probe_in_child(&exe(), p).unwrap();
    assert_eq!(level, platform::sandbox::Level::None);
}
