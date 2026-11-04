//! Crash reports and "open folder".

use axum::{Json, Router, extract::State, routing::{get, post}};
use linkme::distributed_slice;
use serde_json::{Value, json};

use crate::{AppState, ROUTES};

#[distributed_slice(ROUTES)]
static R: fn() -> Router<AppState> = router;

fn router() -> Router<AppState> {
    Router::new().route("/crashes", get(crashes)).route("/open-exports", post(open_exports))
}

async fn crashes(State(st): State<AppState>) -> Json<Value> {
    let list = platform::crash::list(&st.paths.crash);
    let latest = list.first().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    Json(json!({ "count": list.len(), "latest": latest, "support_url": model::ids::SUPPORT_URL }))
}

async fn open_exports(State(st): State<AppState>) -> Json<Value> {
    let dir = st.paths.exports.clone();
    let _ = std::fs::create_dir_all(&dir);
    #[cfg(windows)]
    let ok = std::process::Command::new("explorer").arg(&dir).spawn().is_ok();
    #[cfg(not(windows))]
    let ok = false;
    Json(json!({ "ok": ok, "folder": dir.display().to_string() }))
}
