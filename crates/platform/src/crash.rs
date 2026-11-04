//! Crash log: a panic writes `crash\<time>.txt` (no document content, no paths
//! beyond the app's own). The UI offers "Report a problem" → fastkiwi.app/support.

use std::io::Write;
use std::path::{Path, PathBuf};

pub fn install(dir: &Path) {
    let dir = dir.to_path_buf();
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = write_report(&dir, &info.to_string());
        prev(info);
    }));
}

pub fn write_report(dir: &Path, msg: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let p = dir.join(format!("crash-{t}.txt"));
    let mut f = std::fs::File::create(&p)?;
    writeln!(f, "{} {}", model::APP_NAME, env!("CARGO_PKG_VERSION"))?;
    writeln!(f, "os: {} {}", std::env::consts::OS, std::env::consts::ARCH)?;
    writeln!(f, "{msg}")?;
    Ok(p)
}

/// Newest crash reports, newest first.
pub fn list(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> =
        std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "txt")).collect()).unwrap_or_default();
    v.sort();
    v.reverse();
    v
}
