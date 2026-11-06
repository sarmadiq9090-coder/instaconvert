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
    let pick = |v: &str, ok: &[&str], d: &str| if ok.contains(&v) { v.to_string() } else { d.to_string() };
    s.lang = pick(&s.lang, &["auto", "ar", "en"], "auto");
    s.theme = pick(&s.theme, &["auto", "light", "dark"], "auto");
    s.mode = pick(&s.mode, &["fast", "accurate"], "fast");
    if model::exporter(&s.format).is_none() {
        s.format = "xlsx".into();
    }
    // The key goes where this points: only an address of the documented form is kept.
    s.azure_endpoint = online::clean_azure_endpoint(&s.azure_endpoint).unwrap_or_default();
    if !online::valid_model(&s.gemini_model) {
        s.gemini_model = online::DEFAULT_GEMINI_MODEL.into();
    }
    // Under the lock: a learning in progress cannot outlive a switch to off.
    let mut cur = st.settings.write().await;
    s.save(&st.paths.settings).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let toggled = cur.learn_layouts != s.learn_layouts;
    *cur = s.clone();
    if toggled {
        st.sync_learned(s.learn_layouts);
    }
    Ok(Json(s))
}
