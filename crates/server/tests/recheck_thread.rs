//! The re-check after a decision is CPU work: it runs on the blocking pool, never on the
//! async threads that serve every other request. A probe check records the thread the checks
//! run on; under a current-thread runtime every handler runs on the test's own thread.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use linkme::distributed_slice;
use model::Role;
use serde_json::{Value, json};
use tower::ServiceExt;

const PORT: u16 = 9;
const PROBE_NAME: &str = "recheck-thread-probe.pdf";

static SEEN: Mutex<Vec<ThreadId>> = Mutex::new(Vec::new());

struct Probe;
impl model::Check for Probe {
    fn id(&self) -> &'static str {
        "test_thread_probe"
    }
    fn reasons(&self) -> &'static [model::Reason] {
        &[]
    }
    fn run(&self, doc: &model::Document) -> Vec<model::Flag> {
        if doc.source.name.as_deref() == Some(PROBE_NAME) {
            SEEN.lock().unwrap().push(std::thread::current().id());
        }
        Vec::new()
    }
}

#[distributed_slice(model::CHECKS)]
static PROBE: &'static dyn model::Check = &Probe;

fn state() -> server::AppState {
    let root = std::env::temp_dir().join(format!("ic-recheck-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let p = platform::data::Paths {
        settings: root.join("settings.json"),
        history: root.join("history"),
        crash: root.join("crash"),
        webview: root.join("webview"),
        models: root.join("models"),
        exports: root.join("exports"),
        root: root.clone(),
    };
    for d in [&p.root, &p.history, &p.crash] {
        std::fs::create_dir_all(d).unwrap();
    }
    server::AppState::new(p, None, PathBuf::from("."))
}

async fn call(st: &server::AppState, uri: &str, body: Value) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("host", format!("127.0.0.1:{PORT}"))
        .header("x-ic-token", &st.token)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = server::app(st.clone(), PORT).oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test(flavor = "current_thread")]
async fn decisions_recheck_off_the_async_thread() {
    let st = state();
    let t = model::build::table("t0", model::Shape::TotalsOnly, &[("amount", Role::Amount)], &[&["10.00"]]);
    let mut d = model::build::doc(vec![t]);
    d.source.name = Some(PROBE_NAME.into());
    let row = d.tables[0].rows[0].id.clone();
    st.docs.lock().await.insert("doc1".into(), Arc::new(tokio::sync::RwLock::new(server::state::Entry::new(d, vec![]))));
    let me = std::thread::current().id();

    let (s, v) = call(&st, "/api/app/docs/doc1/user-edit", json!({ "target": format!("t0/{row}/amount"), "raw": "12.50" })).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let flag = v["flag"].as_str().unwrap().to_string();
    let (s, v) = call(&st, "/api/app/docs/doc1/decide", json!({ "flag": flag, "action": "reopen" })).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = call(&st, "/api/app/docs/doc1/accept-all", json!({ "check": "numbers", "reason": "none" })).await;
    assert_eq!(s, StatusCode::OK, "{v}");

    let seen = SEEN.lock().unwrap().clone();
    assert!(seen.len() >= 3, "every route re-ran the checks: {seen:?}");
    assert!(seen.iter().all(|t| *t != me), "a re-check ran on the async thread");
}
