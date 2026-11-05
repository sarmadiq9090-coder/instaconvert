//! The worker sandbox (ENGINEERING §6, security MUST-CHANGE 3).
//!
//! `instaconvert.exe --worker` parses untrusted bytes (pdfium, image decoders,
//! models). It is started by [`spawn`]:
//!
//! 1. **AppContainer, no capabilities** (profile [`PROFILE`]). No network at
//!    all (no `internetClient`, and AppContainers never reach loopback), no
//!    access to the user's files, registry or other processes. It can read
//!    only what grants it access: Windows' own files, the package folder
//!    (MSIX: `ALL APPLICATION PACKAGES` may read `WindowsApps`), and the files
//!    [`spawn`] grants to the profile's SID (read + execute on the exe and the
//!    DLLs next to it, read on the folders in [`Spec::read_dirs`], e.g. models).
//! 2. **Job object** ([`crate::job`]): kill-on-close, memory cap, one active
//!    process, no clipboard/desktop. The process is created inside the job
//!    (`PROC_THREAD_ATTRIBUTE_JOB_LIST`), with
//!    `PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY` = no child processes, and
//!    inherits ONLY its two pipe ends (`PROC_THREAD_ATTRIBUTE_HANDLE_LIST`).
//! 3. **stdio only**: stdin carries the request and the file bytes, stdout the
//!    framed answer, stderr is closed. The working folder is `%SystemRoot%`.
//! 4. **Its own window station and desktop** (`FastKiwi.InstaConvert.Worker.<pid>\Default`),
//!    created once with a DACL for the user and the profile SID and a low
//!    integrity label (as Chromium does for its sandboxed targets): the worker
//!    sees none of the user's windows, clipboard or atoms, and USER32/GDI32 —
//!    which `pdfium.dll` imports — can initialise even when the app runs on a
//!    non-interactive window station (CI, services), where they otherwise fail
//!    with STATUS_DLL_INIT_FAILED (0xC0000142). If it cannot be created, the
//!    worker inherits the app's desktop. (Win32k lockdown is not possible while
//!    pdfium imports USER32/GDI32.)
//!
//! **Fallback** (documented decision): if Windows refuses the AppContainer
//! (profile creation or process creation fails), the next level is a
//! **low-integrity, restricted token** (`DISABLE_MAX_PRIVILEGE`) inside the
//! same Job. A low-integrity process can still open sockets and read the
//! user's files, so it is only allowed for work on pixels that are already
//! decoded (`Spec::min_level = LowIntegrity`, e.g. GPU inference when the GPU
//! is unreachable from an AppContainer). Parsing PDFs/images/models requires
//! `Level::AppContainer`: if it is unavailable, [`spawn`] fails and the
//! conversion reports `sandbox` (fails closed). `--selftest` and CI
//! (`crates/app/tests/sandbox.rs`) prove the level and that the worker
//! cannot connect a socket, read a user file or start a process.
//!
//! On Linux/macOS (development and CI of the pure crates only) there is no
//! sandbox: [`Level::None`], a plain child process.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// AppContainer profile name of the worker (≤ 64 chars). Changing it creates a new profile.
pub const PROFILE: &str = model::ids::APPCONTAINER;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Not sandboxed (non-Windows development only).
    None,
    /// Job object only.
    Job,
    /// Low-integrity restricted token + Job: pixels only.
    LowIntegrity,
    /// AppContainer without capabilities + Job.
    AppContainer,
}

pub struct Spec<'a> {
    pub exe: &'a Path,
    pub args: &'a [&'a str],
    /// The whole environment of the child (it starts from empty; `SystemRoot` is always added on Windows).
    pub env: &'a [(&'a str, OsString)],
    pub memory: usize,
    /// The weakest isolation this work may run with.
    pub min_level: Level,
    /// Folders the worker may read (granted to the AppContainer SID, inherited).
    pub read_dirs: &'a [PathBuf],
}

/// A sandboxed child with its pipe ends.
pub struct Child {
    pub stdin: Option<std::fs::File>,
    pub stdout: Option<std::fs::File>,
    pub level: Level,
    #[cfg(windows)]
    process: win::Owned,
    #[cfg(windows)]
    job: crate::job::Job,
    #[cfg(not(windows))]
    inner: std::process::Child,
}

impl Child {
    /// Wait for the exit code.
    pub fn wait(&mut self) -> std::io::Result<u32> {
        self.stdin.take();
        #[cfg(windows)]
        {
            win::wait(&self.process)
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::process::ExitStatusExt;
            let s = self.inner.wait()?;
            Ok(s.code().map(|c| c as u32).or(s.signal().map(|s| 0x8000_0000 | s as u32)).unwrap_or(1))
        }
    }

    /// The exit code if the child has exited, without blocking.
    pub fn try_wait(&mut self) -> std::io::Result<Option<u32>> {
        #[cfg(windows)]
        {
            win::try_wait(&self.process)
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::process::ExitStatusExt;
            Ok(self.inner.try_wait()?.map(|s| s.code().map(|c| c as u32).or(s.signal().map(|s| 0x8000_0000 | s as u32)).unwrap_or(1)))
        }
    }

    /// End the worker and everything in its job (it may not start children, but
    /// the job is the boundary).
    pub fn kill(&mut self) {
        #[cfg(windows)]
        unsafe {
            self.job.terminate();
            windows_sys::Win32::System::Threading::TerminateProcess(self.process.0, 1);
        }
        #[cfg(not(windows))]
        let _ = self.inner.kill();
    }
}

#[derive(Debug)]
pub struct Refused {
    pub wanted: Level,
    pub detail: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the worker sandbox ({:?}) is not available: {}", self.wanted, self.detail)
    }
}

impl std::error::Error for Refused {}

/// Start `spec.exe` sandboxed, as strongly as Windows allows, never weaker than `min_level`.
pub fn spawn(spec: &Spec) -> Result<Child, Refused> {
    #[cfg(windows)]
    {
        win::spawn(spec)
    }
    #[cfg(not(windows))]
    {
        use std::process::{Command, Stdio};
        let mut cmd = Command::new(spec.exe);
        cmd.args(spec.args).env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        for (k, v) in spec.env {
            cmd.env(k, v);
        }
        let mut inner = spawn_plain(&mut cmd).map_err(|e| Refused { wanted: spec.min_level, detail: e.to_string() })?;
        let stdin = inner.stdin.take().map(|s| std::fs::File::from(std::os::fd::OwnedFd::from(s)));
        let stdout = inner.stdout.take().map(|s| std::fs::File::from(std::os::fd::OwnedFd::from(s)));
        Ok(Child { stdin, stdout, level: Level::None, inner })
    }
}

/// Serialises every child-process creation of this process: our sandboxed
/// spawns make their two pipe ends inheritable only while holding it, so an
/// ordinary spawn that holds it too can never inherit them.
static SPAWN_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Start an ordinary (unsandboxed) child: Explorer for a link or a folder, the
/// updated exe. Every `std::process::Command` spawn of the app goes through here.
pub fn spawn_plain(cmd: &mut std::process::Command) -> std::io::Result<std::process::Child> {
    let _g = SPAWN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cmd.spawn()
}

/// The strongest level this machine can give (cached), for `--selftest` and the UI.
pub fn available() -> Level {
    #[cfg(windows)]
    {
        if win::appcontainer_sid().is_ok() { Level::AppContainer } else { Level::LowIntegrity }
    }
    #[cfg(not(windows))]
    Level::None
}

/// What this process's own token says: the worker reports it, so the proof of isolation
/// does not rest on what the parent asked for. `appcontainer <SID>`, or `not an appcontainer`.
pub fn own_token() -> String {
    #[cfg(windows)]
    return win::own_token();
    #[cfg(not(windows))]
    "not an appcontainer".into()
}

/// Refuse the worker `dir` and everything below it. Inside an MSIX package the worker's container
/// is a child of the package's, and so inherits the package's access to its own data folder. A
/// later [`grant_read_dir`] on a folder below still applies: explicit entries come first.
pub fn deny_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let sid = win::appcontainer_sid().map_err(std::io::Error::other)?;
        win::deny(dir, sid.as_ptr() as _)
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        Ok(())
    }
}

/// The folder's access list in SDDL form and the worker profile's SID, for `--selftest`.
pub fn access_list(dir: &Path) -> String {
    #[cfg(windows)]
    return win::access_list(dir);
    #[cfg(not(windows))]
    {
        let _ = dir;
        String::new()
    }
}

/// Let the worker read `dir` (and everything below it), e.g. the models folder.
pub fn grant_read_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let sid = win::appcontainer_sid().map_err(std::io::Error::other)?;
        win::grant(dir, sid.as_ptr() as _, win::READ, true)
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        Ok(())
    }
}

/// Command line per the MSVC rules (CommandLineToArgvW).
pub fn quote_arg(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '\n', '\u{b}', '"']) {
        return a.to_string();
    }
    let mut s = String::from('"');
    let mut backslashes = 0;
    for c in a.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                s.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                s.push('"');
                backslashes = 0;
            }
            c => {
                s.extend(std::iter::repeat_n('\\', backslashes));
                s.push(c);
                backslashes = 0;
            }
        }
    }
    s.extend(std::iter::repeat_n('\\', backslashes * 2));
    s.push('"');
    s
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Security::Authorization::*;
    use windows_sys::Win32::Security::Isolation::*;
    use windows_sys::Win32::Security::*;
    use windows_sys::Win32::Storage::FileSystem::{FILE_GENERIC_EXECUTE, FILE_GENERIC_READ};
    use windows_sys::Win32::System::Pipes::CreatePipe;
    use windows_sys::Win32::System::SystemServices::SE_GROUP_INTEGRITY;
    use windows_sys::Win32::System::Threading::*;
    use windows_sys::Win32::System::WindowsProgramming::PROCESS_CREATION_CHILD_PROCESS_RESTRICTED;

    pub const READ: u32 = FILE_GENERIC_READ;
    pub const READ_EXEC: u32 = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;

    pub struct Owned(pub HANDLE);
    impl Drop for Owned {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe { CloseHandle(self.0) };
            }
        }
    }
    // SAFETY: kernel handles may be used from any thread.
    unsafe impl Send for Owned {}
    unsafe impl Sync for Owned {}

    pub fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn err(what: &str) -> String {
        format!("{what}: {}", std::io::Error::last_os_error())
    }

    /// The profile's SID (copied bytes), created once per user.
    pub fn appcontainer_sid() -> Result<&'static [u8], String> {
        static SID: OnceLock<Result<Vec<u8>, String>> = OnceLock::new();
        SID.get_or_init(|| unsafe {
            let name = wide(PROFILE.as_ref());
            let display = wide(format!("{} worker", model::APP_NAME).as_ref());
            let desc = wide(format!("{} conversion worker (no capabilities)", model::APP_NAME).as_ref());
            let mut sid: PSID = std::ptr::null_mut();
            let hr = CreateAppContainerProfile(name.as_ptr(), display.as_ptr(), desc.as_ptr(), std::ptr::null(), 0, &mut sid);
            // HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS)
            if hr == 0x8007_00B7_u32 as i32 {
                let hr = DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid);
                if hr < 0 {
                    return Err(format!("DeriveAppContainerSidFromAppContainerName: 0x{hr:08x}"));
                }
            } else if hr < 0 {
                return Err(format!("CreateAppContainerProfile: 0x{hr:08x}"));
            }
            let n = GetLengthSid(sid) as usize;
            let mut v = vec![0u8; n];
            CopySid(n as u32, v.as_mut_ptr() as PSID, sid);
            FreeSid(sid);
            Ok(v)
        })
        .as_ref()
        .map(|v| v.as_slice())
        .map_err(|e| e.clone())
    }

    /// Add an allow ACE for `sid` to `path`'s DACL unless one already grants `access`.
    pub fn grant(path: &Path, sid: PSID, access: u32, inherit: bool) -> std::io::Result<()> {
        let wpath = wide(path.as_os_str());
        unsafe {
            let mut dacl: *mut ACL = std::ptr::null_mut();
            let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            let r = GetNamedSecurityInfoW(
                wpath.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut dacl,
                std::ptr::null_mut(),
                &mut sd,
            );
            if r != ERROR_SUCCESS {
                return Err(std::io::Error::from_raw_os_error(r as i32));
            }
            let present = has_ace(dacl, sid, access);
            let mut res = Ok(());
            if !present {
                let ea = EXPLICIT_ACCESS_W {
                    grfAccessPermissions: access,
                    grfAccessMode: GRANT_ACCESS,
                    grfInheritance: if inherit { SUB_CONTAINERS_AND_OBJECTS_INHERIT } else { NO_INHERITANCE },
                    Trustee: TRUSTEE_W {
                        pMultipleTrustee: std::ptr::null_mut(),
                        MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                        TrusteeForm: TRUSTEE_IS_SID,
                        TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
                        ptstrName: sid as *mut u16,
                    },
                };
                let mut new: *mut ACL = std::ptr::null_mut();
                let r = SetEntriesInAclW(1, &ea, dacl, &mut new);
                if r != ERROR_SUCCESS {
                    res = Err(std::io::Error::from_raw_os_error(r as i32));
                } else {
                    let r = SetNamedSecurityInfoW(
                        wpath.as_ptr(),
                        SE_FILE_OBJECT,
                        DACL_SECURITY_INFORMATION,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        new,
                        std::ptr::null(),
                    );
                    if r != ERROR_SUCCESS {
                        res = Err(std::io::Error::from_raw_os_error(r as i32));
                    }
                    LocalFree(new as HLOCAL);
                }
            }
            LocalFree(sd as HLOCAL);
            res
        }
    }

    pub fn access_list(path: &Path) -> String {
        let wpath = wide(path.as_os_str());
        let sid = appcontainer_sid().ok().and_then(|s| sid_string(s.as_ptr() as PSID)).unwrap_or_default();
        unsafe {
            let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            let r = GetNamedSecurityInfoW(
                wpath.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut sd,
            );
            if r != ERROR_SUCCESS {
                return format!("GetNamedSecurityInfo error {r}");
            }
            let mut s: windows_sys::core::PWSTR = std::ptr::null_mut();
            let ok = ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, SDDL_REVISION_1, DACL_SECURITY_INFORMATION, &mut s, std::ptr::null_mut()) != 0;
            let text = if ok {
                let mut n = 0;
                while *s.add(n) != 0 {
                    n += 1;
                }
                let t = String::from_utf16_lossy(std::slice::from_raw_parts(s, n));
                LocalFree(s as HLOCAL);
                t
            } else {
                err("ConvertSecurityDescriptorToStringSecurityDescriptor")
            };
            LocalFree(sd as HLOCAL);
            format!("profile {sid} acl {text}")
        }
    }

    /// Add an inherited deny-everything ACE for `sid` to `path`'s DACL, unless it is there already.
    pub fn deny(path: &Path, sid: PSID) -> std::io::Result<()> {
        use windows_sys::Win32::System::SystemServices::ACCESS_DENIED_ACE_TYPE;
        const ALL: u32 = 0x001F_01FF; // FILE_ALL_ACCESS
        let wpath = wide(path.as_os_str());
        unsafe {
            let mut dacl: *mut ACL = std::ptr::null_mut();
            let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            let r = GetNamedSecurityInfoW(
                wpath.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut dacl,
                std::ptr::null_mut(),
                &mut sd,
            );
            if r != ERROR_SUCCESS {
                return Err(std::io::Error::from_raw_os_error(r as i32));
            }
            let mut present = false;
            let mut info: ACL_SIZE_INFORMATION = std::mem::zeroed();
            if !dacl.is_null()
                && GetAclInformation(dacl, &mut info as *mut _ as *mut _, std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32, AclSizeInformation) != 0
            {
                for i in 0..info.AceCount {
                    let mut ace: *mut core::ffi::c_void = std::ptr::null_mut();
                    if GetAce(dacl, i, &mut ace) != 0 {
                        let a = &*(ace as *const ACCESS_DENIED_ACE);
                        present |= a.Header.AceType as u32 == ACCESS_DENIED_ACE_TYPE && EqualSid(&a.SidStart as *const u32 as PSID, sid) != 0;
                    }
                }
            }
            let mut res = Ok(());
            if !present {
                let ea = EXPLICIT_ACCESS_W {
                    grfAccessPermissions: ALL,
                    grfAccessMode: DENY_ACCESS,
                    grfInheritance: SUB_CONTAINERS_AND_OBJECTS_INHERIT,
                    Trustee: TRUSTEE_W {
                        pMultipleTrustee: std::ptr::null_mut(),
                        MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                        TrusteeForm: TRUSTEE_IS_SID,
                        TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
                        ptstrName: sid as *mut u16,
                    },
                };
                let mut new: *mut ACL = std::ptr::null_mut();
                let r = SetEntriesInAclW(1, &ea, dacl, &mut new);
                if r != ERROR_SUCCESS {
                    res = Err(std::io::Error::from_raw_os_error(r as i32));
                } else {
                    let r = SetNamedSecurityInfoW(
                        wpath.as_ptr(),
                        SE_FILE_OBJECT,
                        DACL_SECURITY_INFORMATION,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        new,
                        std::ptr::null(),
                    );
                    if r != ERROR_SUCCESS {
                        res = Err(std::io::Error::from_raw_os_error(r as i32));
                    }
                    LocalFree(new as HLOCAL);
                }
            }
            LocalFree(sd as HLOCAL);
            res
        }
    }

    unsafe fn has_ace(dacl: *const ACL, sid: PSID, access: u32) -> bool {
        use windows_sys::Win32::System::SystemServices::ACCESS_ALLOWED_ACE_TYPE;
        if dacl.is_null() {
            return true; // a NULL DACL allows everyone
        }
        unsafe {
            let mut info: ACL_SIZE_INFORMATION = std::mem::zeroed();
            if GetAclInformation(dacl, &mut info as *mut _ as *mut _, std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32, AclSizeInformation) == 0 {
                return false;
            }
            for i in 0..info.AceCount {
                let mut ace: *mut core::ffi::c_void = std::ptr::null_mut();
                if GetAce(dacl, i, &mut ace) == 0 {
                    continue;
                }
                let a = &*(ace as *const ACCESS_ALLOWED_ACE);
                if a.Header.AceType as u32 == ACCESS_ALLOWED_ACE_TYPE && a.Mask & access == access && EqualSid(&a.SidStart as *const u32 as PSID, sid) != 0 {
                    return true;
                }
            }
            false
        }
    }

    /// A restricted (no privileges), low-integrity copy of our own token.
    fn low_integrity_token() -> Result<Owned, String> {
        unsafe {
            let mut tok: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_ASSIGN_PRIMARY, &mut tok) == 0 {
                return Err(err("OpenProcessToken"));
            }
            let tok = Owned(tok);
            let mut restricted: HANDLE = std::ptr::null_mut();
            if CreateRestrictedToken(tok.0, DISABLE_MAX_PRIVILEGE, 0, std::ptr::null(), 0, std::ptr::null(), 0, std::ptr::null(), &mut restricted) == 0 {
                return Err(err("CreateRestrictedToken"));
            }
            let restricted = Owned(restricted);
            let low = wide("S-1-16-4096".as_ref());
            let mut sid: PSID = std::ptr::null_mut();
            if ConvertStringSidToSidW(low.as_ptr(), &mut sid) == 0 {
                return Err(err("ConvertStringSidToSidW"));
            }
            let tml = TOKEN_MANDATORY_LABEL { Label: SID_AND_ATTRIBUTES { Sid: sid, Attributes: SE_GROUP_INTEGRITY as u32 } };
            let ok = SetTokenInformation(
                restricted.0,
                TokenIntegrityLevel,
                &tml as *const _ as *const _,
                (std::mem::size_of::<TOKEN_MANDATORY_LABEL>() as u32) + GetLengthSid(sid),
            );
            LocalFree(sid as HLOCAL);
            if ok == 0 {
                return Err(err("SetTokenInformation(integrity)"));
            }
            Ok(restricted)
        }
    }

    pub fn try_wait(p: &Owned) -> std::io::Result<Option<u32>> {
        unsafe {
            match WaitForSingleObject(p.0, 0) {
                WAIT_OBJECT_0 => {
                    let mut code = 0u32;
                    if GetExitCodeProcess(p.0, &mut code) == 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(Some(code))
                }
                WAIT_TIMEOUT => Ok(None),
                _ => Err(std::io::Error::last_os_error()),
            }
        }
    }

    pub fn wait(p: &Owned) -> std::io::Result<u32> {
        unsafe {
            if WaitForSingleObject(p.0, INFINITE) != WAIT_OBJECT_0 {
                return Err(std::io::Error::last_os_error());
            }
            let mut code = 0u32;
            if GetExitCodeProcess(p.0, &mut code) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(code)
        }
    }

    /// Grant the AppContainer read + execute on the exe and on each DLL next to it
    /// (files only: granting the folder would propagate through e.g. target\debug).
    fn grant_program(sid: &[u8], exe: &Path, dirs: &[PathBuf]) {
        let psid = sid.as_ptr() as PSID;
        let _ = grant(exe, psid, READ_EXEC, false);
        if let Some(dir) = exe.parent()
            && let Ok(rd) = std::fs::read_dir(dir)
        {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dll")) {
                    let _ = grant(&p, psid, READ_EXEC, false);
                }
            }
        }
        for d in dirs {
            if d.is_dir() {
                let _ = grant(d, psid, READ, true);
                // A library in there (onnxruntime.dll) must be mapped as code, not only read.
                if let Ok(rd) = std::fs::read_dir(d) {
                    for p in rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dll"))) {
                        let _ = grant(&p, psid, READ_EXEC, false);
                    }
                }
            }
        }
    }

    pub fn spawn(spec: &Spec) -> Result<Child, Refused> {
        let refuse = |wanted: Level, detail: String| Refused { wanted, detail };
        let job = crate::job::Job::new(spec.memory).map_err(|e| refuse(Level::Job, format!("job: {e}")))?;
        let mut why = Vec::new();
        match appcontainer_sid() {
            Ok(sid) => {
                grant_program(sid, spec.exe, spec.read_dirs);
                // No private desktop: no AppContainer worker, never one on the user's desktop.
                match worker_desktop(sid).map_err(|e| format!("no private desktop: {e}")).and_then(|d| create(spec, &job, Some(sid), None, Some(d))) {
                    Ok((p, i, o)) => return Ok(Child { stdin: Some(i), stdout: Some(o), level: Level::AppContainer, process: p, job }),
                    Err(e) => why.push(format!("AppContainer: {e}")),
                }
            }
            Err(e) => why.push(e),
        }
        if spec.min_level > Level::LowIntegrity {
            return Err(refuse(spec.min_level, why.join("; ")));
        }
        match low_integrity_token().and_then(|t| create(spec, &job, None, Some(&t), None)) {
            Ok((p, i, o)) => return Ok(Child { stdin: Some(i), stdout: Some(o), level: Level::LowIntegrity, process: p, job }),
            Err(e) => why.push(format!("low integrity: {e}")),
        }
        if spec.min_level > Level::Job {
            return Err(refuse(spec.min_level, why.join("; ")));
        }
        let (p, i, o) = create(spec, &job, None, None, None).map_err(|e| refuse(Level::Job, e))?;
        Ok(Child { stdin: Some(i), stdout: Some(o), level: Level::Job, process: p, job })
    }

    /// `station\\desktop` (NUL-terminated): a private desktop for the worker, with a random name
    /// and a DACL for the user, the profile and SYSTEM, on the window station we already run on.
    /// Created once; on failure the caller refuses to start the worker, never on our desktop.
    ///
    /// Why not a private window station: Windows lets only administrators name one (access
    /// denied otherwise), and the unnamed one is shared by the whole logon session, so it can be
    /// neither random nor create-only. And a desktop on another station would need
    /// `SetProcessWindowStation`, which is process-wide. A desktop keeps the worker away from the
    /// user's windows and hooks without touching this process; what a station also shares
    /// (clipboard, global atoms) the worker's job refuses (`JOB_OBJECT_UILIMIT_*`).
    fn worker_desktop(sid: &[u8]) -> Result<&'static [u16], String> {
        use std::hash::{BuildHasher, Hasher};
        use windows_sys::Win32::System::StationsAndDesktops::*;
        static DESK: OnceLock<Result<Vec<u16>, String>> = OnceLock::new();
        DESK.get_or_init(|| unsafe {
            let ac = sid_string(sid.as_ptr() as PSID).ok_or("the profile's SID")?;
            let me = crate::pipe::user_sid_string().map_err(|e| format!("the user's SID: {e}"))?;
            // The window station's name, for the child's lpDesktop.
            let mut station = [0u16; 256];
            let mut used = 0u32;
            let ws = GetProcessWindowStation();
            if ws.is_null() || GetUserObjectInformationW(ws as _, UOI_NAME, station.as_mut_ptr() as _, std::mem::size_of_val(&station) as u32, &mut used) == 0 {
                return Err(err("the window station's name"));
            }
            let len = station.iter().position(|c| *c == 0).unwrap_or(station.len());
            let station = String::from_utf16_lossy(&station[..len]);
            // User and profile: full access; low integrity label so the AppContainer may use it.
            let sddl = wide(format!("D:P(A;;GA;;;{me})(A;;GA;;;{ac})(A;;GA;;;SY)S:(ML;;NW;;;LW)").as_ref());
            let mut psd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut psd, std::ptr::null_mut()) == 0 {
                return Err(err("security descriptor"));
            }
            let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: psd, bInheritHandle: 0 };
            // RandomState's keys come from the OS generator.
            let random = || std::collections::hash_map::RandomState::new().build_hasher().finish();
            let name = format!("FastKiwi.InstaConvert.Worker.{:016x}{:016x}", random(), random());
            let desk = CreateDesktopW(wide(name.as_ref()).as_ptr(), std::ptr::null(), std::ptr::null(), 0, 0x10000000 /* GENERIC_ALL */, &sa);
            let out = if desk.is_null() {
                Err(err("CreateDesktop"))
            } else {
                // The handle stays open for the life of the app (the desktop must exist).
                Ok(wide(format!("{station}\\{name}").as_ref()))
            };
            LocalFree(psd as HLOCAL);
            out
        })
        .as_ref()
        .map(|d| d.as_slice())
        .map_err(|e| e.clone())
    }

    pub fn own_token() -> String {
        unsafe {
            let mut tok: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
                return err("OpenProcessToken");
            }
            let tok = Owned(tok);
            let mut is_ac = 0u32;
            let mut n = 0u32;
            if GetTokenInformation(tok.0, TokenIsAppContainer, &mut is_ac as *mut u32 as *mut _, 4, &mut n) == 0 {
                return err("TokenIsAppContainer");
            }
            if is_ac == 0 {
                return "not an appcontainer".into();
            }
            let mut buf = [0u8; 128];
            if GetTokenInformation(tok.0, TokenAppContainerSid, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut n) == 0 {
                return err("TokenAppContainerSid");
            }
            let info = &*(buf.as_ptr() as *const TOKEN_APPCONTAINER_INFORMATION);
            format!("appcontainer {}", sid_string(info.TokenAppContainer).unwrap_or_default())
        }
    }

    fn sid_string(sid: PSID) -> Option<String> {
        unsafe {
            let mut s: windows_sys::core::PWSTR = std::ptr::null_mut();
            if ConvertSidToStringSidW(sid, &mut s) == 0 {
                return None;
            }
            let mut n = 0;
            while *s.add(n) != 0 {
                n += 1;
            }
            let out = String::from_utf16_lossy(std::slice::from_raw_parts(s, n));
            LocalFree(s as HLOCAL);
            Some(out)
        }
    }

    /// A pipe whose two ends are NOT inheritable: a concurrent `std::process::Command`
    /// spawn (which inherits every inheritable handle) cannot pick them up.
    fn pipe() -> Result<(Owned, Owned), String> {
        let sa =
            SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: std::ptr::null_mut(), bInheritHandle: 0 };
        let (mut r, mut w) = (std::ptr::null_mut(), std::ptr::null_mut());
        if unsafe { CreatePipe(&mut r, &mut w, &sa, 0) } == 0 {
            return Err(err("CreatePipe"));
        }
        Ok((Owned(r), Owned(w)))
    }

    #[allow(clippy::type_complexity)]
    fn create(
        spec: &Spec,
        job: &crate::job::Job,
        sid: Option<&[u8]>,
        token: Option<&Owned>,
        desktop: Option<&[u16]>,
    ) -> Result<(Owned, std::fs::File, std::fs::File), String> {
        let (in_r, in_w) = pipe()?;
        let (out_r, out_w) = pipe()?;
        let mut cmdline: Vec<u16> = {
            let mut s = quote_arg(&spec.exe.to_string_lossy());
            for a in spec.args {
                s.push(' ');
                s.push_str(&quote_arg(a));
            }
            s.encode_utf16().chain(std::iter::once(0)).collect()
        };
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let mut env: Vec<(String, OsString)> = spec.env.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        if !env.iter().any(|(k, _)| k.eq_ignore_ascii_case("SystemRoot")) {
            env.push(("SystemRoot".into(), root.clone()));
        }
        // Creating an AppContainer process expands the per-user folder variables from the
        // block we pass; without them CreateProcess fails with ERROR_ENVVAR_NOT_FOUND (203).
        // These are paths only, no secrets; the container still cannot open them.
        for k in ["USERPROFILE", "LOCALAPPDATA", "APPDATA", "SystemDrive", "windir", "ProgramData", "TEMP", "TMP"] {
            if !env.iter().any(|(e, _)| e.eq_ignore_ascii_case(k))
                && let Some(v) = std::env::var_os(k)
            {
                env.push((k.to_string(), v));
            }
        }
        env.sort_by_key(|(k, _)| k.to_ascii_uppercase());
        let mut block: Vec<u16> = Vec::new();
        for (k, v) in &env {
            block.extend(k.encode_utf16());
            block.push(b'=' as u16);
            block.extend(v.encode_wide());
            block.push(0);
        }
        block.push(0);
        let cwd = wide(&root);
        let app = wide(spec.exe.as_os_str());

        unsafe {
            let n_attr = if sid.is_some() { 4 } else { 3 };
            let mut size = 0usize;
            InitializeProcThreadAttributeList(std::ptr::null_mut(), n_attr, 0, &mut size);
            let mut attr_buf = vec![0u8; size];
            let attrs = attr_buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
            if InitializeProcThreadAttributeList(attrs, n_attr, 0, &mut size) == 0 {
                return Err(err("InitializeProcThreadAttributeList"));
            }
            struct AttrGuard(LPPROC_THREAD_ATTRIBUTE_LIST);
            impl Drop for AttrGuard {
                fn drop(&mut self) {
                    unsafe { DeleteProcThreadAttributeList(self.0) };
                }
            }
            let _g = AttrGuard(attrs);
            let handles = [in_r.0, out_w.0];
            let jobs = [job.raw()];
            let child_policy: u32 = PROCESS_CREATION_CHILD_PROCESS_RESTRICTED;
            let caps = SECURITY_CAPABILITIES {
                AppContainerSid: sid.map_or(std::ptr::null_mut(), |s| s.as_ptr() as PSID),
                Capabilities: std::ptr::null_mut(),
                CapabilityCount: 0,
                Reserved: 0,
            };
            let set = |a: u32, p: *const core::ffi::c_void, n: usize| {
                UpdateProcThreadAttribute(attrs, 0, a as usize, p, n, std::ptr::null_mut(), std::ptr::null()) != 0
            };
            if !set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, handles.as_ptr() as _, std::mem::size_of_val(&handles))
                || !set(PROC_THREAD_ATTRIBUTE_JOB_LIST, jobs.as_ptr() as _, std::mem::size_of_val(&jobs))
                || !set(PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, &child_policy as *const u32 as _, 4)
                || (sid.is_some() && !set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &caps as *const _ as _, std::mem::size_of::<SECURITY_CAPABILITIES>()))
            {
                return Err(err("UpdateProcThreadAttribute"));
            }
            let mut si: STARTUPINFOEXW = std::mem::zeroed();
            si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            // `lpDesktop` is a PWSTR in the API but never written to.
            si.StartupInfo.lpDesktop = desktop.map_or(std::ptr::null_mut(), |d| d.as_ptr() as *mut u16);
            si.StartupInfo.hStdInput = in_r.0;
            si.StartupInfo.hStdOutput = out_w.0;
            si.StartupInfo.hStdError = std::ptr::null_mut();
            si.lpAttributeList = attrs;
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            // DETACHED_PROCESS, not CREATE_NO_WINDOW: a hidden console still starts conhost.exe
            // for a console-subsystem child, and the job (one process, no children) refuses it,
            // so the child dies in kernelbase's init with 0xC0000142.
            let flags = EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | DETACHED_PROCESS;
            // PROC_THREAD_ATTRIBUTE_HANDLE_LIST needs inheritable handles. Only the two
            // child ends become inheritable, only for the duration of CreateProcess
            // (every spawn of this process holds SPAWN_LOCK), and the list gives the child
            // exactly these two. The parent ends never are.
            let spawning = super::SPAWN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            SetHandleInformation(in_r.0, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
            SetHandleInformation(out_w.0, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
            let ok = match token {
                Some(t) => CreateProcessAsUserW(
                    t.0,
                    app.as_ptr(),
                    cmdline.as_mut_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    1,
                    flags,
                    block.as_ptr() as _,
                    cwd.as_ptr(),
                    &si.StartupInfo,
                    &mut pi,
                ),
                None => CreateProcessW(
                    app.as_ptr(),
                    cmdline.as_mut_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    1,
                    flags,
                    block.as_ptr() as _,
                    cwd.as_ptr(),
                    &si.StartupInfo,
                    &mut pi,
                ),
            };
            let create_err = (ok == 0).then(|| err("CreateProcess"));
            SetHandleInformation(in_r.0, HANDLE_FLAG_INHERIT, 0);
            SetHandleInformation(out_w.0, HANDLE_FLAG_INHERIT, 0);
            drop(spawning);
            if let Some(e) = create_err {
                return Err(e);
            }
            CloseHandle(pi.hThread);
            // The child ends are the child's now.
            drop(in_r);
            drop(out_w);
            let stdin = std::fs::File::from_raw_handle(in_w.0 as _);
            let stdout = std::fs::File::from_raw_handle(out_r.0 as _);
            std::mem::forget(in_w);
            std::mem::forget(out_r);
            Ok((Owned(pi.hProcess), stdin, stdout))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_follows_commandlinetoargvw() {
        assert_eq!(quote_arg("--worker"), "--worker");
        assert_eq!(quote_arg(r"C:\Program Files\x.exe"), r#""C:\Program Files\x.exe""#);
        assert_eq!(quote_arg(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(quote_arg(r#"a"b"#), r#""a\"b""#);
        assert_eq!(quote_arg(""), r#""""#);
    }

    #[test]
    fn levels_are_ordered() {
        assert!(Level::AppContainer > Level::LowIntegrity && Level::LowIntegrity > Level::Job && Level::Job > Level::None);
    }
}
