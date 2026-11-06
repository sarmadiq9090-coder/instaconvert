//! Crash reports, "Report a problem", Store mode, sandbox level, "open folder".
//!
//! - `GET    /crashes`   `{count, latest, support_url}`
//! - `DELETE /crashes`   clear them
//! - `GET    /report`    `{url, latest}`: the UI opens `url` (fastkiwi.app/support,
//!   in the browser) and shows `latest` for the user to copy; nothing is sent.
//! - `GET    /platform`  `{build, packaged, package, data, sandbox, startup}`
//! - `PUT    /startup`   `{"on":bool}` (Store build: the package StartupTask, off by default)
//! - `POST   /open-exports`

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    routing::{get, post, put},
};
use linkme::distributed_slice;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{AppState, ROUTES};

#[distributed_slice(ROUTES)]
static R: fn() -> Router<AppState> = router;

fn router() -> Router<AppState> {
    Router::new()
        .route("/crashes", get(crashes).delete(clear_crashes))
        .route("/report", get(report))
        .route("/platform", get(platform_info))
        .route("/startup", put(startup))
        .route("/open-exports", post(open_exports))
}

fn latest(st: &AppState) -> (usize, String) {
    let list = platform::crash::list(&st.paths.crash);
    let latest = list
        .first()
        .and_then(|p| platform::data::read_capped(p, platform::data::MAX_CRASH_FILE))
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_default();
    (list.len(), latest)
}

async fn crashes(State(st): State<AppState>) -> Json<Value> {
    let (count, latest) = latest(&st);
    Json(json!({ "count": count, "latest": latest, "support_url": model::ids::SUPPORT_URL }))
}

async fn clear_crashes(State(st): State<AppState>) -> Json<Value> {
    Json(json!({ "removed": platform::crash::clear(&st.paths.crash) }))
}

async fn report(State(st): State<AppState>) -> Json<Value> {
    let (count, latest) = latest(&st);
    Json(json!({ "url": platform::crash::report_url(), "count": count, "latest": latest }))
}

async fn platform_info(State(st): State<AppState>) -> Json<Value> {
    let startup = tokio::task::spawn_blocking(platform::store::startup_state).await.ok().flatten();
    Json(json!({
        "build": if platform::store::STORE_BUILD { "store" } else { "portable" },
        "packaged": platform::store::is_packaged(),
        "package": platform::store::package_full_name(),
        "data": st.paths.root.display().to_string(),
        "sandbox": platform::sandbox::available(),
        "startup": startup,
    }))
}

#[derive(Deserialize)]
struct Startup {
    on: bool,
}

async fn startup(Json(s): Json<Startup>) -> (StatusCode, Json<Value>) {
    match tokio::task::spawn_blocking(move || platform::store::set_startup(s.on)).await {
        Ok(Ok(state)) => (StatusCode::OK, Json(json!({ "state": state }))),
        Ok(Err(e)) => (StatusCode::CONFLICT, Json(json!({ "error": e, "state": platform::store::startup_state() }))),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "internal" }))),
    }
}

async fn open_exports(State(st): State<AppState>) -> Json<Value> {
    let dir = st.paths.exports.clone();
    let _ = std::fs::create_dir_all(&dir);
    #[cfg(windows)]
    let ok = platform::sandbox::spawn_plain(std::process::Command::new("explorer").arg(&dir)).is_ok();
    #[cfg(not(windows))]
    let ok = false;
    Json(json!({ "ok": ok, "folder": dir.display().to_string() }))
}
