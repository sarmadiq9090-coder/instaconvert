//! Files handed to the app from outside (command line, Explorer menu,
//! "Open with", a second launch through the instance pipe), and the event
//! stream the UI listens to.
//!
//! - `GET  /inbox`                 files waiting (the UI shows them on load)
//! - `POST /inbox/{id}/convert?mode=fast|accurate[&job=]`  read the file and convert it (worker)
//! - `DELETE /inbox/{id}`          drop it
//! - `GET  /events`                `text/event-stream`, one JSON object per event:
//!   `{"type":"inbox","items":[InboxItem…],"rejected":[{name,reason}]}`,
//!   `{"type":"update",…}`, `{"type":"model","id",…}`, `{"type":"focus"}`.
//!   Read it with `fetch()` (it needs the token header, so not `EventSource`).

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{delete, get, post},
};
use linkme::distributed_slice;
use serde::Deserialize;
use serde_json::json;

use super::docs::{convert_and_store, err};
use crate::{AppState, ROUTES};

#[distributed_slice(ROUTES)]
static R: fn() -> Router<AppState> = router;

fn router() -> Router<AppState> {
    Router::new()
        .route("/inbox", get(list))
        .route("/inbox/{id}/convert", post(convert))
        .route("/inbox/{id}", delete(drop_item))
        .route("/events", get(events))
}

async fn list(State(st): State<AppState>) -> Json<serde_json::Value> {
    Json(json!({ "items": st.inbox.list() }))
}

#[derive(Deserialize)]
struct ConvertQ {
    mode: Option<String>,
    job: Option<String>,
}

async fn convert(State(st): State<AppState>, Path(id): Path<String>, Query(q): Query<ConvertQ>) -> Response {
    let Some(item) = st.inbox.take(&id) else { return err(StatusCode::NOT_FOUND, "no such item") };
    // Re-check: the file may have changed since it was queued.
    let (ok, _) = platform::queue::sanitize(&[item.path.display().to_string()], None);
    let Some(a) = ok.into_iter().find(|a| a.kind == platform::queue::Kind::File) else {
        return err(StatusCode::NOT_FOUND, "the file is no longer there");
    };
    let path = a.path.clone();
    let bytes = match tokio::task::spawn_blocking(move || std::fs::read(path)).await {
        Ok(Ok(b)) if !b.is_empty() => b,
        _ => return err(StatusCode::NOT_FOUND, "cannot read the file"),
    };
    let job = super::docs::job_id(q.job.as_deref());
    match convert_and_store(&st, bytes, Some(&item.name), q.mode.as_deref(), None, &job, None).await {
        Ok((doc_id, doc)) => Json(json!({ "id": doc_id, "doc": doc, "inbox": item.id, "batch": item.batch, "job": job })).into_response(),
        Err((status, code)) => err(status, &code),
    }
}

async fn drop_item(State(st): State<AppState>, Path(id): Path<String>) -> StatusCode {
    if st.inbox.take(&id).is_some() { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND }
}

async fn events(State(st): State<AppState>) -> Sse<impl futures_util::Stream<Item = Result<Event, std::convert::Infallible>>> {
    let rx = st.events.subscribe();
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(v) => return Some((Ok(Event::default().data(v.to_string())), rx)),
                // A slow reader skipped some events: say so, the UI re-reads state.
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => return Some((Ok(Event::default().data(r#"{"type":"lagged"}"#)), rx)),
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}
