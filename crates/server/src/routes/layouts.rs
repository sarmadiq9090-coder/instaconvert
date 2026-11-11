//! Layouts learned on this PC from documents the user reviewed (`check_templates::learned`).
//!
//! Behind the `learn_layouts` setting, on by default (owner, 2026-11-10): while off, every route here answers
//! without touching the learned-layouts folder, and mutating ones refuse with `learn_off`.
//! Learning happens only on the user's request and only from a document with no open flag.
//! Nothing here writes to a document: a learned layout gives hints and can raise flags in
//! the templates check, and it never changes a value or clears a flag.

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use check_templates::learned::{Store, StoreError};
use linkme::distributed_slice;
use serde_json::{Value, json};

use crate::routes::docs::{entry, err};
use crate::{AppState, ROUTES};

#[distributed_slice(ROUTES)]
static R: fn() -> Router<AppState> = router;

fn router() -> Router<AppState> {
    Router::new()
        .route("/layouts", get(list).delete(forget_all))
        .route("/layouts/{id}", delete(forget))
        .route("/docs/{id}/learn-layout", post(learn))
        .route("/docs/{id}/layout-hints", get(hints))
}

fn off() -> Response {
    err(StatusCode::CONFLICT, "learn_off")
}

fn store(st: &AppState) -> Result<Store, Response> {
    Store::open(st.templates_dir()).map_err(|e| {
        eprintln!("learned layouts folder: {e:?}");
        err(StatusCode::INTERNAL_SERVER_ERROR, "layout_store")
    })
}

/// `{enabled, items: [Template]}`.
async fn list(State(st): State<AppState>) -> Response {
    let settings = st.settings.read().await;
    if !settings.learn_layouts {
        return Json(json!({ "enabled": false, "items": [] })).into_response();
    }
    match store(&st) {
        Ok(s) => Json(json!({ "enabled": true, "items": s.list() })).into_response(),
        Err(r) => r,
    }
}

/// Learn the layout of a reviewed document, on the user's request. Answers
/// `{learned: [Template], refused: n}` (`refused`: layouts the store would not keep).
/// Refused with `learn_off` while the setting is off, `open_flags` (+ `open`) until every
/// flag is decided. The settings lock is exclusive here so that a switch to off or another
/// learning cannot interleave with the read-merge-write of a layout file.
async fn learn(State(st): State<AppState>, Path(id): Path<String>) -> Response {
    let settings = st.settings.write().await;
    if !settings.learn_layouts {
        return off();
    }
    let Some(e) = entry(&st, &id).await else { return err(StatusCode::NOT_FOUND, "no such document") };
    let e = e.read().await;
    let open = e.doc.flags.iter().filter(|f| f.is_open()).count();
    if open > 0 {
        return (StatusCode::CONFLICT, Json(json!({ "error": "open_flags", "open": open }))).into_response();
    }
    let s = match store(&st) {
        Ok(s) => s,
        Err(r) => return r,
    };
    let (mut learned, mut refused) = (Vec::new(), 0u32);
    for t in check_templates::learned::learn(&e.doc) {
        match s.save(t) {
            Ok(t) => learned.push(t),
            Err(StoreError::NotATemplate(_)) => refused += 1,
            Err(x) => {
                eprintln!("learned layout not saved: {x:?}");
                return err(StatusCode::INTERNAL_SERVER_ERROR, "layout_store");
            }
        }
    }
    st.sync_learned(settings.learn_layouts);
    Json(json!({ "learned": learned, "refused": refused })).into_response()
}

/// Reading hints for a document's tables: `{enabled, tables: [{table, template, source:
/// learned|bundled, dir, date_order, currency, roles: [{header, role}], confusables: [{role,
/// pair, count}]}]}`. For showing only: nothing is applied to the document.
async fn hints(State(st): State<AppState>, Path(id): Path<String>) -> Response {
    let settings = st.settings.read().await;
    if !settings.learn_layouts {
        return Json(json!({ "enabled": false, "tables": [] })).into_response();
    }
    let Some(e) = entry(&st, &id).await else { return err(StatusCode::NOT_FOUND, "no such document") };
    let e = e.read().await;
    let tables: Vec<Value> = e
        .doc
        .tables
        .iter()
        .filter_map(|t| {
            let h = check_templates::hints(t)?;
            let bundled = check_templates::bundled().iter().any(|b| b.id == h.template);
            Some(json!({
                "table": t.id,
                "template": h.template,
                "source": if bundled { "bundled" } else { "learned" },
                "dir": h.dir,
                "date_order": h.date_order,
                "currency": h.currency,
                "roles": h.roles.iter().map(|(header, role)| json!({ "header": header, "role": role })).collect::<Vec<_>>(),
                "confusables": h.confusables.iter().map(|(role, pair, count)| json!({ "role": role, "pair": pair, "count": count })).collect::<Vec<_>>(),
            }))
        })
        .collect();
    Json(json!({ "enabled": true, "tables": tables })).into_response()
}

/// Forget one layout. Open documents keep every flag they have.
async fn forget(State(st): State<AppState>, Path(id): Path<String>) -> Response {
    let settings = st.settings.write().await;
    if !settings.learn_layouts {
        return off();
    }
    let s = match store(&st) {
        Ok(s) => s,
        Err(r) => return r,
    };
    let done = s.delete(&id);
    st.sync_learned(settings.learn_layouts);
    match done {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(_) => err(StatusCode::NOT_FOUND, "no such layout"),
    }
}

/// Forget every layout: `{forgot: n}`. Open documents keep every flag they have.
async fn forget_all(State(st): State<AppState>) -> Response {
    let settings = st.settings.write().await;
    if !settings.learn_layouts {
        return off();
    }
    let s = match store(&st) {
        Ok(s) => s,
        Err(r) => return r,
    };
    let done = s.reset();
    st.sync_learned(settings.learn_layouts);
    match done {
        Ok(n) => Json(json!({ "forgot": n })).into_response(),
        Err(x) => {
            eprintln!("learned layouts not reset: {x:?}");
            err(StatusCode::INTERNAL_SERVER_ERROR, "layout_store")
        }
    }
}
