//! instaconvert-worker.exe: the sandboxed conversion process.
//!
//! Started only by the app (`worker::convert_in_child_with`) inside an
//! AppContainer + Job object, by full path from the app's folder; protocol in
//! `crates/worker`. A console-subsystem exe that links no GUI library
//! (no tao/wry/WebView2; tests/imports.rs checks it imports neither USER32 nor
//! GDI32): GUI DLLs fail to initialise in the AppContainer on a non-interactive
//! window station (STATUS_DLL_INIT_FAILED, 0xC0000142).
//!
//! `instaconvert.exe --worker` stays accepted (frozen), but the app never
//! spawns it.

mod linked;

fn main() {
    let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(std::path::PathBuf::from)).unwrap_or_else(|| ".".into());
    std::process::exit(worker::serve_stdio(&dir));
}
