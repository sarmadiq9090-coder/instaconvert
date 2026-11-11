//! One app per user session (`Local\FastKiwi.InstaConvert.SingleInstance`).
//! A later launch hands its files to the first one ([`crate::pipe`]), lets
//! it take the foreground and exits. From Lemon.

pub struct Guard {
    #[cfg(windows)]
    _handle: windows_sys::Win32::Foundation::HANDLE,
}

impl Guard {
    /// A stand-in for unit tests, which run many at once in one process.
    #[cfg(test)]
    pub(crate) fn for_tests() -> Self {
        Guard {
            #[cfg(windows)]
            _handle: std::ptr::null_mut(),
        }
    }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `Some` if this is the first instance.
#[cfg(windows)]
pub fn acquire() -> Option<Guard> {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let name = wide(model::ids::MUTEX);
    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if !handle.is_null() && GetLastError() != ERROR_ALREADY_EXISTS {
            return Some(Guard { _handle: handle });
        }
        if !handle.is_null() {
            windows_sys::Win32::Foundation::CloseHandle(handle);
        }
    }
    None
}

#[cfg(not(windows))]
pub fn acquire() -> Option<Guard> {
    Some(Guard {})
}

/// Like [`acquire`], waiting up to `timeout` for a running instance to exit
/// (after an update, while the old process shuts down).
pub fn acquire_wait(timeout: std::time::Duration) -> Option<Guard> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if let Some(g) = acquire() {
            return Some(g);
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// Let process `pid` (the first instance) bring its window to the front.
pub fn allow_foreground(pid: u32) {
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid);
    }
    #[cfg(not(windows))]
    let _ = pid;
}

/// Bring the running instance's window to the front: a top-level window
/// titled [`model::APP_NAME`], owned by another process running an exe with
/// our file name (Explorer's tab proxies can share a title).
#[cfg(windows)]
pub fn focus_existing_window() {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    struct Search {
        title: Vec<u16>,
        exe_name: String,
        own_pid: u32,
        found: HWND,
    }

    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: `lparam` is the `&mut Search` passed to EnumWindows below.
        let s = unsafe { &mut *(lparam as *mut Search) };
        unsafe {
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 || len as usize != s.title.len() {
                return 1;
            }
            let mut buf = vec![0u16; len as usize + 1];
            let got = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if got <= 0 || buf[..got as usize] != s.title[..] {
                return 1;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == 0 || pid == s.own_pid {
                return 1;
            }
            if process_exe_name(pid).is_some_and(|n| n.eq_ignore_ascii_case(&s.exe_name)) {
                s.found = hwnd;
                return 0;
            }
        }
        1
    }

    let Some(exe_name) = std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())) else { return };
    let mut s = Search { title: model::APP_NAME.encode_utf16().collect(), exe_name, own_pid: std::process::id(), found: std::ptr::null_mut() };
    unsafe {
        EnumWindows(Some(visit), &mut s as *mut Search as LPARAM);
        if s.found.is_null() {
            return;
        }
        ShowWindow(s.found, if IsIconic(s.found) != 0 { SW_RESTORE } else { SW_SHOW });
        SetForegroundWindow(s.found);
    }
}

#[cfg(not(windows))]
pub fn focus_existing_window() {}

#[cfg(windows)]
fn process_exe_name(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 32_768];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned())
    }
}

/// A message box for fatal start-up errors (stderr elsewhere).
pub fn show_error(msg: &str) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW};
        let t = wide(model::APP_NAME);
        let m = wide(msg);
        MessageBoxW(std::ptr::null_mut(), m.as_ptr(), t.as_ptr(), MB_OK | MB_ICONERROR | MB_SETFOREGROUND);
    }
    #[cfg(not(windows))]
    eprintln!("{msg}");
}

/// For the command-line modes of the GUI-subsystem exe (`--cli`, `--selftest`,
/// `--version`): print to the console that started us, if any.
pub fn attach_parent_console() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE};
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        // Redirected (a pipe or a file): keep it.
        if h.is_null() || h == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}
