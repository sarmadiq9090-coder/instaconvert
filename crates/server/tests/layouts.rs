//! Learned-layout routes: off by default, on/off behaviour, and no flag or value ever
//! touched. Synthetic documents only. The learned list is process-wide, so these tests
//! live in their own binary and run one at a time.

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use model::{Flag, FlagStatus, Role, Shape};
use serde_json::{Value, json};
use tower::ServiceExt;

const PORT: u16 = 9;
const HEADERS: [&str; 5] = ["التاريخ", "التفاصيل", "مدين", "دائن", "الرصيد"];
const ROLES: [Role; 5] = [Role::Date, Role::Details, Role::Debit, Role::Credit, Role::Balance];
/// A layout no bundled template knows: only a learned one can match it.
const OWN_HEADERS: [&str; 3] = ["تاريخ العملية", "بيان العملية", "قيمة العملية"];

static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn root(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("ic-layouts-{}-{name}", std::process::id()))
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

/// A fresh data folder and nothing learned in this process.
fn state(name: &str) -> server::AppState {
    let r = root(name);
    let _ = std::fs::remove_dir_all(&r);
    check_templates::install_learned(Vec::new());
    state_at(&r)
}

async fn call_as(st: &server::AppState, method: &str, uri: &str, body: Option<Value>, token: &str) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", format!("127.0.0.1:{PORT}"))
        .header("x-ic-token", token)
        .header("content-type", "application/json")
        .body(Body::from(body.map(|b| b.to_string()).unwrap_or_default()))
        .unwrap();
    let resp = server::app(st.clone(), PORT).oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn call(st: &server::AppState, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    call_as(st, method, uri, body, &st.token).await
}

async fn set_learning(st: &server::AppState, on: bool) {
    let (_, mut s) = call(st, "GET", "/api/app/settings", None).await;
    s["learn_layouts"] = json!(on);
    let (code, v) = call(st, "PUT", "/api/app/settings", Some(s)).await;
    assert_eq!(code, StatusCode::OK, "{v}");
    assert_eq!(v["learn_layouts"], on);
}

/// One synthetic statement with these printed headers, roles and a currency.
fn statement(headers: &[&str], roles: &[Role], cur: Option<&str>) -> model::Document {
    let keys = ["a", "b", "c", "d", "e"];
    let cols: Vec<(&str, Role)> = keys.iter().copied().zip(roles.iter().copied()).collect();
    let row: Vec<&str> = ["2026-01-02", "شركة اختبار", "1,000", "2,000", "3,000"].into_iter().take(roles.len()).collect();
    let mut t = model::build::table("t0", Shape::Balance, &cols, &[&row]);
    for (c, h) in t.columns.iter_mut().zip(headers) {
        c.header = Some((*h).into());
        if c.role.is_money() {
            c.cur = cur.map(String::from);
        }
    }
    model::build::doc(vec![t])
}

async fn store(st: &server::AppState, id: &str, d: model::Document) -> String {
    st.docs.lock().await.insert(id.to_string(), Arc::new(tokio::sync::RwLock::new(server::state::Entry::new(d, vec![]))));
    id.to_string()
}

/// The document as the worker would hand it over, after the parent's own re-check.
fn checked(mut d: model::Document) -> model::Document {
    server::distrust_worker_answer(&mut d, &"a".repeat(64), Some("synthetic.pdf".into()), 0);
    d
}

/// A second flag to decide, so that every check re-runs.
fn with_other_flag(mut d: model::Document) -> model::Document {
    let mut f = Flag::new("pipeline", "pipe_text_unclear").on_table("t0");
    f.id = "p9".into();
    d.flags.push(f);
    d
}

async fn doc_of(st: &server::AppState, id: &str) -> model::Document {
    st.docs.lock().await.get(id).unwrap().read().await.doc.clone()
}

fn open_keys(d: &model::Document) -> Vec<(String, Option<String>, String)> {
    let mut v: Vec<_> = d.flags.iter().filter(|f| f.is_open()).map(|f| (f.check.clone(), f.cell.clone(), f.reason.clone())).collect();
    v.sort();
    v
}

#[tokio::test]
async fn on_by_default_and_off_nothing_written_or_read() {
    let _g = SERIAL.lock().await;
    // On by default (owner, 2026-11-10): a fresh install, and a settings file from before
    // this setting existed.
    let fresh = state("default-fresh");
    let (_, v) = call(&fresh, "GET", "/api/app/settings", None).await;
    assert_eq!(v["learn_layouts"], true);
    assert!(server::Settings::default().learn_layouts);
    let old = root("default-old");
    let _ = std::fs::remove_dir_all(&old);
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("settings.json"), r#"{"lang":"ar","history":false}"#).unwrap();
    assert!(state_at(&old).settings.read().await.learn_layouts);

    // Switched off by the user: kept off after a restart, and the folder is never touched.
    let off = root("default");
    let _ = std::fs::remove_dir_all(&off);
    std::fs::create_dir_all(&off).unwrap();
    std::fs::write(off.join("settings.json"), r#"{"learn_layouts":false}"#).unwrap();
    check_templates::install_learned(Vec::new());
    let st = state_at(&off);
    assert!(!st.settings.read().await.learn_layouts);
    assert!(!st.templates_dir().exists());
    set_learning(&st, false).await;

    let id = store(&st, "d", statement(&OWN_HEADERS, &ROLES[..3], None)).await;
    for (method, uri) in
        [("POST", format!("/api/app/docs/{id}/learn-layout")), ("DELETE", "/api/app/layouts".to_string()), ("DELETE", "/api/app/layouts/u-1".to_string())]
    {
        let (code, v) = call(&st, method, &uri, None).await;
        assert_eq!((code, v["error"].as_str()), (StatusCode::CONFLICT, Some("learn_off")), "{uri}");
    }
    let (code, v) = call(&st, "GET", "/api/app/layouts", None).await;
    assert_eq!((code, &v), (StatusCode::OK, &json!({ "enabled": false, "items": [] })));
    let (code, v) = call(&st, "GET", &format!("/api/app/docs/{id}/layout-hints"), None).await;
    assert_eq!((code, &v), (StatusCode::OK, &json!({ "enabled": false, "tables": [] })));
    assert!(!st.templates_dir().exists(), "off: the folder is not even created");
}

#[tokio::test]
async fn off_ignores_files_already_in_the_folder() {
    let _g = SERIAL.lock().await;
    let st = state("planted");
    set_learning(&st, true).await;
    let id = store(&st, "d", statement(&OWN_HEADERS, &ROLES[..3], Some("IQD"))).await;
    let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/learn-layout"), None).await;
    assert_eq!(code, StatusCode::OK, "{v}");
    set_learning(&st, false).await;
    let dir = st.templates_dir();
    let snapshot = || {
        let mut v: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| (e.file_name(), std::fs::read(e.path()).unwrap(), e.metadata().unwrap().modified().unwrap()))
            .collect();
        v.sort();
        v
    };
    let before = snapshot();
    assert_eq!(before.len(), 1);

    // Off: the stored layout does not reach the check, the hints or the list.
    let other_currency = statement(&OWN_HEADERS, &ROLES[..3], Some("USD"));
    assert!(check_templates::match_table(&other_currency.tables[0]).is_none());
    assert!(open_keys(&checked(other_currency.clone())).is_empty());
    let id2 = store(&st, "d2", other_currency).await;
    let (_, v) = call(&st, "GET", &format!("/api/app/docs/{id2}/layout-hints"), None).await;
    assert_eq!(v["enabled"], false);
    let (_, v) = call(&st, "GET", "/api/app/layouts", None).await;
    assert_eq!(v["items"], json!([]));
    assert_eq!(call(&st, "POST", &format!("/api/app/docs/{id}/learn-layout"), None).await.0, StatusCode::CONFLICT);
    assert_eq!(snapshot(), before, "off: not one byte changed");

    // A restart with the setting off reads nothing either.
    drop(st);
    let again = state_at(&root("planted"));
    assert!(!again.settings.read().await.learn_layouts);
    assert!(check_templates::match_table(&statement(&OWN_HEADERS, &ROLES[..3], None).tables[0]).is_none());
}

#[tokio::test]
async fn on_learns_a_reviewed_layout_and_uses_it_as_hints_only() {
    let _g = SERIAL.lock().await;
    let st = state("on");
    set_learning(&st, true).await;

    // A reviewed document with a fix: "1,000" was corrected to "1,500".
    let mut d = statement(&OWN_HEADERS, &ROLES[..3], Some("IQD"));
    d.tables[0].rows[0].cells[2].fix = Some(model::Fix {
        original: "1,000".into(),
        value: model::Value::Money { minor: "1500".into(), scale: 0 },
        raw: "1,500".into(),
        reason: "user".into(),
        by: model::FixBy::User,
    });
    let id = store(&st, "d", d.clone()).await;
    let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/learn-layout"), None).await;
    assert_eq!(code, StatusCode::OK, "{v}");
    assert_eq!(v["learned"].as_array().unwrap().len(), 1);
    let tpl = v["learned"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(v["learned"][0]["name_en"], "your saved layout");
    assert_eq!(doc_of(&st, &id).await, d, "learning leaves the document alone");

    // Stored in the data folder, with no value in it.
    let file = st.templates_dir().join(format!("{tpl}.json"));
    assert!(file.starts_with(&st.paths.root));
    let text = std::fs::read_to_string(&file).unwrap();
    for value in ["1,000", "1,500", "1000", "2026", "اختبار"] {
        assert!(!text.contains(value), "a value leaked: {value}\n{text}");
    }

    // Listed, and given as hints for another statement of the layout.
    let (_, v) = call(&st, "GET", "/api/app/layouts", None).await;
    assert_eq!((v["enabled"].as_bool(), v["items"][0]["id"].as_str()), (Some(true), Some(tpl.as_str())));
    let next = checked(statement(&OWN_HEADERS, &ROLES[..3], Some("IQD")));
    assert!(open_keys(&next).is_empty(), "{:?}", next.flags);
    let id2 = store(&st, "d2", next.clone()).await;
    let (code, v) = call(&st, "GET", &format!("/api/app/docs/{id2}/layout-hints"), None).await;
    assert_eq!(code, StatusCode::OK);
    let h = &v["tables"][0];
    assert_eq!((h["table"].as_str(), h["template"].as_str(), h["source"].as_str()), (Some("t0"), Some(tpl.as_str()), Some("learned")));
    assert_eq!((h["confusables"][0]["pair"].as_str(), h["confusables"][0]["role"].as_str()), (Some("0>5"), Some("debit")));
    assert_eq!(doc_of(&st, &id2).await, next, "hints change nothing");

    // Used: a statement that disagrees with the learned layout gets a flag it did not have.
    let usd = checked(statement(&OWN_HEADERS, &ROLES[..3], Some("USD")));
    assert!(usd.flags.iter().any(|f| f.reason == "tpl_currency_differs" && f.is_open()), "{:?}", usd.flags);
    assert_eq!(usd.tables, statement(&OWN_HEADERS, &ROLES[..3], Some("USD")).tables, "values untouched");

    // A restart with the setting on loads it; forgetting removes it.
    let again = state_at(&root("on"));
    assert!(again.settings.read().await.learn_layouts);
    assert_eq!(check_templates::match_table(&next.tables[0]).map(|t| t.id).as_deref(), Some(tpl.as_str()));
    assert_eq!(call(&st, "DELETE", &format!("/api/app/layouts/{tpl}"), None).await.0, StatusCode::NO_CONTENT);
    assert!(!file.exists());
    assert!(check_templates::match_table(&next.tables[0]).is_none());
    assert_eq!(call(&st, "DELETE", &format!("/api/app/layouts/{tpl}"), None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(&st, "DELETE", "/api/app/layouts/..%2F..%2Fsettings", None).await.0, StatusCode::NOT_FOUND);
    assert!(st.paths.settings.exists(), "an id is never a path");
    let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/learn-layout"), None).await;
    assert_eq!(code, StatusCode::OK, "{v}");
    let (_, v) = call(&st, "DELETE", "/api/app/layouts", None).await;
    assert_eq!(v["forgot"], 1);
}

#[tokio::test]
async fn nothing_is_learned_until_every_flag_is_decided() {
    let _g = SERIAL.lock().await;
    let st = state("open");
    set_learning(&st, true).await;
    let id = store(&st, "d", with_other_flag(statement(&OWN_HEADERS, &ROLES[..3], None))).await;
    let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/learn-layout"), None).await;
    assert_eq!((code, v["error"].as_str(), v["open"].as_u64()), (StatusCode::CONFLICT, Some("open_flags"), Some(1)), "{v}");
    assert_eq!(std::fs::read_dir(st.templates_dir()).unwrap().count(), 0);
    let (code, _) = call(&st, "POST", &format!("/api/app/docs/{id}/decide"), Some(json!({ "flag": "p9", "action": "keep" }))).await;
    assert_eq!(code, StatusCode::OK);
    let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/learn-layout"), None).await;
    assert_eq!((code, v["learned"].as_array().map(Vec::len)), (StatusCode::OK, Some(1)), "{v}");
    // Too few printed headers, or a data row read as headers: nothing to learn.
    let id = store(&st, "e", statement(&["250,000", "شركة اختبار", "1,000"], &ROLES[..3], None)).await;
    let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/learn-layout"), None).await;
    assert_eq!((code, v["learned"].as_array().map(Vec::len)), (StatusCode::OK, Some(0)), "{v}");
    assert_eq!(call(&st, "POST", "/api/app/docs/none/learn-layout", None).await.0, StatusCode::NOT_FOUND);
}

/// The misreading saved as a layout hides nothing: the bundled flag is still raised on a
/// new statement, and stays open through a re-check of an open one.
#[tokio::test]
async fn a_learned_misreading_never_clears_a_bundled_flag() {
    let _g = SERIAL.lock().await;
    let st = state("bundled");
    let mut misread_roles = ROLES;
    misread_roles.swap(2, 3);
    let raw = with_other_flag(statement(&HEADERS, &misread_roles, None));
    let without = checked(raw.clone());
    assert!(without.flags.iter().any(|f| f.reason == "tpl_role_differs" && f.is_open()), "{:?}", without.flags);
    let open_doc = store(&st, "open", without.clone()).await;

    // The user keeps the misreading on a copy and learns it.
    set_learning(&st, true).await;
    let id = store(&st, "kept", without.clone()).await;
    for f in without.flags.iter().filter(|f| f.is_open()) {
        let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/decide"), Some(json!({ "flag": f.id, "action": "keep" }))).await;
        assert_eq!(code, StatusCode::OK, "{v}");
    }
    let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/learn-layout"), None).await;
    assert_eq!((code, v["learned"].as_array().map(Vec::len)), (StatusCode::OK, Some(1)), "{v}");
    assert!(check_templates::match_table(&raw.tables[0]).is_some_and(|t| t.id.starts_with("u-")), "the learned layout wins the match");

    // A new statement: every flag it gets with learning off, it still gets.
    let with = checked(raw.clone());
    let keys = open_keys(&with);
    assert!(open_keys(&without).iter().all(|k| keys.contains(k)), "off {:?} on {:?}", open_keys(&without), keys);

    // The open document: deciding another flag re-runs the checks; the layout flag stays.
    let (code, v) = call(&st, "POST", &format!("/api/app/docs/{open_doc}/decide"), Some(json!({ "flag": "p0", "action": "keep" }))).await;
    assert_eq!(code, StatusCode::OK, "{v}");
    let after = doc_of(&st, &open_doc).await;
    assert!(after.flags.iter().any(|f| f.reason == "tpl_role_differs" && f.status == FlagStatus::Open), "{:?}", after.flags);
    assert_eq!(after.tables, without.tables, "values untouched");
}

/// A flag raised by a learned layout stays open when that layout goes away: switched off,
/// forgotten one by one or all at once. Only the user's decision closes it.
#[tokio::test]
async fn switching_off_or_forgetting_never_clears_a_flag() {
    let _g = SERIAL.lock().await;
    let st = state("gone");
    set_learning(&st, true).await;
    let id = store(&st, "learn", statement(&OWN_HEADERS, &ROLES[..3], Some("IQD"))).await;
    let (_, v) = call(&st, "POST", &format!("/api/app/docs/{id}/learn-layout"), None).await;
    let tpl = v["learned"][0]["id"].as_str().unwrap().to_string();

    let raw = statement(&OWN_HEADERS, &ROLES[..3], Some("USD"));
    let mut d = checked(raw.clone());
    let flag = d.flags.iter().find(|f| f.reason == "tpl_currency_differs").expect("raised by the learned layout").id.clone();
    let open_before = d.summary.open;
    // Three other flags to decide, one for each way the layout can go away.
    for (i, id) in ["q0", "q1", "q2"].iter().enumerate() {
        let mut f = Flag::new("pipeline", ["pipe_a", "pipe_b", "pipe_c"][i]).on_table("t0");
        f.id = (*id).into();
        d.flags.push(f);
    }
    model::recompute_summary(&mut d);
    let open_all = d.summary.open;
    assert_eq!(open_all, open_before + 3);
    let id = store(&st, "open", d).await;
    let still_open = |d: &model::Document| d.flags.iter().any(|f| f.id == flag && f.status == FlagStatus::Open);
    let keep = |other: &'static str| json!({ "flag": other, "action": "keep" });

    // Off.
    set_learning(&st, false).await;
    let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/decide"), Some(keep("q0"))).await;
    assert_eq!(code, StatusCode::OK, "{v}");
    let now = doc_of(&st, &id).await;
    assert!(still_open(&now), "{:?}", now.flags);
    assert_eq!(now.summary.open, open_all - 1, "the count still shows it");
    assert_eq!(now.tables, raw.tables, "values untouched");

    // On again, then forgotten.
    set_learning(&st, true).await;
    assert_eq!(call(&st, "DELETE", &format!("/api/app/layouts/{tpl}"), None).await.0, StatusCode::NO_CONTENT);
    let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/decide"), Some(keep("q1"))).await;
    assert_eq!(code, StatusCode::OK, "{v}");
    assert!(still_open(&doc_of(&st, &id).await));

    // All forgotten.
    let (_, v) = call(&st, "DELETE", "/api/app/layouts", None).await;
    assert_eq!(v["forgot"], 0);
    let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/decide"), Some(keep("q2"))).await;
    assert_eq!(code, StatusCode::OK, "{v}");
    assert!(still_open(&doc_of(&st, &id).await));

    // Only the user closes it, and then it may be reopened and stay open.
    let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/decide"), Some(json!({ "flag": flag, "action": "keep" }))).await;
    assert_eq!(code, StatusCode::OK, "{v}");
    assert!(!still_open(&doc_of(&st, &id).await));
    let (code, v) = call(&st, "POST", &format!("/api/app/docs/{id}/decide"), Some(json!({ "flag": flag, "action": "reopen" }))).await;
    assert_eq!(code, StatusCode::OK, "{v}");
    assert!(still_open(&doc_of(&st, &id).await));
}

#[tokio::test]
async fn every_route_needs_the_token() {
    let _g = SERIAL.lock().await;
    let st = state("token");
    set_learning(&st, true).await;
    let id = store(&st, "d", statement(&OWN_HEADERS, &ROLES[..3], None)).await;
    for (method, uri) in [
        ("GET", "/api/app/layouts".to_string()),
        ("DELETE", "/api/app/layouts".to_string()),
        ("DELETE", "/api/app/layouts/u-1".to_string()),
        ("POST", format!("/api/app/docs/{id}/learn-layout")),
        ("GET", format!("/api/app/docs/{id}/layout-hints")),
    ] {
        assert_eq!(call_as(&st, method, &uri, None, "wrong").await.0, StatusCode::FORBIDDEN, "{uri}");
    }
    assert_eq!(std::fs::read_dir(st.templates_dir()).unwrap().count(), 0, "nothing was learned");
}
