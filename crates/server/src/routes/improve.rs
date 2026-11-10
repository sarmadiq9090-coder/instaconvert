//! "Help improve" (`improve_stats`, off by default): what would be sent, and deleting it.
//! The records themselves come from [`collect`], called by the decision routes, and the
//! weekly sender is [`spawn_sender`]. Parent process only (`platform::improve`).

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get},
};
use linkme::distributed_slice;
use serde_json::json;

use crate::routes::docs::err;
use crate::{AppState, ROUTES};

#[distributed_slice(ROUTES)]
static R: fn() -> Router<AppState> = router;

fn router() -> Router<AppState> {
    Router::new().route("/improve/preview", get(preview)).route("/improve/queue", delete(forget))
}

/// Exactly what the next send would post: `{enabled, endpoint, queued, bytes, payload:
/// {schema, records}}`. `endpoint`: whether a receiver is configured (none yet, so nothing is
/// ever sent). `queued`: every record kept; `payload` holds the first of them that fit one
/// upload of `bytes` (gzip). Off: `{enabled: false, …, queued: 0, payload: {records: []}}`.
async fn preview(State(st): State<AppState>) -> Response {
    let settings = st.settings.read().await;
    let endpoint = platform::improve::endpoint().is_some();
    if !settings.improve_stats {
        let empty = platform::improve::Payload { schema: platform::improve::SCHEMA.into(), records: vec![] };
        return Json(json!({ "enabled": false, "endpoint": endpoint, "queued": 0, "bytes": 0, "payload": empty })).into_response();
    }
    let dir = st.improve_dir();
    match tokio::task::spawn_blocking(move || {
        let all = platform::improve::queued(&dir);
        let (payload, bytes, _) = platform::improve::batch(&all);
        (all.len(), payload, bytes.len())
    })
    .await
    {
        Ok((queued, payload, bytes)) => Json(json!({ "enabled": true, "endpoint": endpoint, "queued": queued, "bytes": bytes, "payload": payload })).into_response(),
        Err(_) => err(StatusCode::INTERNAL_SERVER_ERROR, "internal"),
    }
}

/// Delete every kept record (works with the setting on or off): 204.
async fn forget(State(st): State<AppState>) -> Response {
    let _settings = st.settings.read().await;
    let dir = st.improve_dir();
    match tokio::task::spawn_blocking(move || platform::improve::clear(&dir)).await {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        _ => err(StatusCode::INTERNAL_SERVER_ERROR, "improve_store"),
    }
}

/// Whether decisions made now may be collected (read before the decision runs).
pub(crate) async fn collecting(st: &AppState) -> bool {
    st.settings.read().await.improve_stats
}

/// Keep `records` if the setting is still on, checked under the settings lock so that a
/// switch to off (which deletes the queue) cannot come in between. Never fails a decision.
pub(crate) async fn collect(st: &AppState, records: Vec<platform::improve::Record>) {
    if records.is_empty() {
        return;
    }
    let settings = st.settings.clone().read_owned().await;
    let dir = st.improve_dir();
    let _ = tokio::task::spawn_blocking(move || {
        if settings.improve_stats
            && let Err(e) = platform::improve::append(&dir, &records, platform::improve::now())
        {
            eprintln!("improve: not kept: {:?}", e.kind());
        }
    })
    .await;
}

/// Every hour: send the queue when it is due (at most weekly) and a receiver is configured.
/// With no receiver (as shipped) this never starts.
pub fn spawn_sender(st: AppState) {
    let Some(url) = platform::improve::endpoint() else { return };
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
            let settings = st.settings.read().await;
            if !settings.improve_stats {
                continue;
            }
            drop(settings);
            let dir = st.improve_dir();
            let _ = tokio::task::spawn_blocking(move || {
                platform::improve::send_due(&dir, Some(url), &platform::http::Client::system(), platform::improve::now())
            })
            .await;
        }
    });
}
