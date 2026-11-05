//! Portable self-update (compiled only with the `updater` feature; the Store
//! build answers `enabled:false`). Nothing is fetched unless the user asks.
//!
//! - `GET  /update`          `{enabled, reason?, code?, version, state}`
//! - `POST /update/check`    looks for a newer signed release → `state`
//! - `POST /update/install`  downloads (resumable), verifies, swaps, restarts
//!
//! `state` (also sent as `{"type":"update",…}` events):
//! `{phase: idle|checking|up_to_date|available|downloading|restarting|error,
//!   version?, bytes?, done?, total?, code?, error?}`.
//! Error codes: `disabled`, `no_key` (signing not configured: fails closed),
//! `signature`, `network`, `io`.

use axum::{Json, Router, extract::State, routing::get};
use linkme::distributed_slice;
use serde_json::{Value, json};

use crate::{AppState, ROUTES};

#[distributed_slice(ROUTES)]
static R: fn() -> Router<AppState> = router;

fn router() -> Router<AppState> {
    Router::new().route("/update", get(status)).route("/update/check", axum::routing::post(check)).route("/update/install", axum::routing::post(install))
}

fn set(st: &AppState, v: Value) -> Value {
    if let Ok(mut s) = st.jobs.update.lock() {
        *s = v.clone();
    }
    let mut ev = v.clone();
    ev["type"] = json!("update");
    st.emit(ev);
    v
}

fn current(st: &AppState) -> Value {
    st.jobs.update.lock().map(|v| v.clone()).ok().filter(|v| !v.is_null()).unwrap_or_else(|| json!({ "phase": "idle" }))
}

#[cfg(feature = "updater")]
fn enabled() -> Result<(), platform::update::Error> {
    platform::update::enabled()
}

async fn status(State(st): State<AppState>) -> Json<Value> {
    #[cfg(feature = "updater")]
    let (enabled, code, reason) = match enabled() {
        Ok(()) => (true, Value::Null, Value::Null),
        Err(e) => (false, json!(e.code()), json!(e.to_string())),
    };
    #[cfg(not(feature = "updater"))]
    let (enabled, code, reason) = (false, json!("disabled"), json!("Store build: updates come from Microsoft Store"));
    Json(json!({ "enabled": enabled, "code": code, "reason": reason, "version": env!("CARGO_PKG_VERSION"), "store": platform::store::STORE_BUILD || platform::store::is_packaged(), "state": current(&st) }))
}

#[cfg(feature = "updater")]
fn fail(st: &AppState, e: &platform::update::Error) -> Value {
    set(st, json!({ "phase": "error", "code": e.code(), "error": e.to_string() }))
}

async fn check(State(st): State<AppState>) -> Json<Value> {
    #[cfg(feature = "updater")]
    {
        set(&st, json!({ "phase": "checking" }));
        let dir = st.lib_dir.clone();
        let r = tokio::task::spawn_blocking(move || platform::update::check(&platform::fetch::Default, &dir)).await;
        let v = match r {
            Ok(Ok(Some(a))) => {
                let v = json!({ "phase": "available", "version": a.version, "bytes": a.download_bytes, "files": a.changes.len() });
                *st.jobs.available.lock().unwrap_or_else(|e| e.into_inner()) = Some(a);
                set(&st, v)
            }
            Ok(Ok(None)) => set(&st, json!({ "phase": "up_to_date", "version": env!("CARGO_PKG_VERSION") })),
            Ok(Err(e)) => fail(&st, &e),
            Err(_) => set(&st, json!({ "phase": "error", "code": "internal" })),
        };
        Json(v)
    }
    #[cfg(not(feature = "updater"))]
    {
        let _ = &st;
        Json(set(&st, json!({ "phase": "error", "code": "disabled" })))
    }
}

async fn install(State(st): State<AppState>) -> Json<Value> {
    #[cfg(feature = "updater")]
    {
        let Some(a) = st.jobs.available.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
            return Json(set(&st, json!({ "phase": "error", "code": "not_checked" })));
        };
        let st2 = st.clone();
        let dir = st.lib_dir.clone();
        tokio::task::spawn_blocking(move || {
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let mut last = 0u64;
            // One install at a time (platform::update::install holds the install lock).
            let res = platform::update::install(&platform::fetch::Default, &dir, &a, &cancel, &mut |done, total| {
                if done == total || done.saturating_sub(last) >= 512 * 1024 {
                    last = done;
                    set(&st2, json!({ "phase": "downloading", "version": a.version, "done": done, "total": total }));
                }
            });
            match res {
                Ok(()) => {
                    set(&st2, json!({ "phase": "restarting", "version": a.version }));
                    let exe = dir.join(model::ids::EXE);
                    if let Err(e) = platform::update::relaunch(&exe, &[]) {
                        fail(&st2, &platform::update::Error::Io(e));
                        return;
                    }
                    crate::request_exit();
                }
                Err(e) => {
                    fail(&st2, &e);
                }
            }
        });
        Json(current(&st))
    }
    #[cfg(not(feature = "updater"))]
    Json(set(&st, json!({ "phase": "error", "code": "disabled" })))
}
