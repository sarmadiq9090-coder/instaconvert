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

/// Measured figures only (written by the accuracy gate). Empty until measured.
const ACCURACY: &str = include_str!("../../../../bench/accuracy.json");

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
