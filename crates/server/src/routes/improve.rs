//! "Help improve" (`improve_stats`, off by default): what would be sent, and deleting it.
//! The decision routes count what a correction teaches through [`AppState::improve_ticket`]
//! and [`AppState::improve_keep`]; the weekly sender is [`spawn_sender`]. Parent process
//! only (`platform::improve`).

use std::sync::atomic::Ordering;

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get},
};
use linkme::distributed_slice;
use platform::improve::{Observation, Payload};
use serde_json::json;

use crate::routes::docs::err;
use crate::{AppState, ROUTES};

#[distributed_slice(ROUTES)]
static R: fn() -> Router<AppState> = router;

fn router() -> Router<AppState> {
    Router::new().route("/improve/preview", get(preview)).route("/improve/queue", delete(forget))
}

/// Exactly what the next send would post: `{enabled, endpoint, bytes, payload, waiting}`.
/// `payload` and `waiting` are `{schema, batch?, corrections: [..], confusions: [..]}`;
/// `batch` is there once the payload is sealed for sending, and `waiting` holds the counts
/// for the send after it. `endpoint`: whether a receiver is configured (none yet, so nothing
/// is ever sent). Off: `enabled: false`, `bytes: 0` and empty payloads.
async fn preview(State(st): State<AppState>) -> Response {
    let settings = st.settings.read().await;
    let endpoint = platform::improve::endpoint().is_some();
    if !settings.improve_stats {
        return Json(json!({ "enabled": false, "endpoint": endpoint, "bytes": 0, "payload": Payload::empty(), "waiting": Payload::empty() })).into_response();
    }
    let dir = st.improve_dir();
    match tokio::task::spawn_blocking(move || platform::improve::preview(&dir, platform::improve::now())).await {
        Ok((payload, bytes, waiting)) => Json(json!({ "enabled": true, "endpoint": endpoint, "bytes": bytes, "payload": payload, "waiting": waiting })).into_response(),
        Err(_) => err(StatusCode::INTERNAL_SERVER_ERROR, "internal"),
    }
}

/// Delete every kept count (works with the setting on or off): 204.
async fn forget(State(st): State<AppState>) -> Response {
    let _settings = st.settings.read().await;
    let dir = st.improve_dir();
    match tokio::task::spawn_blocking(move || platform::improve::clear(&dir)).await {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        _ => err(StatusCode::INTERNAL_SERVER_ERROR, "improve_store"),
    }
}

impl AppState {
    /// Taken before a decision runs: `Some(generation)` while `improve_stats` is on.
    pub async fn improve_ticket(&self) -> Option<u64> {
        let s = self.settings.read().await;
        s.improve_stats.then(|| self.improve_gen.load(Ordering::SeqCst))
    }

    /// Count `obs` if the setting is still on and was not switched off since `ticket` was
    /// taken (checked under the settings lock, which a switch to off holds while it deletes
    /// the counts and bumps the generation). Never fails a decision.
    pub async fn improve_keep(&self, ticket: Option<u64>, obs: Vec<Observation>) {
        if obs.is_empty() || ticket.is_none() {
            return;
        }
        let settings = self.settings.clone().read_owned().await;
        if !settings.improve_stats || ticket != Some(self.improve_gen.load(Ordering::SeqCst)) {
            return;
        }
        let dir = self.improve_dir();
        let _ = tokio::task::spawn_blocking(move || {
            let _held = settings;
            if let Err(e) = platform::improve::add(&dir, &obs, platform::improve::now()) {
                eprintln!("improve: not kept: {:?}", e.kind());
            }
        })
        .await;
    }
}

/// Every hour: send the counts when due (at most weekly) and a receiver is configured.
/// With no receiver (as shipped) this never starts.
pub fn spawn_sender(st: AppState) {
    let Some(url) = platform::improve::endpoint() else { return };
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
            if !st.settings.read().await.improve_stats {
                continue;
            }
            let dir = st.improve_dir();
            let _ = tokio::task::spawn_blocking(move || {
                platform::improve::send_due(&dir, Some(url), &platform::http::Client::system(), platform::improve::now())
            })
            .await;
        }
    });
}
