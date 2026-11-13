//! The real worker in its real AppContainer loads Microsoft's C++ runtime from the framework
//! package's folder by full path, as it does in a package, and reads with it. Runs where the
//! framework and the models are on the PC. Its own test binary: the folder is set once per process.
#![cfg(windows)]

use std::path::PathBuf;

fn exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_instaconvert-worker"))
}

#[test]
fn the_worker_reads_with_the_runtime_from_the_framework_folder() {
    let Some(dir) = platform::store::vc_framework_dir() else {
        eprintln!("skipped: the VCLibs framework is not installed for this user");
        return;
    };
    if !models::core_names().iter().all(|n| models::present(n).is_some()) {
        eprintln!("skipped: no models on this PC");
        return;
    }
    worker::set_vc_runtime_dir(Some(dir));
    let (level, r) = worker::probe_in_child(&exe(), worker::Probe { readers: true, ..Default::default() }).expect("the sandboxed worker answers");
    assert_eq!(level, platform::sandbox::Level::AppContainer);
    assert_eq!(r.vc_preload.as_deref(), Some("ok"), "no capability or grant should be needed to read the framework: {r:?}");
    assert_eq!(r.runtime.as_deref(), Some("ok"), "{r:?}");
    assert_eq!(r.vc_runtime.len(), worker::VC_RUNTIME_DLLS.len(), "{r:?}");
    for (name, path) in &r.vc_runtime {
        assert_eq!(worker::VcSource::of(path.as_deref()), worker::VcSource::Framework, "{name}: {path:?}");
    }
    // The framework's runtime is older than this PC's System32: it must really work, not only load.
    let req = worker::Request { name: Some("scan.png".into()), mode: model::Mode::Fast, password: None, probe: None, keep_unread: false, owner_eval: false };
    let o = worker::convert_in_child(&exe(), &worker::synthetic_scan_png(), &req).expect("the scan is read");
    assert!(o.doc.tables.iter().flat_map(|t| &t.rows).flat_map(|r| &r.cells).any(|c| !c.raw.trim().is_empty()), "{:?}", o.doc.summary);
}
