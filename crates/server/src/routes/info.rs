//! App facts for the UI: name, version, languages, exporters, reasons, features.

use axum::{Json, Router, extract::State, routing::get};
use linkme::distributed_slice;
use serde_json::{Value, json};

use crate::{AppState, ROUTES};

#[distributed_slice(ROUTES)]
static R: fn() -> Router<AppState> = router;

fn router() -> Router<AppState> {
    Router::new().route("/info", get(info)).route("/reasons", get(reasons))
}

/// Measured figures only, written by the accuracy gate alone:
/// `{measured: bool, pages: n, modes: {fast: {ok, n, silent}, accurate: {…}}}`.
const ACCURACY: &str = include_str!("../../../../bench/accuracy.json");

/// Model download sizes from the signed manifest (after `POST /models/refresh`):
/// `{known: bool, items: [{id, size, mode}], bytes_by_mode: {accurate: n, …}}`.
fn model_sizes(st: &AppState) -> Value {
    let cat = st.jobs.catalogue.lock().ok().and_then(|c| c.clone());
    let Some(cat) = cat else { return json!({ "known": false, "items": [], "bytes_by_mode": {} }) };
    let mut by_mode = serde_json::Map::new();
    for m in &cat {
        let k = m.mode.clone().unwrap_or_else(|| "accurate".into());
        let n = by_mode.get(&k).and_then(Value::as_u64).unwrap_or(0) + m.size;
        by_mode.insert(k, json!(n));
    }
    json!({ "known": true, "items": cat.iter().map(|m| json!({ "id": m.id, "size": m.size, "mode": m.mode })).collect::<Vec<_>>(), "bytes_by_mode": by_mode })
}

async fn info(State(st): State<AppState>) -> Json<Value> {
    let exporters: Vec<Value> = model::exporters().iter().map(|e| json!({ "id": e.id(), "ext": e.ext() })).collect();
    let accuracy: Value = serde_json::from_str(ACCURACY).unwrap_or(Value::Null);
    Json(json!({
        "name": model::APP_NAME,
        "version": env!("CARGO_PKG_VERSION"),
        "schema": model::SCHEMA,
        "lang": st.ui_lang().await,
        "settings": *st.settings.read().await,
        "exporters": exporters,
        "features": crate::FEATURES,
        "support_url": model::ids::SUPPORT_URL,
        "report_url": platform::crash::report_url(),
        "exports_folder": st.paths.exports.display().to_string(),
        "build": if platform::store::STORE_BUILD { "store" } else { "portable" },
        "packaged": platform::store::is_packaged(),
        "models": model_sizes(&st),
        "releases_url": format!("https://github.com/{}/releases", model::ids::REPO),
        "accuracy": accuracy,
        "engines": model::ENGINES.iter().map(|e| json!({"id": e.id(), "slot": format!("{:?}", e.slot()), "available": e.available()})).collect::<Vec<_>>(),
    }))
}

async fn reasons() -> Json<Value> {
    let mut m = serde_json::Map::new();
    for r in model::all_reasons() {
        m.insert(r.key.to_string(), json!({ "ar": r.ar, "en": r.en }));
    }
    Json(Value::Object(m))
}
