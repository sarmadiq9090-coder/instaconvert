//! Embedded UI (`ui/`). `index.html` gets the per-launch token, language and
//! direction injected, and a CSP header equal to its own meta policy.
//!
//! The token is handed out only with the launch key (`/?k=<key>`), which only
//! the app's own window (and the `--serve` console) knows: any other local
//! process can reach 127.0.0.1 and send a matching Host header, so serving the
//! token to every `GET /` would make it worthless.

use axum::{
    extract::State,
    http::{HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use rust_embed::Embed;

use crate::AppState;

#[derive(Embed)]
#[folder = "../../ui/"]
pub struct Ui;

pub async fn serve(State(st): State<AppState>, uri: Uri) -> Response {
    let path = match uri.path().trim_start_matches('/') {
        "" => "index.html",
        p => p,
    };
    if path.starts_with("api/") {
        return (StatusCode::NOT_FOUND, [(header::CONTENT_TYPE, "application/json")], r#"{"error":"not found"}"#).into_response();
    }
    let Some(file) = Ui::get(path) else {
        return (StatusCode::NOT_FOUND, [(header::X_CONTENT_TYPE_OPTIONS, "nosniff")], "not found").into_response();
    };
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let mut csp = None;
    let body: Vec<u8> = if path == "index.html" {
        let key = uri.query().and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("k="))).unwrap_or("");
        if !crate::guard::same_secret(key, &st.launch_key) {
            let msg = format!("افتح {0} من نافذته.\nOpen {0} from its own window.\n", model::APP_NAME);
            return (StatusCode::FORBIDDEN, [(header::CONTENT_TYPE, "text/plain; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], msg).into_response();
        }
        let s = String::from_utf8_lossy(&file.data).into_owned();
        let lang = st.ui_lang().await;
        let s = s
            .replace("__IC_TOKEN__", &st.token)
            .replace("__IC_LANG__", lang)
            .replace("__IC_DIR__", if lang == "ar" { "rtl" } else { "ltr" })
            .replace("__IC_NAME__", model::APP_NAME);
        csp = meta_csp(&s).map(|p| format!("{p}; frame-ancestors 'none'"));
        s.into_bytes()
    } else {
        file.data.into_owned()
    };
    // index.html carries the API token: never stored by any cache.
    let cache = if path == "index.html" { "no-store" } else { "no-cache" };
    let mut resp = ([(header::CONTENT_TYPE, mime.as_ref().to_string()), (header::CACHE_CONTROL, cache.to_string())], body).into_response();
    let h = resp.headers_mut();
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if let Some(c) = csp.and_then(|c| HeaderValue::from_str(&c).ok()) {
        h.insert(header::CONTENT_SECURITY_POLICY, c);
    }
    resp
}

fn meta_csp(html: &str) -> Option<String> {
    let start = html.find("http-equiv=\"Content-Security-Policy\"")?;
    let rest = &html[start..];
    let rest = &rest[..rest.find('>')?];
    let c = &rest[rest.find("content=\"")? + 9..];
    Some(c[..c.find('"')?].trim().to_string()).filter(|s| !s.is_empty())
}
