//! Converting a file, reading the result, deciding flags and exporting.

use std::sync::Arc;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use linkme::distributed_slice;
use model::{Decision, Document, ExportOpts, Lang, Mode};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::RwLock;

use crate::state::Entry;
use crate::{AppState, ROUTES};

#[distributed_slice(ROUTES)]
static R: fn() -> Router<AppState> = router;

fn router() -> Router<AppState> {
    Router::new()
        .route("/convert", post(convert))
        .route("/docs/{id}", get(doc))
        .route("/docs/{id}/page/{n}", get(page))
        .route("/docs/{id}/crop/{page}/{x}/{y}/{w}/{h}", get(crop))
        .route("/docs/{id}/decide", post(decide))
        .route("/docs/{id}/accept-all", post(accept_all))
        .route("/docs/{id}/export/{fmt}", get(export))
        .route("/docs/{id}/save/{fmt}", post(save))
}

pub fn err(code: StatusCode, e: &str) -> Response {
    (code, Json(json!({ "error": e }))).into_response()
}

#[derive(Deserialize)]
struct ConvertQ {
    name: Option<String>,
    mode: Option<String>,
}

fn file_name_only(n: &str) -> String {
    n.rsplit(['/', '\\']).next().unwrap_or("").chars().filter(|c| !c.is_control()).take(200).collect()
}

async fn convert(State(st): State<AppState>, Query(q): Query<ConvertQ>, headers: HeaderMap, body: Bytes) -> Response {
    if body.is_empty() {
        return err(StatusCode::BAD_REQUEST, "empty");
    }
    let mode = match q.mode.as_deref() {
        Some("accurate") => Mode::Accurate,
        _ => Mode::Fast,
    };
    // The password travels in a header, goes to the worker's stdin, and is dropped.
    let password = headers.get("x-ic-password").and_then(|v| v.to_str().ok()).map(String::from).filter(|s| !s.is_empty());
    let req = worker::Request { name: q.name.as_deref().map(file_name_only), mode, password };
    let (exe, lib) = (st.worker_exe.clone(), st.lib_dir.clone());
    let res = tokio::task::spawn_blocking(move || match exe {
        Some(exe) => worker::convert_in_child(&exe, &body, &req),
        None => worker::convert_bytes(&body, &req, &lib),
    })
    .await;
    let out = match res {
        Ok(Ok(o)) => o,
        Ok(Err((code, _detail))) => return err(StatusCode::UNPROCESSABLE_ENTITY, &code),
        Err(_) => return err(StatusCode::INTERNAL_SERVER_ERROR, "internal"),
    };
    let id = out.doc.source.sha256[..16].to_string() + &format!("{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) % 0xffff);
    crate::routes::history::record(&st, &id, &out.doc).await;
    let doc = out.doc.clone();
    st.docs.lock().await.insert(id.clone(), Arc::new(RwLock::new(Entry::new(out.doc, out.pages))));
    Json(json!({ "id": id, "doc": doc })).into_response()
}

async fn entry(st: &AppState, id: &str) -> Option<Arc<RwLock<Entry>>> {
    st.docs.lock().await.get(id).cloned()
}

async fn doc(State(st): State<AppState>, Path(id): Path<String>) -> Response {
    match entry(&st, &id).await {
        Some(e) => Json(e.read().await.doc.clone()).into_response(),
        None => err(StatusCode::NOT_FOUND, "no such document"),
    }
}

fn png(bytes: Vec<u8>) -> Response {
    ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "private, max-age=3600")], bytes).into_response()
}

async fn page(State(st): State<AppState>, Path((id, n)): Path<(String, String)>) -> Response {
    let n: u32 = n.trim_end_matches(".png").parse().unwrap_or(u32::MAX);
    let Some(e) = entry(&st, &id).await else { return err(StatusCode::NOT_FOUND, "no such document") };
    let e = e.read().await;
    match e.pages.get(n as usize) {
        Some(p) => png(p.clone()),
        None => err(StatusCode::NOT_FOUND, "no such page"),
    }
}

async fn crop(State(st): State<AppState>, Path((id, page, x, y, w, h)): Path<(String, u32, u32, u32, u32, u32)>) -> Response {
    use model::Images;
    let Some(e) = entry(&st, &id).await else { return err(StatusCode::NOT_FOUND, "no such document") };
    let e = e.read().await;
    match e.crop_png(&model::CropRef { page, bbox: [x, y, w.min(4000), h.min(4000)], sha256: None }) {
        Some(p) => png(p),
        None => err(StatusCode::NOT_FOUND, "no such crop"),
    }
}

#[derive(Deserialize)]
struct DecideReq {
    flag: String,
    /// accept | keep | edit | reopen
    action: String,
    #[serde(default)]
    raw: Option<String>,
}

/// Apply one decision and re-run every check.
fn apply(doc: &mut Document, r: &DecideReq) -> Result<(), &'static str> {
    let d = match r.action.as_str() {
        "accept" => Decision::Accept,
        "keep" => Decision::Keep,
        "reopen" => Decision::Reopen,
        "edit" => {
            let raw = r.raw.clone().unwrap_or_default();
            let f = doc.flags.iter().find(|f| f.id == r.flag).ok_or("no such flag")?;
            let cref = f.cell_ref().ok_or("not a cell")?;
            let t = doc.table(&cref.table).ok_or("no such table")?;
            let col = t.columns.iter().find(|c| c.key == cref.col).ok_or("no such column")?;
            let value = pipeline::parse_value(col.role, &raw, col.cur.as_deref(), true).ok_or("unparsed")?;
            Decision::Edit { raw, value }
        }
        _ => return Err("bad action"),
    };
    model::apply_decision(doc, &r.flag, d).map_err(|e| match e {
        model::DecisionError::NoSuchFlag => "no such flag",
        model::DecisionError::NoSuggestion => "no suggestion",
        model::DecisionError::NotACell => "not a cell",
        model::DecisionError::NoSuchCell => "no such cell",
    })?;
    pipeline::revalidate(doc);
    Ok(())
}

async fn decide(State(st): State<AppState>, Path(id): Path<String>, Json(r): Json<DecideReq>) -> Response {
    let Some(e) = entry(&st, &id).await else { return err(StatusCode::NOT_FOUND, "no such document") };
    let mut e = e.write().await;
    match apply(&mut e.doc, &r) {
        Ok(()) => Json(e.doc.clone()).into_response(),
        Err(m) => err(StatusCode::BAD_REQUEST, m),
    }
}

#[derive(Deserialize)]
struct AcceptAll {
    check: String,
    reason: String,
}

/// Ctrl+Shift+Enter: accept every open suggestion of one rule (the UI confirms the count first).
async fn accept_all(State(st): State<AppState>, Path(id): Path<String>, Json(r): Json<AcceptAll>) -> Response {
    let Some(e) = entry(&st, &id).await else { return err(StatusCode::NOT_FOUND, "no such document") };
    let mut e = e.write().await;
    let ids: Vec<String> = e.doc.flags.iter().filter(|f| f.is_open() && f.check == r.check && f.reason == r.reason && f.suggestion.is_some()).map(|f| f.id.clone()).collect();
    for id in &ids {
        let _ = model::apply_decision(&mut e.doc, id, Decision::Accept);
    }
    pipeline::revalidate(&mut e.doc);
    Json(json!({ "accepted": ids.len(), "doc": e.doc })).into_response()
}

#[derive(Deserialize)]
struct ExportQ {
    review: Option<bool>,
    lang: Option<String>,
}

async fn render(st: &AppState, id: &str, fmt: &str, q: &ExportQ) -> Result<(Vec<u8>, String, &'static str), Response> {
    let ex = model::exporter(fmt).ok_or_else(|| err(StatusCode::NOT_FOUND, "no such format"))?;
    let e = entry(st, id).await.ok_or_else(|| err(StatusCode::NOT_FOUND, "no such document"))?;
    let lang = match q.lang.as_deref() {
        Some(l) => Lang::parse(l),
        None => Lang::parse(st.ui_lang().await),
    };
    let review = q.review.unwrap_or(st.settings.read().await.review);
    let e2 = e.clone();
    let res = tokio::task::spawn_blocking(move || {
        let e = e2.blocking_read();
        let mut out = Vec::new();
        ex.export(&e.doc, &ExportOpts { lang, review, images: Some(&*e) }, &mut out).map(|_| (out, e.doc.source.name.clone()))
    })
    .await
    .map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "internal"))?
    .map_err(|m| err(StatusCode::INTERNAL_SERVER_ERROR, &m))?;
    let stem = res.1.as_deref().map(|n| n.rsplit_once('.').map_or(n, |x| x.0).to_string()).unwrap_or_else(|| "document".into());
    Ok((res.0, format!("{stem}.{}", ex.ext()), ex.mime()))
}

async fn export(State(st): State<AppState>, Path((id, fmt)): Path<(String, String)>, Query(q): Query<ExportQ>) -> Response {
    match render(&st, &id, &fmt, &q).await {
        Ok((bytes, name, mime)) => {
            let disp = format!("attachment; filename*=UTF-8''{}", pct(&name));
            ([(header::CONTENT_TYPE, mime.to_string()), (header::CONTENT_DISPOSITION, disp)], bytes).into_response()
        }
        Err(r) => r,
    }
}

fn pct(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Save into Documents\InstaConvert (never overwrites: adds " (2)", " (3)"…).
async fn save(State(st): State<AppState>, Path((id, fmt)): Path<(String, String)>, Query(q): Query<ExportQ>) -> Response {
    let (bytes, name, _) = match render(&st, &id, &fmt, &q).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let dir = st.paths.exports.clone();
    if std::fs::create_dir_all(&dir).is_err() {
        return err(StatusCode::INTERNAL_SERVER_ERROR, "cannot create the folder");
    }
    let (stem, ext) = name.rsplit_once('.').unwrap_or((&name, ""));
    let mut path = dir.join(&name);
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem} ({n}).{ext}"));
        n += 1;
    }
    match std::fs::write(&path, bytes) {
        Ok(()) => Json(json!({ "path": path.display().to_string(), "folder": dir.display().to_string() })).into_response(),
        Err(_) => err(StatusCode::INTERNAL_SERVER_ERROR, "cannot write the file"),
    }
}
