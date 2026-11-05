//! Downloadable models (both builds). The catalogue comes from this
//! version's signed manifest; nothing is fetched until the user asks.
//!
//! - `GET    /models`              `{catalogue: bool, items: [Status…], jobs: {id: progress}}`
//! - `POST   /models/refresh`      fetch + verify the catalogue (`code`: `no_key`, `signature`, `network`)
//! - `POST   /models/{id}/download` start or resume; progress as `{"type":"model",id,state,done,total}` events
//! - `POST   /models/{id}/cancel`
//! - `DELETE /models/{id}`

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
};
use linkme::distributed_slice;
use serde_json::{Value, json};

use crate::{AppState, ROUTES};

#[distributed_slice(ROUTES)]
static R: fn() -> Router<AppState> = router;

fn router() -> Router<AppState> {
    Router::new()
        .route("/models", get(list))
        .route("/models/refresh", post(refresh))
        .route("/models/{id}/download", post(download))
        .route("/models/{id}/cancel", post(cancel))
        .route("/models/{id}", axum::routing::delete(remove))
}

fn catalogue(st: &AppState) -> Option<Vec<platform::signed::ModelEntry>> {
    st.jobs.catalogue.lock().ok()?.clone()
}

async fn list(State(st): State<AppState>) -> Json<Value> {
    let cat = catalogue(&st);
    let dir = st.paths.models.clone();
    let items = match &cat {
        Some(c) => {
            let c = c.clone();
            tokio::task::spawn_blocking(move || platform::models::status(&dir, &c)).await.unwrap_or_default()
        }
        None => vec![],
    };
    let jobs = st.jobs.models.lock().map(|m| m.clone()).unwrap_or_default();
    Json(json!({ "catalogue": cat.is_some(), "items": items, "jobs": jobs }))
}

async fn refresh(State(st): State<AppState>) -> (StatusCode, Json<Value>) {
    match tokio::task::spawn_blocking(|| platform::models::catalogue(&platform::fetch::Default)).await {
        Ok(Ok(c)) => {
            let n = c.len();
            *st.jobs.catalogue.lock().unwrap_or_else(|e| e.into_inner()) = Some(c);
            (StatusCode::OK, Json(json!({ "ok": true, "count": n })))
        }
        Ok(Err(e)) => {
            let code = match &e {
                platform::models::CatalogueError::Signed(platform::signed::Error::NoTrustedKey) => "no_key",
                platform::models::CatalogueError::Signed(_) => "signature",
                platform::models::CatalogueError::Fetch(_) => "network",
            };
            (StatusCode::BAD_GATEWAY, Json(json!({ "ok": false, "code": code, "error": e.to_string() })))
        }
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "ok": false, "code": "internal" }))),
    }
}

fn progress(st: &AppState, id: &str, v: Value) {
    if let Ok(mut m) = st.jobs.models.lock() {
        m.insert(id.to_string(), v.clone());
    }
    let mut ev = v;
    ev["type"] = json!("model");
    ev["id"] = json!(id);
    st.emit(ev);
}

async fn download(State(st): State<AppState>, Path(id): Path<String>) -> (StatusCode, Json<Value>) {
    let Some(entry) = catalogue(&st).and_then(|c| c.into_iter().find(|m| m.id == id)) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "no such model (refresh the catalogue first)" })));
    };
    let flag = Arc::new(AtomicBool::new(false));
    {
        let mut c = st.jobs.cancel.lock().unwrap_or_else(|e| e.into_inner());
        if c.contains_key(&id) {
            return (StatusCode::CONFLICT, Json(json!({ "error": "already downloading" })));
        }
        c.insert(id.clone(), flag.clone());
    }
    let st2 = st.clone();
    tokio::task::spawn_blocking(move || {
        let dir = st2.paths.models.clone();
        let mut last = 0u64;
        let r = platform::models::download(&platform::fetch::Default, &dir, &entry, &flag, &mut |done, total| {
            if done == total || done.saturating_sub(last) >= 1024 * 1024 {
                last = done;
                progress(&st2, &entry.id, json!({ "state": "downloading", "done": done, "total": total }));
            }
        });
        st2.jobs.cancel.lock().unwrap_or_else(|e| e.into_inner()).remove(&entry.id);
        match r {
            Ok(()) => progress(&st2, &entry.id, json!({ "state": "installed", "done": entry.size, "total": entry.size })),
            Err(platform::fetch::FetchError::Cancelled) => progress(&st2, &entry.id, json!({ "state": "paused" })),
            Err(e) => progress(&st2, &entry.id, json!({ "state": "error", "error": e.to_string() })),
        }
    });
    (StatusCode::ACCEPTED, Json(json!({ "ok": true })))
}

async fn cancel(State(st): State<AppState>, Path(id): Path<String>) -> StatusCode {
    match st.jobs.cancel.lock().unwrap_or_else(|e| e.into_inner()).get(&id) {
        Some(f) => {
            f.store(true, Ordering::Relaxed);
            StatusCode::NO_CONTENT
        }
        None => StatusCode::NOT_FOUND,
    }
}

async fn remove(State(st): State<AppState>, Path(id): Path<String>) -> StatusCode {
    let Some(entry) = catalogue(&st).and_then(|c| c.into_iter().find(|m| m.id == id)) else { return StatusCode::NOT_FOUND };
    match platform::models::remove(&st.paths.models, &entry) {
        Ok(()) => StatusCode::NO_CONTENT,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}
