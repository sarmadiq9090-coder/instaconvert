//! Every request must carry `Host: 127.0.0.1:<port>` or `localhost:<port>`, and an
//! `Origin` (if any) of this server (CSRF / DNS rebinding, from Lemon). Every
//! `/api/` request must also carry the per-launch token (`X-IC-Token`): other
//! local processes and other Windows sessions can reach loopback too.

use axum::{
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};

#[derive(Clone)]
pub struct Guarded {
    pub port: u16,
    pub token: String,
}

pub const TOKEN_HEADER: &str = "x-ic-token";

pub async fn check(State(g): State<Guarded>, req: Request, next: Next) -> Response {
    let api = req.uri().path().starts_with("/api/");
    if host_ok(req.headers(), g.port) && (!api || token_ok(req.headers(), &g.token)) {
        next.run(req).await
    } else {
        (StatusCode::FORBIDDEN, [(header::CONTENT_TYPE, "application/json")], r#"{"error":"forbidden"}"#).into_response()
    }
}

fn token_ok(h: &HeaderMap, token: &str) -> bool {
    same_secret(h.get(TOKEN_HEADER).and_then(|v| v.to_str().ok()).unwrap_or(""), token)
}

/// Constant-time comparison of a presented secret with ours (never equal when ours is empty).
pub fn same_secret(got: &str, ours: &str) -> bool {
    !ours.is_empty() && got.len() == ours.len() && got.bytes().zip(ours.bytes()).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0
}

pub fn host_ok(headers: &HeaderMap, port: u16) -> bool {
    let local = |a: &str| a == format!("127.0.0.1:{port}") || a == format!("localhost:{port}");
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).is_some_and(local);
    let origin = match headers.get(header::ORIGIN).and_then(|o| o.to_str().ok()) {
        None => true,
        Some(o) => o.strip_prefix("http://").is_some_and(local),
    };
    host && origin
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn h(host: Option<&str>, origin: Option<&str>, tok: Option<&str>) -> HeaderMap {
        let mut m = HeaderMap::new();
        for (k, v) in [(header::HOST.as_str(), host), (header::ORIGIN.as_str(), origin), (TOKEN_HEADER, tok)] {
            if let Some(v) = v {
                m.insert(axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(), HeaderValue::from_str(v).unwrap());
            }
        }
        m
    }

    #[test]
    fn host_origin_and_token() {
        assert!(host_ok(&h(Some("127.0.0.1:9"), None, None), 9));
        assert!(host_ok(&h(Some("localhost:9"), Some("http://localhost:9"), None), 9));
        assert!(!host_ok(&h(Some("127.0.0.1:9"), Some("https://evil.example"), None), 9));
        assert!(!host_ok(&h(Some("evil.example:9"), None, None), 9));
        assert!(!host_ok(&h(None, None, None), 9));
        assert!(token_ok(&h(None, None, Some("abc")), "abc"));
        assert!(!token_ok(&h(None, None, Some("abd")), "abc"));
        assert!(!token_ok(&h(None, None, None), "abc"));
    }
}
