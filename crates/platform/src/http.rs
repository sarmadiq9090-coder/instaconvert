//! One request at a time for the online modes (the parent process only, never the worker).
//!
//! - `https://` through WinHTTP (Windows' TLS and proxy; no TLS crate), certificates checked.
//! - Redirects are never followed: the API key must not reach another host. A 3xx is an answer.
//! - The answer is capped while it arrives, so an oversized one stops at the cap.
//! - Nothing here logs. `Secret`, `Request` and `Response` print no values.
//!
//! [`Client::loopback_for_tests`] speaks plain http to 127.0.0.1 and nothing else; no setting,
//! environment variable or route can select it. Only test code builds it.

/// An API key in memory: wiped on drop, printed as nothing.
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn new(s: String) -> Self {
        Self(s.into_bytes())
    }
    pub fn expose(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or("")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// Overwrite with zeros in a way the optimiser keeps.
pub(crate) fn wipe<T: Copy + Default>(b: &mut [T]) {
    for x in b.iter_mut() {
        unsafe { std::ptr::write_volatile(x, T::default()) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Delete,
}

impl Method {
    fn name(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Delete => "DELETE",
        }
    }
}

pub enum Header<'a> {
    Plain(&'a str),
    Secret(&'a Secret),
}

impl Header<'_> {
    fn value(&self) -> &str {
        match self {
            Header::Plain(s) => s,
            Header::Secret(s) => s.expose(),
        }
    }
}

pub struct Request<'a> {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(&'static str, Header<'a>)>,
    pub body: &'a [u8],
    /// The answer stops here with [`NetError::TooBig`].
    pub max_response: usize,
    pub cancelled: &'a (dyn Fn() -> bool + Sync),
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// What went wrong, with no text from the other side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetError {
    /// The URL is not one this client may call.
    Refused,
    /// No connection, or it dropped.
    Connect,
    Timeout,
    /// The certificate or the TLS handshake failed.
    Tls,
    TooBig,
    Cancelled,
    /// No HTTPS on this platform (the app is Windows only).
    Unsupported,
}

pub trait Http: Send + Sync {
    fn send(&self, r: &Request<'_>) -> Result<Response, NetError>;
}

/// The transport the app uses.
pub struct Client {
    loopback: bool,
}

impl Client {
    /// `https://` only.
    pub fn system() -> Self {
        Self { loopback: false }
    }
    /// `http://127.0.0.1:<port>` only, no proxy. For the mock server in tests.
    #[doc(hidden)]
    pub fn loopback_for_tests() -> Self {
        Self { loopback: true }
    }
    fn allowed(&self, url: &str) -> bool {
        let rest = if self.loopback { url.strip_prefix("http://127.0.0.1:") } else { url.strip_prefix("https://") };
        rest.is_some_and(|r| !r.is_empty()) && !url.chars().any(|c| c.is_control() || c == ' ')
    }
}

impl Http for Client {
    fn send(&self, r: &Request<'_>) -> Result<Response, NetError> {
        if !self.allowed(&r.url) {
            return Err(NetError::Refused);
        }
        if (r.cancelled)() {
            return Err(NetError::Cancelled);
        }
        // Whatever the caller built, a value with a line break must not add a header.
        if r.headers.iter().any(|(_, v)| v.value().chars().any(|c| c.is_control())) {
            return Err(NetError::Refused);
        }
        imp::send(r, self.loopback)
    }
}

#[cfg(windows)]
mod imp {
    use super::{NetError, Request, Response, wipe};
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

    /// The last WinHTTP error as a type. The text of the error is dropped on purpose.
    fn last() -> NetError {
        classify(std::io::Error::last_os_error().raw_os_error().unwrap_or(0))
    }

    fn classify(code: i32) -> NetError {
        match code {
            12002 => NetError::Timeout,   // ERROR_WINHTTP_TIMEOUT
            12017 => NetError::Cancelled, // ERROR_WINHTTP_OPERATION_CANCELLED
            // Certificate and secure-channel errors.
            12037 | 12038 | 12044 | 12045 | 12057 | 12157 | 12169 | 12175 | 12179 | 12180 => NetError::Tls,
            _ => NetError::Connect,
        }
    }

    pub(super) fn send(r: &Request<'_>, loopback: bool) -> Result<Response, NetError> {
        let wurl = wide(&r.url);
        let agent = wide(&format!("instaconvert/{}", env!("CARGO_PKG_VERSION")));
        unsafe {
            let access = if loopback { WINHTTP_ACCESS_TYPE_NO_PROXY } else { WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY };
            let mut session = H(WinHttpOpen(agent.as_ptr(), access, std::ptr::null(), std::ptr::null(), 0));
            if session.0.is_null() {
                session = H(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, std::ptr::null(), std::ptr::null(), 0));
            }
            if session.0.is_null() {
                return Err(last());
            }
            // Name lookup, connect, send, wait for the answer (a page can take a model a while).
            WinHttpSetTimeouts(session.0, 15_000, 15_000, 120_000, 180_000);
            // TLS 1.2 or newer; a Windows that does not know 1.3 keeps 1.2 only.
            let tls: u32 = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
            if WinHttpSetOption(session.0, WINHTTP_OPTION_SECURE_PROTOCOLS, &tls as *const u32 as *const _, 4) == 0 {
                let tls: u32 = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2;
                WinHttpSetOption(session.0, WINHTTP_OPTION_SECURE_PROTOCOLS, &tls as *const u32 as *const _, 4);
            }
            let mut c: URL_COMPONENTS = std::mem::zeroed();
            c.dwStructSize = std::mem::size_of::<URL_COMPONENTS>() as u32;
            c.dwHostNameLength = u32::MAX;
            c.dwUrlPathLength = u32::MAX;
            c.dwExtraInfoLength = u32::MAX;
            c.dwSchemeLength = u32::MAX;
            if WinHttpCrackUrl(wurl.as_ptr(), 0, 0, &mut c) == 0 {
                return Err(NetError::Refused);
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
                return Err(last());
            }
            let verb = wide(r.method.name());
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
                return Err(last());
            }
            // Never follow a redirect: the key header would go along.
            let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
            WinHttpSetOption(req.0, WINHTTP_OPTION_REDIRECT_POLICY, &policy as *const u32 as *const _, 4);
            let mut hs = String::new();
            for (k, v) in &r.headers {
                hs.push_str(k);
                hs.push_str(": ");
                hs.push_str(v.value());
                hs.push_str("\r\n");
            }
            let mut wh: Vec<u16> = hs.encode_utf16().collect();
            // These two hold the key: overwrite them before they are freed.
            let mut hs = hs.into_bytes();
            wipe(&mut hs);
            let sent = WinHttpSendRequest(
                req.0,
                if wh.is_empty() { std::ptr::null() } else { wh.as_ptr() },
                wh.len() as u32,
                if r.body.is_empty() { std::ptr::null() } else { r.body.as_ptr() as *const _ },
                r.body.len() as u32,
                r.body.len() as u32,
                0,
            );
            let sent_err = if sent == 0 { Some(last()) } else { None };
            wipe(&mut wh);
            if let Some(e) = sent_err {
                return Err(e);
            }
            if WinHttpReceiveResponse(req.0, std::ptr::null_mut()) == 0 {
                return Err(last());
            }
            let mut code: u32 = 0;
            let mut len = 4u32;
            if WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                std::ptr::null(),
                &mut code as *mut u32 as *mut _,
                &mut len,
                std::ptr::null_mut(),
            ) == 0
            {
                return Err(last());
            }
            let headers = raw_headers(req.0);
            let declared = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.parse::<u64>().ok());
            if declared.is_some_and(|n| n > r.max_response as u64) {
                return Err(NetError::TooBig);
            }
            let mut body = Vec::new();
            let mut chunk = vec![0u8; 64 * 1024];
            loop {
                if (r.cancelled)() {
                    return Err(NetError::Cancelled);
                }
                let mut read = 0u32;
                if WinHttpReadData(req.0, chunk.as_mut_ptr() as *mut _, chunk.len() as u32, &mut read) == 0 {
                    return Err(last());
                }
                if read == 0 {
                    break;
                }
                if body.len() + read as usize > r.max_response {
                    return Err(NetError::TooBig);
                }
                body.extend_from_slice(&chunk[..read as usize]);
            }
            Ok(Response { status: code.min(u16::MAX as u32) as u16, headers, body })
        }
    }

    /// Every response header, at most 64 KiB of them.
    unsafe fn raw_headers(req: *mut core::ffi::c_void) -> Vec<(String, String)> {
        let mut buf = vec![0u16; 32 * 1024];
        let mut blen = (buf.len() * 2) as u32;
        let ok =
            unsafe { WinHttpQueryHeaders(req, WINHTTP_QUERY_RAW_HEADERS_CRLF, std::ptr::null(), buf.as_mut_ptr() as *mut _, &mut blen, std::ptr::null_mut()) };
        if ok == 0 {
            return Vec::new();
        }
        let s = String::from_utf16_lossy(&buf[..(blen as usize / 2).min(buf.len())]);
        s.lines().skip(1).filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect()
    }
}

/// Not Windows: the loopback mock over std::net, so the CI's Linux tests run the same flows.
/// There is no HTTPS here.
#[cfg(not(windows))]
mod imp {
    use super::{NetError, Request, Response};
    use std::io::{Read, Write};

    pub(super) fn send(r: &Request<'_>, loopback: bool) -> Result<Response, NetError> {
        if !loopback {
            return Err(NetError::Unsupported);
        }
        let rest = r.url.strip_prefix("http://").ok_or(NetError::Refused)?;
        let (host, path) = rest.split_once('/').map_or((rest, "/".to_string()), |(h, p)| (h, format!("/{p}")));
        let mut s = std::net::TcpStream::connect(host).map_err(|_| NetError::Connect)?;
        let t = Some(std::time::Duration::from_secs(30));
        let _ = s.set_read_timeout(t);
        let _ = s.set_write_timeout(t);
        let mut head = format!("{} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n", r.method.name(), r.body.len());
        for (k, v) in &r.headers {
            head.push_str(&format!("{k}: {}\r\n", v.value()));
        }
        head.push_str("\r\n");
        s.write_all(head.as_bytes()).map_err(|_| NetError::Connect)?;
        s.write_all(r.body).map_err(|_| NetError::Connect)?;
        let mut all = Vec::new();
        let mut chunk = [0u8; 64 * 1024];
        let mut header_end = None;
        loop {
            if (r.cancelled)() {
                return Err(NetError::Cancelled);
            }
            let n = match s.read(&mut chunk) {
                Ok(n) => n,
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Err(NetError::Timeout),
                Err(_) => return Err(NetError::Connect),
            };
            if n == 0 {
                break;
            }
            all.extend_from_slice(&chunk[..n]);
            if header_end.is_none() {
                header_end = all.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4);
                if let Some(e) = header_end {
                    let head = String::from_utf8_lossy(&all[..e]).to_ascii_lowercase();
                    let declared = head.lines().find_map(|l| l.strip_prefix("content-length:").and_then(|v| v.trim().parse::<u64>().ok()));
                    if declared.is_some_and(|d| d > r.max_response as u64) {
                        return Err(NetError::TooBig);
                    }
                }
            }
            if let Some(e) = header_end
                && all.len() - e > r.max_response
            {
                return Err(NetError::TooBig);
            }
        }
        let e = header_end.ok_or(NetError::Connect)?;
        let head = String::from_utf8_lossy(&all[..e]).into_owned();
        let mut lines = head.split("\r\n");
        let status = lines.next().and_then(|l| l.split(' ').nth(1)).and_then(|c| c.parse().ok()).ok_or(NetError::Connect)?;
        let headers: Vec<(String, String)> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect();
        let body = all[e..].to_vec();
        let declared = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.parse::<usize>().ok());
        if declared.is_some_and(|n| n != body.len()) {
            return Err(NetError::Connect);
        }
        Ok(Response { status, headers, body })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn no() -> bool {
        false
    }

    fn req(url: String) -> Request<'static> {
        Request { method: Method::Get, url, headers: vec![], body: &[], max_response: 1024, cancelled: &no }
    }

    /// Answer one connection with `answer`, returning what arrived.
    fn serve_once(answer: Vec<u8>) -> (u16, std::thread::JoinHandle<Vec<u8>>) {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut got = Vec::new();
            let mut b = [0u8; 4096];
            loop {
                let n = s.read(&mut b).unwrap_or(0);
                got.extend_from_slice(&b[..n]);
                if n == 0 || got.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let _ = s.write_all(&answer);
            got
        });
        (port, t)
    }

    #[test]
    fn a_secret_prints_nothing() {
        let s = Secret::new("synthetic-key-abc".into());
        assert_eq!(format!("{s:?}"), "Secret(..)");
        assert_eq!(s.expose(), "synthetic-key-abc");
    }

    #[test]
    fn the_system_client_refuses_plain_http() {
        let c = Client::system();
        for u in ["http://127.0.0.1:1/x", "http://example.com/x", "file:///c:/x", "ftp://x", "https://"] {
            assert_eq!(c.send(&req(u.into())).err(), Some(NetError::Refused), "{u}");
        }
    }

    #[test]
    fn the_loopback_client_refuses_everything_else() {
        let c = Client::loopback_for_tests();
        for u in ["https://example.com/x", "http://example.com:80/x", "http://localhost:1/x"] {
            assert_eq!(c.send(&req(u.into())).err(), Some(NetError::Refused), "{u}");
        }
    }

    #[test]
    fn a_header_cannot_inject_another() {
        let c = Client::loopback_for_tests();
        let mut r = req("http://127.0.0.1:1/x".into());
        r.headers.push(("x-test", Header::Plain("a\r\nEvil: 1")));
        assert_eq!(c.send(&r).err(), Some(NetError::Refused));
    }

    #[test]
    fn a_closed_port_is_a_typed_error() {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        assert_eq!(Client::loopback_for_tests().send(&req(format!("http://127.0.0.1:{port}/x"))).err(), Some(NetError::Connect));
    }

    #[test]
    fn answers_and_headers_arrive() {
        let (port, t) = serve_once(b"HTTP/1.1 202 Accepted\r\nOperation-Location: abc\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_vec());
        let r = Client::loopback_for_tests().send(&req(format!("http://127.0.0.1:{port}/x"))).unwrap();
        assert_eq!((r.status, r.header("operation-location"), r.body.as_slice()), (202, Some("abc"), &b"ok"[..]));
        t.join().unwrap();
    }

    #[test]
    fn a_redirect_is_returned_not_followed() {
        let (port, t) = serve_once(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/evil\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec());
        let r = Client::loopback_for_tests().send(&req(format!("http://127.0.0.1:{port}/x"))).unwrap();
        assert_eq!(r.status, 302);
        t.join().unwrap();
    }

    #[test]
    fn an_oversized_answer_stops_at_the_cap() {
        // Declared size over the cap.
        let (port, t) = serve_once(b"HTTP/1.1 200 OK\r\nContent-Length: 999999\r\nConnection: close\r\n\r\nabc".to_vec());
        assert_eq!(Client::loopback_for_tests().send(&req(format!("http://127.0.0.1:{port}/x"))).err(), Some(NetError::TooBig));
        t.join().unwrap();
        // No declared size: stops while reading.
        let mut a = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec();
        a.extend(std::iter::repeat_n(b'x', 8192));
        let (port, t) = serve_once(a);
        assert_eq!(Client::loopback_for_tests().send(&req(format!("http://127.0.0.1:{port}/x"))).err(), Some(NetError::TooBig));
        t.join().unwrap();
    }

    #[test]
    fn a_cancelled_request_is_not_sent() {
        let yes = || true;
        let mut r = req("http://127.0.0.1:1/x".into());
        r.cancelled = &yes;
        assert_eq!(Client::loopback_for_tests().send(&r).err(), Some(NetError::Cancelled));
    }
}
