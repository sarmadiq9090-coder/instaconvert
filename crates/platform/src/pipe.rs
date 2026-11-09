//! The first instance listens on `\\.\pipe\FastKiwi.InstaConvert.<SID>`; a
//! later launch (Explorer menu, "Open with", a second double-click) sends its
//! files there and exits.
//!
//! - **Current user only.** The pipe's DACL grants the user's SID alone, its
//!   owner is set to that SID, remote clients are rejected
//!   (`PIPE_REJECT_REMOTE_CLIENTS`) and AppContainer/low-integrity processes
//!   (our own worker included) cannot open it.
//! - **No squatting.** The server creates it with `FILE_FLAG_FIRST_PIPE_INSTANCE`;
//!   the client checks the pipe's owner is its own SID before sending (another
//!   user cannot create a pipe owned by us), and connects with
//!   `SECURITY_IDENTIFICATION` so the server cannot impersonate it.
//! - **Protocol:** one request, one reply, each `[u32 LE length][JSON]`, at most
//!   [`MAX_MSG`] bytes. The receiver re-checks every path ([`crate::queue`]).

use std::io::{Read, Write};
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub const MAX_MSG: usize = 1024 * 1024;
pub const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub v: u32,
    /// Absolute paths (the sender resolves relative ones; the receiver re-checks).
    #[serde(default)]
    pub files: Vec<String>,
    /// The sender's working folder.
    #[serde(default)]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub ok: bool,
    #[serde(default)]
    pub accepted: usize,
    #[serde(default)]
    pub rejected: usize,
    /// The server's process id (so the client can let it take the foreground).
    #[serde(default)]
    pub pid: u32,
}

pub fn write_frame(w: &mut impl Write, v: &impl Serialize) -> std::io::Result<()> {
    let b = serde_json::to_vec(v).map_err(std::io::Error::other)?;
    if b.len() > MAX_MSG {
        return Err(std::io::Error::other("message too large"));
    }
    w.write_all(&(b.len() as u32).to_le_bytes())?;
    w.write_all(&b)?;
    w.flush()
}

pub fn read_frame<T: for<'de> Deserialize<'de>>(r: &mut impl Read) -> std::io::Result<T> {
    let mut n = [0u8; 4];
    r.read_exact(&mut n)?;
    let n = u32::from_le_bytes(n) as usize;
    if n > MAX_MSG {
        return Err(std::io::Error::other("message too large"));
    }
    let mut b = vec![0u8; n];
    r.read_exact(&mut b)?;
    serde_json::from_slice(&b).map_err(std::io::Error::other)
}

/// The pipe name for the current user.
pub fn name() -> std::io::Result<String> {
    #[cfg(windows)]
    {
        Ok(format!("{}{}", model::ids::PIPE_PREFIX, win::user_sid_string()?))
    }
    #[cfg(not(windows))]
    {
        Ok(format!("{}dev", model::ids::PIPE_PREFIX))
    }
}

/// Start serving in a background thread. Fails if the pipe already exists
/// (another instance, or someone squatting the name).
pub fn serve(handler: impl Fn(Message) -> Reply + Send + 'static) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        win::serve(Box::new(handler))
    }
    #[cfg(not(windows))]
    {
        let _ = handler;
        Ok(())
    }
}

/// Send `msg` to the running instance, retrying for `wait` while it starts.
pub fn send(msg: &Message, wait: Duration) -> std::io::Result<Reply> {
    #[cfg(windows)]
    {
        win::send(msg, wait)
    }
    #[cfg(not(windows))]
    {
        let _ = (msg, wait);
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no pipe on this platform"))
    }
}

#[cfg(windows)]
pub(crate) use win::{sid_string, user_sid_string};

#[cfg(windows)]
mod win {
    use super::*;
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Security::Authorization::*;
    use windows_sys::Win32::Security::*;
    use windows_sys::Win32::Storage::FileSystem::*;
    use windows_sys::Win32::System::Pipes::*;
    use windows_sys::Win32::System::Threading::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// The current user's SID as bytes.
    pub fn user_sid() -> std::io::Result<Vec<u8>> {
        unsafe {
            let mut tok: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let sid = token_user(tok);
            let err = std::io::Error::last_os_error();
            CloseHandle(tok);
            sid.ok_or(err)
        }
    }

    pub fn user_sid_string() -> std::io::Result<String> {
        let sid = user_sid()?;
        sid_string(sid.as_ptr() as PSID).ok_or_else(std::io::Error::last_os_error)
    }

    /// "S-1-…" for a SID (the sandbox uses it too), `None` if Windows refuses it.
    pub(crate) fn sid_string(sid: PSID) -> Option<String> {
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

    struct Sd(PSECURITY_DESCRIPTOR);
    impl Drop for Sd {
        fn drop(&mut self) {
            unsafe { LocalFree(self.0 as HLOCAL) };
        }
    }

    fn create(first: bool, sd: &Sd, name: &[u16]) -> std::io::Result<HANDLE> {
        let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: 0 };
        let open = PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
        let h = unsafe {
            CreateNamedPipeW(name.as_ptr(), open, PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, 1, 65536, 65536, 0, &sa)
        };
        if h == INVALID_HANDLE_VALUE { Err(std::io::Error::last_os_error()) } else { Ok(h) }
    }

    pub fn serve(handler: Box<dyn Fn(Message) -> Reply + Send>) -> std::io::Result<()> {
        let sid = user_sid_string()?;
        // Owner and the only allowed principal: this user. Protected DACL.
        let sddl = wide(&format!("O:{sid}D:P(A;;GA;;;{sid})"));
        let mut psd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut psd, std::ptr::null_mut()) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let sd = Sd(psd);
        let name = wide(&name()?);
        let first = create(true, &sd, &name)?;
        struct SendH(HANDLE, #[allow(dead_code)] Sd); // keeps the descriptor alive with the pipe
        unsafe impl Send for SendH {}
        let state = SendH(first, sd);
        std::thread::Builder::new().name("instance-pipe".into()).spawn(move || {
            let state = state;
            let h = state.0;
            loop {
                let ok = unsafe { ConnectNamedPipe(h, std::ptr::null_mut()) } != 0 || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
                if ok {
                    // Borrow the handle as a File without closing it.
                    let mut f = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_handle(h as _) });
                    if let Ok(msg) = read_frame::<Message>(&mut *f) {
                        let mut reply = handler(msg);
                        reply.pid = std::process::id();
                        let _ = write_frame(&mut *f, &reply);
                        unsafe { FlushFileBuffers(h) };
                    }
                }
                unsafe { DisconnectNamedPipe(h) };
            }
        })?;
        Ok(())
    }

    /// The integrity RID (0x1000 low, 0x2000 medium, 0x3000 high…) of a token.
    fn integrity(token: HANDLE) -> Option<u32> {
        unsafe {
            let mut len = 0u32;
            GetTokenInformation(token, TokenIntegrityLevel, std::ptr::null_mut(), 0, &mut len);
            let mut buf = vec![0u8; len as usize];
            if len == 0 || GetTokenInformation(token, TokenIntegrityLevel, buf.as_mut_ptr() as _, len, &mut len) == 0 {
                return None;
            }
            let tml = &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL);
            let n = *GetSidSubAuthorityCount(tml.Label.Sid);
            if n == 0 {
                return None;
            }
            Some(*GetSidSubAuthority(tml.Label.Sid, n as u32 - 1))
        }
    }

    fn token_user(token: HANDLE) -> Option<Vec<u8>> {
        unsafe {
            let mut len = 0u32;
            GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut len);
            let mut buf = vec![0u8; len as usize];
            if len == 0 || GetTokenInformation(token, TokenUser, buf.as_mut_ptr() as _, len, &mut len) == 0 {
                return None;
            }
            let tu = &*(buf.as_ptr() as *const TOKEN_USER);
            let n = GetLengthSid(tu.User.Sid) as usize;
            let mut sid = vec![0u8; n];
            CopySid(n as u32, sid.as_mut_ptr() as PSID, tu.User.Sid);
            Some(sid)
        }
    }

    /// The process serving the pipe is ours: same user, integrity level not
    /// below ours (a low-integrity process of the same user could create a pipe
    /// owned by our SID), and an `instaconvert.exe` image.
    fn server_is_ours(h: HANDLE) -> bool {
        unsafe {
            let mut pid = 0u32;
            if GetNamedPipeServerProcessId(h, &mut pid) == 0 || pid == 0 {
                return false;
            }
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if p.is_null() {
                return false;
            }
            let mut name = vec![0u16; 32_768];
            let mut n = name.len() as u32;
            let image_ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, name.as_mut_ptr(), &mut n) != 0
                && std::path::Path::new(&String::from_utf16_lossy(&name[..n as usize])).file_name().is_some_and(|f| f.eq_ignore_ascii_case(model::ids::EXE));
            let mut theirs: HANDLE = std::ptr::null_mut();
            let tok_ok = OpenProcessToken(p, TOKEN_QUERY, &mut theirs) != 0;
            CloseHandle(p);
            if !tok_ok {
                return false;
            }
            let mut mine: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut mine) == 0 {
                CloseHandle(theirs);
                return false;
            }
            let same_user = matches!((token_user(theirs), token_user(mine)), (Some(a), Some(b)) if EqualSid(a.as_ptr() as PSID, b.as_ptr() as PSID) != 0);
            let il_ok = matches!((integrity(theirs), integrity(mine)), (Some(t), Some(m)) if t >= m);
            CloseHandle(theirs);
            CloseHandle(mine);
            image_ok && same_user && il_ok
        }
    }

    /// The pipe's owner is our own SID (not a pipe squatted by another user).
    fn owned_by_me(h: HANDLE) -> bool {
        let Ok(me) = user_sid() else { return false };
        unsafe {
            let mut owner: PSID = std::ptr::null_mut();
            let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            if GetSecurityInfo(
                h,
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut sd,
            ) != ERROR_SUCCESS
            {
                return false;
            }
            let same = !owner.is_null() && EqualSid(owner, me.as_ptr() as PSID) != 0;
            LocalFree(sd as HLOCAL);
            same
        }
    }

    pub fn send(msg: &Message, wait: Duration) -> std::io::Result<Reply> {
        let name = wide(&name()?);
        let deadline = std::time::Instant::now() + wait;
        let h = loop {
            let h = unsafe {
                CreateFileW(
                    name.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    std::ptr::null_mut(),
                )
            };
            if h != INVALID_HANDLE_VALUE {
                break h;
            }
            let e = std::io::Error::last_os_error();
            if std::time::Instant::now() >= deadline {
                return Err(e);
            }
            match e.raw_os_error().map(|c| c as u32) {
                Some(ERROR_PIPE_BUSY) => unsafe {
                    WaitNamedPipeW(name.as_ptr(), 200);
                },
                _ => std::thread::sleep(Duration::from_millis(100)),
            }
        };
        let mut f = unsafe { std::fs::File::from_raw_handle(h as _) };
        if !owned_by_me(h) || !server_is_ours(h) {
            return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "the instance pipe is not served by this user's InstaConvert"));
        }
        write_frame(&mut f, msg)?;
        read_frame(&mut f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The SID comes through the one token reader, as bytes and as the text in the pipe's name.
    #[cfg(windows)]
    #[test]
    fn the_users_sid_reads_as_text() {
        assert!(!win::user_sid().unwrap().is_empty());
        assert!(win::user_sid_string().unwrap().starts_with("S-1-"));
    }

    #[test]
    fn frames_round_trip_and_are_capped() {
        let m = Message { v: VERSION, files: vec!["C:\\a.pdf".into()], cwd: Some("C:\\".into()) };
        let mut buf = Vec::new();
        write_frame(&mut buf, &m).unwrap();
        assert_eq!(read_frame::<Message>(&mut buf.as_slice()).unwrap(), m);
        let mut huge = (MAX_MSG as u32 + 1).to_le_bytes().to_vec();
        huge.extend_from_slice(b"{}");
        assert!(read_frame::<Message>(&mut huge.as_slice()).is_err());
        assert!(read_frame::<Message>(&mut &b"\x05\x00\x00\x00{"[..]).is_err());
        assert!(name().unwrap().starts_with(model::ids::PIPE_PREFIX));
    }
}
