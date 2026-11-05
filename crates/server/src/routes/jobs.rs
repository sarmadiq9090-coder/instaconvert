//! `POST /jobs/{id}/cancel`: stop a running conversion. The worker process is
//! killed (its Job object makes that clean); the conversion answers `cancelled`.

use axum::{
    Router,
    extract::{Path, State},
    http::StatusCode,
    routing::post,
};
use linkme::distributed_slice;

use crate::{AppState, ROUTES};

#[distributed_slice(ROUTES)]
static R: fn() -> Router<AppState> = router;

fn router() -> Router<AppState> {
    Router::new().route("/jobs/{id}/cancel", post(cancel))
}

async fn cancel(State(st): State<AppState>, Path(id): Path<String>) -> StatusCode {
    let c = st.jobs.convert.lock().unwrap_or_else(|e| e.into_inner()).get(&id).cloned();
    match c {
        Some(c) => {
            c.cancel();
            StatusCode::NO_CONTENT
        }
        None => StatusCode::NOT_FOUND,
    }
}
