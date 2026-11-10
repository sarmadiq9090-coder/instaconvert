//! "Help improve" (`improve_stats`): off by default and nothing collected while off; on,
//! a decision that changes a value adds an anonymous record; unticking or the delete route
//! removes them; the preview is exactly the next upload. Synthetic documents only.

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use model::Role;
use serde_json::{Value, json};
use tower::ServiceExt;

const PORT: u16 = 9;

fn root(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("ic-improve-api-{}-{name}", std::process::id()))
}

fn state_at(root: &std::path::Path) -> server::AppState {
    let p = platform::data::Paths {
        settings: root.join("settings.json"),
        history: root.join("history"),
        crash: root.join("crash"),
        webview: root.join("webview"),
        models: root.join("models"),
        exports: root.join("exports"),
        root: root.to_path_buf(),
    };
    for d in [&p.root, &p.history, &p.crash] {
        std::fs::create_dir_all(d).unwrap();
    }
    server::AppState::new(p, None, PathBuf::from("."))
}

fn state(name: &str) -> server::AppState {
    let r = root(name);
    let _ = std::fs::remove_dir_all(&r);
    state_at(&r)
}

async fn call(st: &server::AppState, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", format!("127.0.0.1:{PORT}"))
        .header("x-ic-token", &st.token)
        .header("content-type", "application/json")
        .body(Body::from(body.map(|b| b.to_string()).unwrap_or_default()))
        .unwrap();
    let resp = server::app(st.clone(), PORT).oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn set(st: &server::AppState, key: &str, on: bool) {
    let (_, mut s) = call(st, "GET", "/api/app/settings", None).await;
    s[key] = json!(on);
    let (code, v) = call(st, "PUT", "/api/app/settings", Some(s)).await;
    assert_eq!((code, &v[key]), (StatusCode::OK, &json!(on)), "{v}");
}

/// A synthetic statement with one suggestion: ٨٥٠ read, ٣٥٠ suggested.
async fn with_doc(st: &server::AppState) -> String {
    let t = model::build::table(
        "t0",
        model::Shape::Balance,
        &[("date", Role::Date), ("details", Role::Details), ("amount", Role::Amount), ("balance", Role::Balance)],
        &[&["2026-01-02", "شركة اختبار حساب 4400112233", "٨٥٠", "١٢٬٠٠٠"]],
    );
    let mut d = model::build::doc(vec![t]);
    d.readers = vec![model::ReaderInfo { id: "text-layer".into(), sha256: None }];
    let row = d.tables[0].rows[0].id.clone();
    for (i, id) in ["g1", "g2"].iter().enumerate() {
        let mut f = model::Flag::new("numbers", "num_test");
        f.id = (*id).into();
        f.cell = Some(format!("t0/{row}/{}", if i == 0 { "amount" } else { "balance" }));
        f.suggestion = Some(if i == 0 { "٣٥٠" } else { "١٣٬٠٠٠" }.into());
        f.args.insert("suggestion_minor".into(), if i == 0 { "350" } else { "13000" }.into());
        f.args.insert("suggestion_scale".into(), "0".into());
        d.flags.push(f);
    }
    let id = "doc1".to_string();
    st.docs.lock().await.insert(id.clone(), Arc::new(tokio::sync::RwLock::new(server::state::Entry::new(d, vec![]))));
    id
}

#[tokio::test]
async fn off_by_default_nothing_collected() {
    let st = state("off");
    assert!(!server::Settings::default().improve_stats && !server::Settings::default().improve_prompted);
    let (_, s) = call(&st, "GET", "/api/app/settings", None).await;
    assert_eq!((&s["improve_stats"], &s["improve_prompted"]), (&json!(false), &json!(false)));
    let id = with_doc(&st).await;
    let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/decide"), Some(json!({ "flag": "g1", "action": "accept" }))).await;
    assert_eq!(code, StatusCode::OK, "{v}");
    assert!(!st.improve_dir().exists(), "off: nothing written");
    let (code, v) = call(&st, "GET", "/api/app/improve/preview", None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(v, json!({ "enabled": false, "endpoint": false, "queued": 0, "bytes": 0, "payload": { "schema": "instaconvert/improve@1", "records": [] } }));
    // The one-time card's answer is kept on its own.
    set(&st, "improve_prompted", true).await;
    assert!(!st.settings.read().await.improve_stats);
}

#[tokio::test]
async fn on_collects_value_changes_and_unticking_deletes_them() {
    let st = state("on");
    set(&st, "improve_stats", true).await;
    let id = with_doc(&st).await;
    let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/decide"), Some(json!({ "flag": "g1", "action": "accept" }))).await;
    assert_eq!(code, StatusCode::OK, "{v}");
    let (_, v) = call(&st, "GET", "/api/app/improve/preview", None).await;
    assert_eq!((&v["enabled"], &v["endpoint"], &v["queued"]), (&json!(true), &json!(false), &json!(1)), "{v}");
    let rec = &v["payload"]["records"][0];
    assert_eq!(
        rec,
        &json!({ "schema": "instaconvert/improve@1", "app": env!("CARGO_PKG_VERSION"), "readers": ["text-layer"], "script": "arabic-indic",
                 "kind": "amount", "pairs": [["٨", "٣"]], "layout": "statement", "cols": "4-6", "pages": "1" })
    );
    assert!(v["bytes"].as_u64().unwrap() > 0);

    // An edit (F2) and accept-all are collected too.
    let row = st.docs.lock().await.get(&id).unwrap().read().await.doc.tables[0].rows[0].id.clone();
    let (code, v) = call(
        &st,
        "POST",
        &format!("/api/app/docs/{id}/user-edit"),
        Some(json!({ "target": format!("t0/{row}/details"), "raw": "شركة اختبار حساب 4400112238" })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{v}");
    let user = v["flag"].as_str().unwrap().to_string();
    // The re-check drops the synthetic flag g2 (no real check raises it): put it back.
    {
        let docs = st.docs.lock().await;
        let mut e = docs.get(&id).unwrap().write().await;
        let mut f = model::Flag::new("numbers", "num_test");
        f.id = "g2".into();
        f.cell = Some(format!("t0/{row}/balance"));
        f.suggestion = Some("١٣٬٠٠٠".into());
        f.args.insert("suggestion_minor".into(), "13000".into());
        f.args.insert("suggestion_scale".into(), "0".into());
        e.doc.flags.retain(|f| f.id != "g2");
        e.doc.flags.push(f);
    }
    let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/accept-all"), Some(json!({ "check": "numbers", "reason": "num_test" }))).await;
    assert_eq!((code, &v["accepted"]), (StatusCode::OK, &json!(["g2"])), "{v}");
    // Keep and reopen change no value: no record.
    for action in ["keep", "reopen"] {
        let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/decide"), Some(json!({ "flag": user, "action": action }))).await;
        assert_eq!(code, StatusCode::OK, "{v}");
    }
    let (_, v) = call(&st, "GET", "/api/app/improve/preview", None).await;
    assert_eq!(v["queued"], 3, "{v}");
    let text = std::fs::read_to_string(st.improve_dir().join("queue.jsonl")).unwrap();
    for leak in ["4400", "اختبار", "٨٥٠", "350", "١٢", "2026"] {
        assert!(!text.contains(leak), "leaked {leak}: {text}");
    }
    assert!(st.improve_dir().starts_with(&st.paths.root));

    // Unticked: everything kept goes at once, and nothing more is collected.
    set(&st, "improve_stats", false).await;
    assert!(!st.improve_dir().exists());
    let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/user-edit"), Some(json!({ "target": format!("t0/{row}/amount"), "raw": "٣٥١" }))).await;
    assert_eq!(code, StatusCode::OK, "{v}");
    assert!(!st.improve_dir().exists());
}

#[tokio::test]
async fn the_queue_can_be_deleted_and_off_at_start_removes_it() {
    let st = state("delete");
    set(&st, "improve_stats", true).await;
    let id = with_doc(&st).await;
    call(&st, "POST", &format!("/api/app/docs/{id}/decide"), Some(json!({ "flag": "g1", "action": "accept" }))).await;
    assert!(st.improve_dir().join("queue.jsonl").exists());
    let (code, _) = call(&st, "DELETE", "/api/app/improve/queue", None).await;
    assert_eq!(code, StatusCode::NO_CONTENT);
    assert!(!st.improve_dir().exists());
    let (_, v) = call(&st, "GET", "/api/app/improve/preview", None).await;
    assert_eq!((&v["enabled"], &v["queued"]), (&json!(true), &json!(0)));

    // A queue left in the folder while the setting is off is removed at the next start.
    let r = root("planted");
    let _ = std::fs::remove_dir_all(&r);
    std::fs::create_dir_all(r.join("improve")).unwrap();
    std::fs::write(r.join("improve").join("queue.jsonl"), "{}\n").unwrap();
    let st = state_at(&r);
    assert!(!st.improve_dir().exists());
}
