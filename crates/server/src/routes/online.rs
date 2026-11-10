//! Online reading with the user's own key, off by default.
//!
//! Nothing leaves unless all of these hold: the setting is on, the user chose online for this
//! document, and they confirmed what will be sent and where (`plan`, then `send` with that plan,
//! used once). Requests go straight from this process to the provider, carrying page images the
//! worker already produced and nothing else; the file name, the document and the local reading
//! stay here. Answers go through `online::answer`, then join the document as one more reader,
//! and every check runs again.

use std::sync::Arc;
use std::time::Duration;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use linkme::distributed_slice;
use model::{Document, Images, Privacy};
use online::{OnlineError, OnlineReader, PageImage, PageReading, ReadCtx, UserCfg};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::RwLock;

use crate::routes::docs::{JobGuard, entry, on_blocking, recheck};
use crate::state::{Entry, OnlinePlan};
use crate::{AppState, ROUTES};

#[distributed_slice(ROUTES)]
static R: fn() -> Router<AppState> = router;

fn router() -> Router<AppState> {
    Router::new()
        .route("/online/status", get(status))
        .route("/online/key/{provider}", put(set_key).delete(delete_key))
        .route("/docs/{id}/online/state", get(doc_state))
        .route("/docs/{id}/online/plan", post(plan))
        .route("/docs/{id}/online/send", post(send))
        .route("/docs/{id}/online/handoff/start", post(handoff_start))
        .route("/docs/{id}/online/handoff/{page}", post(handoff_answer))
}

/// A confirmation lives this long: what it showed may no longer be true later.
const PLAN_LIFE: Duration = Duration::from_secs(15 * 60);

fn status_of(e: OnlineError) -> StatusCode {
    use OnlineError::*;
    match e {
        Off | NoKey | NoEndpoint | KeyStore | Consent | AckNeeded | OtherProvider | Already => StatusCode::CONFLICT,
        BadKey | BadEndpoint | UnknownProvider => StatusCode::BAD_REQUEST,
        Cancelled => StatusCode::OK,
        _ => StatusCode::BAD_GATEWAY,
    }
}

fn message(e: OnlineError) -> Value {
    let (ar, en) = e.texts();
    json!({ "ar": ar, "en": en })
}

fn fail(e: OnlineError) -> Response {
    (status_of(e), Json(json!({ "error": e.code(), "message": message(e) }))).into_response()
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({ "error": "no such document" }))).into_response()
}

/// Our own parsing of a request body: a framework error would quote what it could not read,
/// and that may be a key.
fn body_json<T: serde::de::DeserializeOwned>(b: &[u8]) -> Result<T, Response> {
    serde_json::from_slice(b).map_err(|_| (StatusCode::BAD_REQUEST, Json(json!({ "error": "bad_request" }))).into_response())
}

fn privacy_name(p: Privacy) -> &'static str {
    match p {
        Privacy::Local => "local",
        Privacy::Private => "private",
        Privacy::Public => "public",
        Privacy::Depends => "depends",
    }
}

async fn user_cfg(st: &AppState) -> UserCfg {
    let s = st.settings.read().await;
    UserCfg { azure_endpoint: s.azure_endpoint.clone(), gemini_model: s.gemini_model.clone() }
}

/// Where this provider's requests go.
fn base_of(st: &AppState, r: &dyn OnlineReader, cfg: &UserCfg) -> Result<String, OnlineError> {
    match st.online.base_override.get(r.id()) {
        Some(b) => Ok(b.clone()),
        None => r.base_url(cfg),
    }
}

/// `GET /online/status`: never a key, only whether one is saved.
async fn status(State(st): State<AppState>) -> Json<Value> {
    Json(status_json(&st).await)
}

async fn status_json(st: &AppState) -> Value {
    let cfg = user_cfg(st).await;
    let enabled = st.settings.read().await.online_enabled;
    let providers: Vec<Value> = online::readers()
        .iter()
        .map(|r| {
            let base = r.sends_from_app().then(|| base_of(st, *r, &cfg)).transpose();
            let has_key = r.sends_from_app() && st.online.keys.has(r.id());
            let ready = !r.sends_from_app() || (has_key && matches!(base, Ok(Some(_))));
            json!({
                "id": r.id(),
                "label": r.label(),
                "privacy": privacy_name(r.privacy()),
                "needs_key": r.sends_from_app(),
                "has_key": has_key,
                "host": base.ok().flatten().as_deref().map(online::host_of),
                "ready": ready,
            })
        })
        .collect();
    json!({ "enabled": enabled, "providers": providers, "azure_endpoint": cfg.azure_endpoint, "gemini_model": cfg.gemini_model })
}

#[derive(Deserialize)]
struct KeyReq {
    key: String,
    #[serde(default)]
    endpoint: Option<String>,
}

/// `PUT /online/key/{provider}` `{key, endpoint?}`: saved under DPAPI. Off: refused.
async fn set_key(State(st): State<AppState>, Path(provider): Path<String>, body: Bytes) -> Response {
    if !st.settings.read().await.online_enabled {
        return fail(OnlineError::Off);
    }
    let Some(r) = online::reader(&provider).filter(|r| r.sends_from_app()) else { return fail(OnlineError::UnknownProvider) };
    let req: KeyReq = match body_json(&body) {
        Ok(x) => x,
        Err(resp) => return resp,
    };
    let Some(key) = online::clean_key(&req.key) else { return fail(OnlineError::BadKey) };
    if let Some(e) = &req.endpoint {
        let Some(clean) = online::clean_azure_endpoint(e) else { return fail(OnlineError::BadEndpoint) };
        let mut s = st.settings.write().await;
        s.azure_endpoint = clean;
        if s.save(&st.paths.settings).is_err() {
            return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "internal" }))).into_response();
        }
    }
    if let Err(e) = st.online.keys.set(r.id(), &key) {
        return fail(e.into());
    }
    Json(status_json(&st).await).into_response()
}

/// `DELETE /online/key/{provider}`: works with the setting off too.
async fn delete_key(State(st): State<AppState>, Path(provider): Path<String>) -> Response {
    let Some(r) = online::reader(&provider).filter(|r| r.sends_from_app()) else { return fail(OnlineError::UnknownProvider) };
    if let Err(e) = st.online.keys.delete(r.id()) {
        return fail(e.into());
    }
    Json(status_json(&st).await).into_response()
}

fn random_id() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("OS random numbers");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `GET /docs/{id}/online/state`: `held`: nothing has read this document yet, so no export.
async fn doc_state(State(st): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(e) = entry(&st, &id).await else { return not_found() };
    let held = e.read().await.held_for_online;
    Json(json!({ "held": held })).into_response()
}

/// A second provider would hide where the first one's copy went.
fn may_read(doc: &Document, provider: &str) -> Result<(), OnlineError> {
    if doc.provider.as_deref().is_some_and(|p| p != provider) {
        return Err(OnlineError::OtherProvider);
    }
    if doc.mode == model::Mode::Online && provider != "chat" {
        return Err(OnlineError::Already);
    }
    Ok(())
}

#[derive(Deserialize)]
struct PlanReq {
    provider: String,
}

/// `POST /docs/{id}/online/plan` `{provider}`: what would be sent and where, for the user to
/// confirm. Sends nothing.
async fn plan(State(st): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    if !st.settings.read().await.online_enabled {
        return fail(OnlineError::Off);
    }
    let req: PlanReq = match body_json(&body) {
        Ok(x) => x,
        Err(resp) => return resp,
    };
    let Some(r) = online::reader(&req.provider).filter(|r| r.sends_from_app()) else { return fail(OnlineError::UnknownProvider) };
    let Some(e) = entry(&st, &id).await else { return not_found() };
    let cfg = user_cfg(&st).await;
    let base = match base_of(&st, r, &cfg) {
        Ok(b) => b,
        Err(x) => return fail(x),
    };
    if !st.online.keys.has(r.id()) {
        return fail(OnlineError::NoKey);
    }
    let e = e.read().await;
    if let Err(x) = may_read(&e.doc, r.id()) {
        return fail(x);
    }
    if e.pages.iter().any(|p| p.len() > online::MAX_PAGE_BYTES) {
        return fail(OnlineError::PageTooBig);
    }
    let bytes: usize = e.pages.iter().map(Vec::len).sum();
    let pages = e.pages.len();
    drop(e);
    let plan = random_id();
    if let Ok(mut m) = st.online.plans.lock() {
        m.retain(|_, p| p.made.elapsed() < PLAN_LIFE);
        m.insert(plan.clone(), OnlinePlan { doc: id, provider: r.id(), base: base.clone(), made: std::time::Instant::now() });
    }
    Json(json!({
        "plan": plan,
        "provider": r.id(),
        "label": r.label(),
        "host": online::host_of(&base),
        "pages": pages,
        "bytes": bytes,
        "privacy": privacy_name(r.privacy()),
    }))
    .into_response()
}

#[derive(Deserialize)]
struct SendReq {
    plan: String,
    #[serde(default)]
    confirm: bool,
    /// Required for a provider labelled not private.
    #[serde(default)]
    ack_not_private: bool,
}

/// `POST /docs/{id}/online/send` `{plan, confirm: true, ack_not_private?}`: one JSON per line,
/// `{ev:"start",job,pages}`, `{ev:"page",i}`…, then `{ev:"done",doc,provider_kept}` or
/// `{ev:"error",error,message:{ar,en}}`. With an error the document keeps its local reading.
async fn send(State(st): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let req: SendReq = match body_json(&body) {
        Ok(x) => x,
        Err(resp) => return resp,
    };
    if !st.settings.read().await.online_enabled {
        return fail(OnlineError::Off);
    }
    if !req.confirm {
        return fail(OnlineError::Consent);
    }
    // Used once, for this document only, within its life.
    let found = st.online.plans.lock().ok().and_then(|mut m| {
        if m.get(&req.plan).is_some_and(|p| p.doc == id && p.made.elapsed() < PLAN_LIFE) { m.remove(&req.plan) } else { None }
    });
    let Some(plan) = found else { return fail(OnlineError::Consent) };
    let Some(r) = online::reader(plan.provider) else { return fail(OnlineError::UnknownProvider) };
    if r.privacy() == Privacy::Public && !req.ack_not_private {
        return fail(OnlineError::AckNeeded);
    }
    let Some(e) = entry(&st, &id).await else { return not_found() };
    let cfg = user_cfg(&st).await;
    // The address must still be the one the user saw.
    match base_of(&st, r, &cfg) {
        Ok(b) if b == plan.base => {}
        _ => return fail(OnlineError::Consent),
    }
    if let Err(x) = may_read(&e.read().await.doc, r.id()) {
        return fail(x);
    }
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    tokio::spawn(async move {
        let guard = JobGuard::new(&st);
        let (job, cancel) = (guard.id.clone(), guard.cancel.clone());
        let (st2, tx2) = (st.clone(), tx.clone());
        let doc_id = id.clone();
        let work = tokio::task::spawn_blocking(move || run_send(&st2, r, &e, &plan.base, &cfg, &job, &cancel, &tx2));
        let res = tokio::select! {
            x = work => x,
            // The client went away: dropping the guard cancels the run before its next request.
            _ = tx.closed() => return,
        };
        guard.finish();
        let _ = tx.send(match res {
            Ok(Ok((doc, kept, was_held))) => {
                if was_held {
                    crate::routes::history::record(&st, &doc_id, &doc).await;
                }
                json!({ "ev": "done", "doc": doc, "provider_kept": kept })
            }
            Ok(Err(x)) => json!({ "ev": "error", "error": x.code(), "message": message(x) }),
            Err(_) => json!({ "ev": "error", "error": "internal" }),
        });
    });
    let lines = futures_util::stream::unfold(rx, |mut rx| async move {
        let v = rx.recv().await?;
        let mut line = v.to_string();
        line.push('\n');
        Some((Ok::<_, std::convert::Infallible>(Bytes::from(line)), rx))
    });
    ([(header::CONTENT_TYPE, "application/x-ndjson"), (header::CACHE_CONTROL, "no-store")], axum::body::Body::from_stream(lines)).into_response()
}

/// Every page, one request at a time. The reading is merged only when all pages answered.
fn run_send(
    st: &AppState,
    r: &'static dyn OnlineReader,
    e: &Arc<RwLock<Entry>>,
    base: &str,
    cfg: &UserCfg,
    job: &str,
    cancel: &worker::Cancel,
    tx: &tokio::sync::mpsc::UnboundedSender<Value>,
) -> Result<(Document, bool, bool), OnlineError> {
    let key = st.online.keys.get(r.id())?.ok_or(OnlineError::NoKey)?;
    let pages = e.blocking_read().doc.pages.len();
    let _ = tx.send(json!({ "ev": "start", "job": job, "pages": pages }));
    // Before the first byte leaves: from here on the document says where its images went.
    online::merge::mark_sent(&mut e.blocking_write().doc, r.id(), r.privacy());
    let cancelled = || cancel.is_cancelled();
    let no_wait = st.online.no_wait;
    let sleep = move |d: Duration| {
        if !no_wait {
            std::thread::sleep(d);
        }
    };
    let ctx = ReadCtx { http: st.online.http.as_ref(), key: &key, base, cfg, cancelled: &cancelled, sleep: &sleep };
    let mut readings: Vec<(u32, PageReading)> = Vec::with_capacity(pages);
    for n in 0..pages as u32 {
        // Switched off or cancelled while this runs: not one more page.
        if !st.settings.blocking_read().online_enabled {
            return Err(OnlineError::Off);
        }
        if cancelled() {
            return Err(OnlineError::Cancelled);
        }
        // Encoded here from the checked decoder's pixels, never the worker's own bytes.
        let (png, width, height) = {
            let g = e.blocking_read();
            let p = g.doc.pages.get(n as usize).ok_or(OnlineError::Provider)?;
            (g.page_png(n).ok_or(OnlineError::Provider)?, p.width, p.height)
        };
        if png.len() > online::MAX_PAGE_BYTES {
            return Err(OnlineError::PageTooBig);
        }
        let reading = r.read_page(&ctx, &PageImage { png: &png, width, height })?;
        readings.push((n, reading));
        let _ = tx.send(json!({ "ev": "page", "i": n }));
    }
    let kept = readings.iter().any(|(_, x)| x.provider_kept);
    let mut g = e.blocking_write();
    for (n, reading) in &readings {
        online::merge::apply_page(&mut g.doc, *n, r.reader_id(), reading);
    }
    online::merge::mark_read(&mut g.doc, r.reader_id());
    recheck(&mut g.doc);
    let was_held = std::mem::take(&mut g.held_for_online);
    Ok((g.doc.clone(), kept, was_held))
}

#[derive(Deserialize)]
struct HandoffStart {
    #[serde(default)]
    confirm: bool,
}

/// `POST /docs/{id}/online/handoff/start` `{confirm: true}`: the prompt to copy. The user now
/// takes page images out by hand, so the document says so from here on.
async fn handoff_start(State(st): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    if !st.settings.read().await.online_enabled {
        return fail(OnlineError::Off);
    }
    let req: HandoffStart = match body_json(&body) {
        Ok(x) => x,
        Err(resp) => return resp,
    };
    if !req.confirm {
        return fail(OnlineError::Consent);
    }
    let Some(r) = online::reader("chat") else { return fail(OnlineError::UnknownProvider) };
    let Some(e) = entry(&st, &id).await else { return not_found() };
    let mut e = e.write().await;
    if let Err(x) = may_read(&e.doc, r.id()) {
        return fail(x);
    }
    online::merge::mark_sent(&mut e.doc, r.id(), r.privacy());
    Json(json!({ "prompt": r.prompt().unwrap_or(""), "pages": e.doc.pages.len(), "doc": e.doc })).into_response()
}

#[derive(Deserialize)]
struct HandoffAnswer {
    answer: String,
}

/// `POST /docs/{id}/online/handoff/{page}` `{answer}`: the pasted text, as hostile as any answer.
async fn handoff_answer(State(st): State<AppState>, Path((id, page)): Path<(String, u32)>, body: Bytes) -> Response {
    if !st.settings.read().await.online_enabled {
        return fail(OnlineError::Off);
    }
    if body.len() > online::answer::MAX_JSON_ANSWER * 7 {
        return fail(OnlineError::TooBig);
    }
    let req: HandoffAnswer = match body_json(&body) {
        Ok(x) => x,
        Err(resp) => return resp,
    };
    let Some(r) = online::reader("chat") else { return fail(OnlineError::UnknownProvider) };
    let reading = match r.parse_pasted(&req.answer) {
        Ok(x) => x,
        Err(x) => return fail(x),
    };
    let Some(e) = entry(&st, &id).await else { return not_found() };
    // The re-check is CPU work: off the async threads, under the document's write lock.
    let res = on_blocking(e, move |e| {
        // Only after `start`: the user saw what this means.
        if e.doc.provider.as_deref() != Some(r.id()) {
            return Err(fail(OnlineError::Consent));
        }
        if !e.doc.pages.iter().any(|p| p.i == page) {
            return Err((StatusCode::NOT_FOUND, Json(json!({ "error": "no such page" }))).into_response());
        }
        online::merge::apply_page(&mut e.doc, page, r.reader_id(), &reading);
        online::merge::mark_read(&mut e.doc, r.reader_id());
        recheck(&mut e.doc);
        let was_held = std::mem::take(&mut e.held_for_online);
        Ok((e.doc.clone(), was_held))
    });
    let (doc, was_held) = match res.await {
        Ok(Ok(x)) => x,
        Ok(Err(resp)) | Err(resp) => return resp,
    };
    if was_held {
        crate::routes::history::record(&st, &id, &doc).await;
    }
    Json(json!({ "doc": doc })).into_response()
}
