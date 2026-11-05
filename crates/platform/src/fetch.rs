//! Downloads for the updater and the model store.
//!
//! - `https://` goes through WinHTTP (Windows' own TLS (SChannel) and the
//!   system proxy; no TLS crate in the app). Redirects never go https → http.
//! - `http://127.0.0.1:<port>` / `http://localhost:<port>` only when a dev feed
//!   (`INSTACONVERT_UPDATE_FEED`) is set; `file:///` always (tests, CI feeds).
//!   Integrity never depends on the transport: every byte is checked against
//!   a sha256 from a manifest whose minisign signature was checked.
//! - [`download_resumable`] keeps `<dest>.part`, resumes with `Range`, checks
//!   size and sha256 and only then renames into place.
//!
//! Nothing here runs unless the user asks (update check, model download):
//! the offline modes make no network connections.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::Digest;

pub const FEED_ENV: &str = "INSTACONVERT_UPDATE_FEED";

#[derive(Debug)]
pub enum FetchError {
    NotFound,
    Http(u32),
    TooBig,
    Cancelled,
    Insecure(String),
    Mismatch(String),
    Io(std::io::Error),
    Net(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::NotFound => f.write_str("not found (404)"),
            FetchError::Http(c) => write!(f, "server returned HTTP {c}"),
            FetchError::TooBig => f.write_str("larger than expected"),
            FetchError::Cancelled => f.write_str("cancelled"),
            FetchError::Insecure(u) => write!(f, "refusing an insecure URL: {u}"),
            FetchError::Mismatch(m) => write!(f, "the download does not match the signed manifest ({m})"),
            FetchError::Io(e) => write!(f, "{e}"),
            FetchError::Net(m) => write!(f, "network error: {m}"),
        }
    }
}

impl std::error::Error for FetchError {}

impl From<std::io::Error> for FetchError {
    fn from(e: std::io::Error) -> Self {
        FetchError::Io(e)
    }
}

/// What a GET answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Got {
    /// The server honoured `from > 0` (HTTP 206): bytes start at `from`.
    pub partial: bool,
    /// Total size of the resource if known.
    pub total: Option<u64>,
}

/// A source of bytes. `sink` receives the body in chunks.
pub trait Transport: Sync {
    fn get(&self, url: &str, from: u64, sink: &mut dyn FnMut(&[u8]) -> std::io::Result<()>) -> Result<Got, FetchError>;
}

pub fn dev_feed_active() -> bool {
    std::env::var(FEED_ENV).is_ok_and(|v| !v.trim().is_empty())
}

/// https, file:///, or loopback http when a dev feed is active.
pub fn check_url(url: &str) -> Result<(), FetchError> {
    let loopback = url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:");
    if (url.starts_with("https://") && url.len() > 8) || url.starts_with("file:///") || (loopback && dev_feed_active()) {
        Ok(())
    } else {
        Err(FetchError::Insecure(url.to_string()))
    }
}

/// The transport the app uses: file:// locally, the rest through WinHTTP.
pub struct Default;

impl Transport for Default {
    fn get(&self, url: &str, from: u64, sink: &mut dyn FnMut(&[u8]) -> std::io::Result<()>) -> Result<Got, FetchError> {
        check_url(url)?;
        if let Some(p) = file_url_path(url) {
            return get_file(&p, from, sink);
        }
        #[cfg(windows)]
        {
            winhttp::get(url, from, sink)
        }
        #[cfg(not(windows))]
        {
            let _ = sink;
            Err(FetchError::Net("HTTP downloads are implemented for Windows only".into()))
        }
    }
}

/// `file:///C:/x/y` → `C:/x/y`, `file:///tmp/x` → `/tmp/x`.
pub fn file_url_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file:///")?;
    let rest = pct_decode(rest);
    if rest.len() > 1 && rest.as_bytes()[1] == b':' { Some(PathBuf::from(rest)) } else { Some(PathBuf::from(format!("/{rest}"))) }
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn get_file(p: &Path, from: u64, sink: &mut dyn FnMut(&[u8]) -> std::io::Result<()>) -> Result<Got, FetchError> {
    let mut f = std::fs::File::open(p).map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { FetchError::NotFound } else { FetchError::Io(e) })?;
    let total = f.metadata()?.len();
    let partial = from > 0 && from <= total;
    if partial {
        f.seek(SeekFrom::Start(from))?;
    }
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        sink(&buf[..n])?;
    }
    Ok(Got { partial, total: Some(total) })
}

/// The whole body, failing past `max` bytes.
pub fn get_capped(t: &dyn Transport, url: &str, max: usize) -> Result<Vec<u8>, FetchError> {
    let mut v = Vec::new();
    let r = t.get(url, 0, &mut |c| {
        if v.len() + c.len() > max {
            return Err(std::io::Error::other(TOO_BIG));
        }
        v.extend_from_slice(c);
        Ok(())
    });
    match r {
        Ok(_) => Ok(v),
        Err(FetchError::Io(e)) if e.to_string() == TOO_BIG => Err(FetchError::TooBig),
        Err(e) => Err(e),
    }
}

/// Progress: (bytes on disk, expected total).
pub type Progress<'a> = &'a mut dyn FnMut(u64, u64);

pub fn part_path(dest: &Path) -> PathBuf {
    let mut s = dest.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

/// Download `url` to `dest`, resuming `<dest>.part` from an earlier attempt.
/// `dest` appears only when exactly `size` bytes with `sha256` were received;
/// a mismatching part is deleted (so the next attempt starts clean). A
/// connection that drops keeps the part for the next call.
pub fn download_resumable(
    t: &dyn Transport,
    url: &str,
    dest: &Path,
    sha256: &str,
    size: u64,
    cancel: &AtomicBool,
    progress: Progress,
) -> Result<(), FetchError> {
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d)?;
    }
    let part = part_path(dest);
    match attempt(t, url, &part, size, cancel, progress, true)? {
        Some((have, hasher)) => finish(&part, dest, have, size, hasher, sha256),
        // The server ignored Range (or the part was bad): start once from zero.
        None => {
            let _ = std::fs::remove_file(&part);
            let (have, hasher) = attempt(t, url, &part, size, cancel, progress, false)?.ok_or(FetchError::TooBig)?;
            finish(&part, dest, have, size, hasher, sha256)
        }
    }
}

/// One GET into `part`. `Ok(None)`: resuming failed, retry from zero.
fn attempt(
    t: &dyn Transport,
    url: &str,
    part: &Path,
    size: u64,
    cancel: &AtomicBool,
    progress: Progress,
    resume: bool,
) -> Result<Option<(u64, sha2::Sha256)>, FetchError> {
    let mut hasher = sha2::Sha256::new();
    let mut have = 0u64;
    if resume && let Ok(mut f) = std::fs::File::open(part) {
        if f.metadata()?.len() > size {
            return Ok(None);
        }
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            have += n as u64;
        }
    }
    // Truncate through a handle with write access: Windows refuses set_len on an
    // append-only handle (FILE_APPEND_DATA without FILE_WRITE_DATA: access denied).
    if have == 0 {
        std::fs::OpenOptions::new().create(true).write(true).truncate(true).open(part)?;
    }
    let mut out = std::fs::OpenOptions::new().create(true).append(true).open(part)?;
    progress(have, size);
    let start = have;
    if have < size {
        let res = t.get(url, start, &mut |chunk| {
            if cancel.load(Ordering::Relaxed) {
                return Err(std::io::Error::other(CANCELLED));
            }
            if have + chunk.len() as u64 > size {
                return Err(std::io::Error::other(TOO_BIG));
            }
            out.write_all(chunk)?;
            hasher.update(chunk);
            have += chunk.len() as u64;
            progress(have, size);
            Ok(())
        });
        match res {
            Ok(g) if start > 0 && !g.partial => return Ok(None),
            Ok(_) => {}
            Err(FetchError::Io(e)) if e.to_string() == CANCELLED => return Err(FetchError::Cancelled),
            Err(FetchError::Io(e)) if e.to_string() == TOO_BIG && start > 0 => return Ok(None),
            Err(FetchError::Io(e)) if e.to_string() == TOO_BIG => {
                drop(out);
                let _ = std::fs::remove_file(part);
                return Err(FetchError::TooBig);
            }
            Err(e) => return Err(e),
        }
    }
    out.sync_all()?;
    Ok(Some((have, hasher)))
}

const CANCELLED: &str = "cancelled";
const TOO_BIG: &str = "too big";

fn finish(part: &Path, dest: &Path, have: u64, size: u64, hasher: sha2::Sha256, sha256: &str) -> Result<(), FetchError> {
    if have != size {
        return Err(FetchError::Net(format!("incomplete: {have} of {size} bytes")));
    }
    let got: String = hasher.finalize().iter().map(|x| format!("{x:02x}")).collect();
    if !got.eq_ignore_ascii_case(sha256) {
        let _ = std::fs::remove_file(part);
        return Err(FetchError::Mismatch(format!("sha256 {got}")));
    }
    let _ = std::fs::remove_file(dest);
    std::fs::rename(part, dest)?;
    Ok(())
}

/// sha256 of a file on disk (streamed).
pub fn sha256_file(p: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut h = sha2::Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|x| format!("{x:02x}")).collect())
}

#[cfg(windows)]
mod winhttp {
    use super::{FetchError, Got};
    use windows_sys::Win32::Networking::WinHttp::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct H(*mut core::ffi::c_void);
    impl Drop for H {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }

    fn last(what: &str) -> FetchError {
        FetchError::Net(format!("{what}: {}", std::io::Error::last_os_error()))
    }

    pub fn get(url: &str, from: u64, sink: &mut dyn FnMut(&[u8]) -> std::io::Result<()>) -> Result<Got, FetchError> {
        let wurl = wide(url);
        let agent = wide(&format!("instaconvert/{}", env!("CARGO_PKG_VERSION")));
        unsafe {
            // Automatic proxy (Windows 8.1+), else the default proxy settings.
            let mut session = H(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, std::ptr::null(), std::ptr::null(), 0));
            if session.0.is_null() {
                session = H(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, std::ptr::null(), std::ptr::null(), 0));
            }
            if session.0.is_null() {
                return Err(last("WinHttpOpen"));
            }
            WinHttpSetTimeouts(session.0, 0, 15_000, 30_000, 60_000);
            let mut c: URL_COMPONENTS = std::mem::zeroed();
            c.dwStructSize = std::mem::size_of::<URL_COMPONENTS>() as u32;
            c.dwHostNameLength = u32::MAX;
            c.dwUrlPathLength = u32::MAX;
            c.dwExtraInfoLength = u32::MAX;
            c.dwSchemeLength = u32::MAX;
            if WinHttpCrackUrl(wurl.as_ptr(), 0, 0, &mut c) == 0 {
                return Err(last("WinHttpCrackUrl"));
            }
            let part = |p: *mut u16, n: u32| if p.is_null() { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(p, n as usize)) };
            let host = wide(&part(c.lpszHostName, c.dwHostNameLength));
            let mut path = part(c.lpszUrlPath, c.dwUrlPathLength);
            path.push_str(&part(c.lpszExtraInfo, c.dwExtraInfoLength));
            if path.is_empty() {
                path.push('/');
            }
            let secure = c.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS;
            let connect = H(WinHttpConnect(session.0, host.as_ptr(), c.nPort, 0));
            if connect.0.is_null() {
                return Err(last("WinHttpConnect"));
            }
            let verb = wide("GET");
            let wpath = wide(&path);
            let req = H(WinHttpOpenRequest(
                connect.0,
                verb.as_ptr(),
                wpath.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                if secure { WINHTTP_FLAG_SECURE } else { 0 },
            ));
            if req.0.is_null() {
                return Err(last("WinHttpOpenRequest"));
            }
            // Never follow a redirect from https down to http (also the default).
            let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
            WinHttpSetOption(req.0, WINHTTP_OPTION_REDIRECT_POLICY, &policy as *const u32 as *const _, 4);
            let mut headers = String::from("Accept: application/octet-stream, application/json\r\n");
            if from > 0 {
                headers.push_str(&format!("Range: bytes={from}-\r\n"));
            }
            let wh: Vec<u16> = headers.encode_utf16().collect();
            if WinHttpSendRequest(req.0, wh.as_ptr(), wh.len() as u32, std::ptr::null(), 0, 0, 0) == 0 {
                return Err(last("WinHttpSendRequest"));
            }
            if WinHttpReceiveResponse(req.0, std::ptr::null_mut()) == 0 {
                return Err(last("WinHttpReceiveResponse"));
            }
            let mut code: u32 = 0;
            let mut len = 4u32;
            WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                std::ptr::null(),
                &mut code as *mut u32 as *mut _,
                &mut len,
                std::ptr::null_mut(),
            );
            match code {
                200 | 206 => {}
                404 => return Err(FetchError::NotFound),
                c => return Err(FetchError::Http(c)),
            }
            let mut buf = [0u16; 32];
            let mut blen = (buf.len() * 2) as u32;
            let total =
                if WinHttpQueryHeaders(req.0, WINHTTP_QUERY_CONTENT_LENGTH, std::ptr::null(), buf.as_mut_ptr() as *mut _, &mut blen, std::ptr::null_mut()) != 0
                {
                    String::from_utf16_lossy(&buf[..(blen / 2) as usize]).trim().parse::<u64>().ok()
                } else {
                    None
                };
            let partial = code == 206;
            let total = if partial { total.map(|t| t + from) } else { total };
            let mut chunk = vec![0u8; 64 * 1024];
            loop {
                let mut read = 0u32;
                if WinHttpReadData(req.0, chunk.as_mut_ptr() as *mut _, chunk.len() as u32, &mut read) == 0 {
                    return Err(last("WinHttpReadData"));
                }
                if read == 0 {
                    break;
                }
                sink(&chunk[..read as usize])?;
            }
            Ok(Got { partial, total })
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Mutex;

    /// In-memory server: honours Range unless `ignore_range`; can cut the
    /// connection after `cut_after` bytes.
    pub struct Mem {
        pub body: Vec<u8>,
        pub ignore_range: bool,
        pub cut_after: Mutex<Option<usize>>,
    }

    impl Transport for Mem {
        fn get(&self, _url: &str, from: u64, sink: &mut dyn FnMut(&[u8]) -> std::io::Result<()>) -> Result<Got, FetchError> {
            let partial = from > 0 && !self.ignore_range;
            let start = if partial { from as usize } else { 0 };
            let cut = self.cut_after.lock().unwrap().take();
            let end = cut.map_or(self.body.len(), |c| (start + c).min(self.body.len()));
            for c in self.body[start..end].chunks(7) {
                sink(c)?;
            }
            if cut.is_some() {
                return Err(FetchError::Net("connection reset".into()));
            }
            Ok(Got { partial, total: Some(self.body.len() as u64) })
        }
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ic-fetch-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn body() -> Vec<u8> {
        (0..10_000u32).flat_map(|i| i.to_le_bytes()).collect()
    }

    #[test]
    fn resumes_after_a_dropped_connection() {
        let b = body();
        let sha = crate::signed::sha256_hex(&b);
        let d = tmp("resume");
        let dest = d.join("m.onnx");
        let t = Mem { body: b.clone(), ignore_range: false, cut_after: Mutex::new(Some(12_345)) };
        let no = AtomicBool::new(false);
        let r = download_resumable(&t, "https://x/m", &dest, &sha, b.len() as u64, &no, &mut |_, _| {});
        assert!(matches!(r, Err(FetchError::Net(_))), "{r:?}");
        assert!(!dest.exists());
        assert_eq!(std::fs::metadata(part_path(&dest)).unwrap().len(), 12_345);
        let mut first = None;
        download_resumable(&t, "https://x/m", &dest, &sha, b.len() as u64, &no, &mut |h, _| {
            first.get_or_insert(h);
        })
        .unwrap();
        assert_eq!(first, Some(12_345), "resumed from the part");
        assert_eq!(std::fs::read(&dest).unwrap(), b);
        assert!(!part_path(&dest).exists());
    }

    #[test]
    fn server_ignoring_range_restarts_cleanly() {
        let b = body();
        let sha = crate::signed::sha256_hex(&b);
        let d = tmp("norange");
        let dest = d.join("m.onnx");
        std::fs::write(part_path(&dest), &b[..999]).unwrap();
        let t = Mem { body: b.clone(), ignore_range: true, cut_after: Mutex::new(None) };
        download_resumable(&t, "https://x/m", &dest, &sha, b.len() as u64, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b);
    }

    #[test]
    fn mismatch_and_oversize_are_refused_and_cleaned() {
        let b = body();
        let d = tmp("bad");
        let dest = d.join("m.onnx");
        let t = Mem { body: b.clone(), ignore_range: false, cut_after: Mutex::new(None) };
        let r = download_resumable(&t, "https://x/m", &dest, &"0".repeat(64), b.len() as u64, &AtomicBool::new(false), &mut |_, _| {});
        assert!(matches!(r, Err(FetchError::Mismatch(_))));
        assert!(!dest.exists() && !part_path(&dest).exists());
        let r = download_resumable(&t, "https://x/m", &dest, &crate::signed::sha256_hex(&b), 100, &AtomicBool::new(false), &mut |_, _| {});
        assert!(matches!(r, Err(FetchError::TooBig)), "{r:?}");
        assert!(!dest.exists() && !part_path(&dest).exists());
        let r = download_resumable(&t, "https://x/m", &dest, &crate::signed::sha256_hex(&b), b.len() as u64, &AtomicBool::new(true), &mut |_, _| {});
        assert!(matches!(r, Err(FetchError::Cancelled)));
    }

    #[test]
    fn urls_and_files() {
        assert!(check_url("https://github.com/x").is_ok());
        assert!(check_url("http://github.com/x").is_err());
        assert!(check_url("ftp://x").is_err());
        assert!(check_url("https://").is_err());
        assert_eq!(file_url_path("file:///C:/a%20b/c.json"), Some(PathBuf::from("C:/a b/c.json")));
        assert_eq!(file_url_path("file:///tmp/x"), Some(PathBuf::from("/tmp/x")));
        // Percent-decoding at the edges: a trailing %4 stays literal, %41 at the very end decodes.
        assert_eq!(pct_decode("a%4"), "a%4");
        assert_eq!(pct_decode("a%41"), "aA");
        assert_eq!(pct_decode("%41"), "A");
        assert_eq!(pct_decode("%"), "%");
        assert_eq!(pct_decode("%%41"), "%A");
        assert_eq!(pct_decode("%zz%2F"), "%zz/");
        let d = tmp("file");
        let p = d.join("f.bin");
        std::fs::write(&p, b"hello world").unwrap();
        let url = format!("file:///{}", p.display().to_string().replace('\\', "/").trim_start_matches('/'));
        assert_eq!(get_capped(&Default, &url, 100).unwrap(), b"hello world");
        assert!(matches!(get_capped(&Default, &url, 5), Err(FetchError::TooBig)));
        assert!(matches!(get_capped(&Default, &format!("{url}.missing"), 5), Err(FetchError::NotFound)));
    }
}
