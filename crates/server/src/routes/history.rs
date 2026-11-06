//! Local conversion history (file name, date, rows, state). One-click clear.
//! Stored only on this PC, in the data folder; off when the setting is off.

use axum::{Json, Router, extract::State, routing::get};
use linkme::distributed_slice;
use serde::{Deserialize, Serialize};

use crate::{AppState, ROUTES};

#[distributed_slice(ROUTES)]
static R: fn() -> Router<AppState> = router;

fn router() -> Router<AppState> {
    Router::new().route("/history", get(list).delete(clear))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub name: Option<String>,
    pub at: u64,
    pub rows: u32,
    pub open: u32,
    pub state: model::State,
    pub pages: u32,
}

fn file(st: &AppState) -> std::path::PathBuf {
    st.paths.history.join("index.json")
}

/// Items kept in the index.
const MAX_ITEMS: usize = 200;

fn load(st: &AppState) -> Vec<Item> {
    let mut v: Vec<Item> =
        platform::data::read_capped(&file(st), platform::data::MAX_HISTORY_FILE).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    v.truncate(MAX_ITEMS);
    v
}

pub async fn record(st: &AppState, id: &str, d: &model::Document) {
    if !st.settings.read().await.history {
        return;
    }
    let mut v = load(st);
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    v.insert(0, Item { id: id.into(), name: d.source.name.clone(), at, rows: d.summary.rows, open: d.summary.open, state: d.summary.state.clone(), pages: d.source.pages });
    v.truncate(MAX_ITEMS);
    let _ = std::fs::write(file(st), serde_json::to_vec(&v).unwrap_or_default());
}

async fn list(State(st): State<AppState>) -> Json<Vec<Item>> {
    Json(load(&st))
}

async fn clear(State(st): State<AppState>) -> Json<Vec<Item>> {
    let _ = std::fs::remove_file(file(&st));
    Json(vec![])
}
