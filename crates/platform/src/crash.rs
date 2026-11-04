//! Crash log: `crash\crash-<time>.txt` in the data folder. Written by
//!
//! - the panic hook (message + location; Rust panics),
//! - `SetUnhandledExceptionFilter` (access violations, stack overflows and
//!   other native faults, e.g. in WebView2 or a DLL: exception code, address
//!   and the module it fell in, as `module+0xoffset`),
//! - the parent when the sandboxed worker dies abnormally ([`worker_died`]).
//!
//! No document content and no user paths are written. The UI's "Report a
//! problem" opens [`report_url`] (fastkiwi.app/support, not GitHub only) and
//! shows the latest report so the user can paste it.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static DIR: OnceLock<PathBuf> = OnceLock::new();

/// Install the panic hook and the native exception filter (once).
pub fn install(dir: &Path) {
    if DIR.set(dir.to_path_buf()).is_err() {
        return;
    }
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let loc = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let msg = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
        if let Some(d) = DIR.get() {
            let _ = write_report(d, &format!("panic in thread '{thread}' at {loc}\n{msg}"));
        }
        prev(info);
    }));
    #[cfg(windows)]
    win::install_filter();
}

/// The folder given to [`install`].
pub fn dir() -> Option<&'static Path> {
    DIR.get().map(PathBuf::as_path)
}

pub fn write_report(dir: &Path, msg: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let p = dir.join(format!("crash-{t}.txt"));
    let mut f = std::fs::File::create(&p)?;
    writeln!(f, "{} {}", model::APP_NAME, env!("CARGO_PKG_VERSION"))?;
    writeln!(f, "build: {}", if crate::store::STORE_BUILD { "store" } else { "portable" })?;
    writeln!(f, "packaged: {}", crate::store::is_packaged())?;
    writeln!(f, "os: {} {}", std::env::consts::OS, std::env::consts::ARCH)?;
    writeln!(f, "time: {}", t / 1000)?;
    writeln!(f, "{msg}")?;
    prune(dir, 20);
    Ok(p)
}

/// The worker exited with `code` without answering (crash, memory cap, kill).
pub fn worker_died(code: u32) {
    if let Some(d) = DIR.get() {
        let what = match code {
            0xC000_0005 => " (access violation)",
            0xC000_00FD => " (stack overflow)",
            0xC000_0409 => " (fail fast / buffer overrun)",
            0xC000_0017 | 0xC000_012D => " (out of memory: job memory cap)",
            _ => "",
        };
        let _ = write_report(d, &format!("worker exited with 0x{code:08x}{what}"));
    }
}

/// Keep the newest `keep` reports.
fn prune(dir: &Path, keep: usize) {
    for old in list(dir).into_iter().skip(keep) {
        let _ = std::fs::remove_file(old);
    }
}

/// Crash reports, newest first.
pub fn list(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|r| {
            r.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "txt") && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("crash-")))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|p| {
        std::cmp::Reverse(p.file_name().map(|n| n.to_string_lossy().trim_start_matches("crash-").trim_end_matches(".txt").parse::<u128>().unwrap_or(0)))
    });
    v
}

pub fn clear(dir: &Path) -> usize {
    let l = list(dir);
    l.iter().filter(|p| std::fs::remove_file(p).is_ok()).count()
}

/// "Report a problem": the FastKiwi support page, with the app and version
/// (no report content travels in the URL).
pub fn report_url() -> String {
    format!(
        "{}?app={}&v={}&build={}",
        model::ids::SUPPORT_URL,
        crate::signed::APP,
        env!("CARGO_PKG_VERSION"),
        if crate::store::STORE_BUILD { "store" } else { "portable" }
    )
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, EXCEPTION_STACK_OVERFLOW, HMODULE};
    use windows_sys::Win32::System::Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter};
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
    };

    const EXCEPTION_CONTINUE_SEARCH: i32 = 0;

    pub fn install_filter() {
        unsafe { SetUnhandledExceptionFilter(Some(filter)) };
    }

    unsafe extern "system" fn filter(info: *const EXCEPTION_POINTERS) -> i32 {
        // Best effort: we are crashing. Keep it short; let Windows Error Reporting continue.
        let (code, addr) = unsafe {
            match info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) {
                Some(r) => (r.ExceptionCode as u32, r.ExceptionAddress as usize),
                None => (0, 0),
            }
        };
        let mut module: HMODULE = std::ptr::null_mut();
        let mut name = String::from("?");
        let mut offset = addr;
        unsafe {
            if GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, addr as *const u16, &mut module) != 0 {
                let mut buf = [0u16; 260];
                let n = GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) as usize;
                let full = String::from_utf16_lossy(&buf[..n]);
                name = full.rsplit(['\\', '/']).next().unwrap_or("?").to_string();
                offset = addr.wrapping_sub(module as usize);
            }
        }
        let kind = match code as i32 {
            EXCEPTION_ACCESS_VIOLATION => " (access violation)",
            EXCEPTION_STACK_OVERFLOW => " (stack overflow)",
            _ => "",
        };
        if let Some(d) = super::DIR.get() {
            let _ = super::write_report(d, &format!("native exception 0x{code:08x}{kind} at {name}+0x{offset:x}"));
        }
        EXCEPTION_CONTINUE_SEARCH
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_are_listed_newest_first_and_pruned() {
        let d = std::env::temp_dir().join(format!("ic-crash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for i in 0..25 {
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(format!("crash-{}.txt", 1000 + i)), "x").unwrap();
        }
        let p = write_report(&d, "boom").unwrap();
        let l = list(&d);
        assert_eq!(l.len(), 20);
        assert_eq!(l[0], p);
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("boom") && text.contains(env!("CARGO_PKG_VERSION")));
        assert!(report_url().starts_with(model::ids::SUPPORT_URL) && report_url().contains("v="));
        assert_eq!(clear(&d), 20);
    }
}
