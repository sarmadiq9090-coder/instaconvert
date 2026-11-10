//! GET/PUT the user's settings (settings.json in the data folder).

use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
use linkme::distributed_slice;

use crate::{AppState, ROUTES, Settings};

#[distributed_slice(ROUTES)]
static R: fn() -> Router<AppState> = router;

fn router() -> Router<AppState> {
    Router::new().route("/settings", get(read).put(write))
}

async fn read(State(st): State<AppState>) -> Json<Settings> {
    Json(st.settings.read().await.clone())
}

async fn write(State(st): State<AppState>, Json(mut s): Json<Settings>) -> Result<Json<Settings>, StatusCode> {
    s.clean();
    // Under the lock: a learning in progress cannot outlive a switch to off.
    let mut cur = st.settings.write().await;
    s.save(&st.paths.settings).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let toggled = cur.learn_layouts != s.learn_layouts;
    let stats_off = cur.improve_stats && !s.improve_stats;
    *cur = s.clone();
    if toggled {
        st.sync_learned(s.learn_layouts);
    }
    if stats_off {
        // Unticked: what was kept goes at once, and nothing derived before now is ever kept
        // (the collector checks the setting and this generation under this lock).
        st.improve_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = st.improve_dir();
        tokio::task::spawn_blocking(move || platform::improve::clear(&dir))
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }
    Ok(Json(s))
}
