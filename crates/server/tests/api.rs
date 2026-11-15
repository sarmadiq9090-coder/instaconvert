//! API routes added by the platform module: user-edit, streaming convert,
//! jobs, inbox, info, update (Store/no-key behaviour). In-process (no worker).

// Linked for its registrations: `sep_hard_pair` as the app runs it.
extern crate check_separators;

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use model::Role;
use serde_json::{Value, json};
use tower::ServiceExt;

const PORT: u16 = 9;

fn state(name: &str) -> server::AppState {
    let root = std::env::temp_dir().join(format!("ic-api-{}-{name}", std::process::id()));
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

async fn call(st: &server::AppState, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let (status, bytes) = call_raw(st, method, uri, body.map(|b| b.to_string().into_bytes()).unwrap_or_default(), "application/json").await;
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn call_raw(st: &server::AppState, method: &str, uri: &str, body: Vec<u8>, ctype: &str) -> (StatusCode, Vec<u8>) {
    let app = server::app(st.clone(), PORT);
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", format!("127.0.0.1:{PORT}"))
        .header("x-ic-token", &st.token)
        .header("content-type", ctype)
        .body(Body::from(body))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    let status = resp.status();
    (status, resp.into_body().collect().await.unwrap().to_bytes().to_vec())
}

async fn with_doc(st: &server::AppState) -> String {
    let t = model::build::table("t0", model::Shape::TotalsOnly, &[("date", Role::Date), ("amount", Role::Amount)], &[&["2026-01-02", "10.00"]]);
    let mut d = model::build::doc(vec![t]);
    d.fields.push(model::Field { key: "total".into(), raw: "10.00".into(), ..Default::default() });
    let id = "doc1".to_string();
    st.docs.lock().await.insert(id.clone(), Arc::new(tokio::sync::RwLock::new(server::state::Entry::new(d, vec![]))));
    id
}

/// A retried user-edit (the first finished after its request went away) records nothing new.
#[tokio::test]
async fn the_same_user_edit_twice_is_one_edit() {
    let st = state("edit-twice");
    let id = with_doc(&st).await;
    let row = st.docs.lock().await.get(&id).unwrap().read().await.doc.tables[0].rows[0].id.clone();
    let body = json!({ "target": format!("t0/{row}/amount"), "raw": "12.50" });
    let (s, first) = call(&st, "POST", &format!("/api/app/docs/{id}/user-edit"), Some(body.clone())).await;
    assert_eq!(s, StatusCode::OK, "{first}");
    let (s, second) = call(&st, "POST", &format!("/api/app/docs/{id}/user-edit"), Some(body)).await;
    assert_eq!(s, StatusCode::OK, "{second}");
    assert_eq!(first["flag"], second["flag"]);
    assert_eq!(first["doc"], second["doc"]);
    let users = second["doc"]["flags"].as_array().unwrap().iter().filter(|f| f["check"] == "user").count();
    assert_eq!(users, 1);
}

#[tokio::test]
async fn user_edit_cells_and_fields() {
    let st = state("edit");
    let id = with_doc(&st).await;
    let row = st.docs.lock().await.get(&id).unwrap().read().await.doc.tables[0].rows[0].id.clone();
    let (s, v) = call(&st, "POST", &format!("/api/app/docs/{id}/user-edit"), Some(json!({ "target": format!("t0/{row}/amount"), "raw": "12.50" }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let flag = v["flag"].as_str().unwrap().to_string();
    let cell = &v["doc"]["tables"][0]["rows"][0]["cells"][1];
    assert_eq!(cell["fix"]["raw"], "12.50");
    assert_eq!(cell["fix"]["original"], "10.00");

    let (s, v) = call(&st, "POST", &format!("/api/app/docs/{id}/user-edit"), Some(json!({ "target": "field/total", "raw": "12.50" }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["doc"]["fields"][0]["fix"]["value"]["minor"], "1250", "{}", v["doc"]["fields"][0]);

    // A bad amount is refused; unknown targets too.
    let (s, _) = call(&st, "POST", &format!("/api/app/docs/{id}/user-edit"), Some(json!({ "target": "field/total", "raw": "12,5,0x" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = call(&st, "POST", &format!("/api/app/docs/{id}/user-edit"), Some(json!({ "target": "nonsense", "raw": "1" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // Undo = reopen the user flag; an edit on that flag goes through the target too.
    let (s, v) = call(&st, "POST", &format!("/api/app/docs/{id}/decide"), Some(json!({ "flag": flag, "action": "edit", "raw": "13.00" }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = call(&st, "POST", &format!("/api/app/docs/{id}/decide"), Some(json!({ "flag": flag, "action": "reopen" }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["tables"][0]["rows"][0]["cells"][1]["fix"].is_null());
}

#[test]
fn field_parsing_by_key() {
    let d = model::build::doc(vec![]);
    let f = |k: &str, raw: &str| server::routes_parse_for_target(&d, &model::Target::Field(k.into()), raw);
    assert!(matches!(f("vat", "1,500.00"), Ok(model::Value::Money { .. })));
    assert!(matches!(f("vat_rate", "15%"), Ok(model::Value::Money { .. })));
    assert!(matches!(f("invoice_date", "2026-03-04"), Ok(model::Value::Date { .. })));
    assert!(matches!(f("supplier", "Synthetic Co."), Ok(model::Value::Text { .. })));
    assert!(f("total", "abc").is_err());
}

#[tokio::test]
async fn streaming_convert_reports_errors_as_ndjson() {
    let st = state("stream");
    let (s, body) = call_raw(&st, "POST", "/api/app/convert?name=x.pdf&stream=1", b"not a pdf or image".to_vec(), "application/octet-stream").await;
    assert_eq!(s, StatusCode::OK);
    let lines: Vec<Value> = String::from_utf8(body).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.last().unwrap()["ev"], "error", "{lines:?}");
    assert_eq!(lines.last().unwrap()["error"], "unsupported");
    assert!(st.jobs.convert.lock().unwrap().is_empty(), "finished jobs are gone");
    let (s, _) = call(&st, "POST", "/api/app/jobs/anything/cancel", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn inbox_queues_checked_files() {
    let st = state("inbox");
    let f = st.paths.root.join("statement.pdf");
    std::fs::write(&f, b"%PDF-1.7 synthetic").unwrap();
    let mut rx = st.events.subscribe();
    let (ok, bad) = st.enqueue(&[f.display().to_string(), st.paths.root.join("x.exe").display().to_string(), r"\\server\share\a.pdf".into()], None);
    assert_eq!((ok, bad), (1, 2));
    let ev = rx.try_recv().unwrap();
    assert_eq!(ev["type"], "inbox");
    let (_, v) = call(&st, "GET", "/api/app/inbox", None).await;
    assert_eq!(v["items"][0]["name"], "statement.pdf");
    let item = v["items"][0]["id"].as_str().unwrap().to_string();
    let (s, _) = call(&st, "DELETE", &format!("/api/app/inbox/{item}"), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, v) = call(&st, "GET", "/api/app/inbox", None).await;
    assert_eq!(v["items"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn info_update_and_platform() {
    let st = state("info");
    let (_, v) = call(&st, "GET", "/api/app/info", None).await;
    assert!(v["exports_folder"].as_str().unwrap().ends_with("exports"));
    assert_eq!(v["models"]["known"], false);
    assert!(v["report_url"].as_str().unwrap().starts_with(model::ids::SUPPORT_URL));
    let (_, v) = call(&st, "GET", "/api/app/update", None).await;
    // No release key in this build (packaging/keys/ empty) or a Store build: never enabled.
    if platform::signed::trusted_keys().is_empty() {
        assert_eq!(v["enabled"], false, "{v}");
    }
    let (_, v) = call(&st, "GET", "/api/app/platform", None).await;
    assert_eq!(v["packaged"], false);
    let (s, v) = call(&st, "POST", "/api/app/models/refresh", None).await;
    if platform::signed::trusted_keys().is_empty() {
        assert_eq!((s, v["code"].as_str()), (StatusCode::BAD_GATEWAY, Some("no_key")));
    }
    // Without the token, nothing.
    let app = server::app(st.clone(), PORT);
    let r = app.oneshot(Request::get("/api/app/inbox").header("host", format!("127.0.0.1:{PORT}")).body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn accept_all_reports_what_was_really_accepted() {
    let st = state("acceptall");
    let id = with_doc(&st).await;
    {
        let docs = st.docs.lock().await;
        let mut e = docs.get(&id).unwrap().write().await;
        let row = e.doc.tables[0].rows[0].id.clone();
        let mut good = model::Flag::new("numbers", "num_test");
        good.id = "g1".into();
        good.cell = Some(format!("t0/{row}/amount"));
        good.suggestion = Some("11.00".into());
        good.args.insert("suggestion_minor".into(), "1100".into());
        good.args.insert("suggestion_scale".into(), "2".into());
        // A suggestion without a typed value cannot be accepted: it must be skipped, not counted.
        let mut bad = good.clone();
        bad.id = "b1".into();
        bad.args.clear();
        e.doc.flags.push(good);
        e.doc.flags.push(bad);
    }
    let (s, v) = call(&st, "POST", &format!("/api/app/docs/{id}/accept-all"), Some(json!({ "check": "numbers", "reason": "num_test" }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["accepted"], json!(["g1"]), "{v}");
    assert_eq!(v["skipped"][0]["id"], "b1");
    assert_eq!(v["skipped"][0]["reason"], "no suggestion");
}

/// A flag with a typed suggestion on `t0/<row>/<col>`.
fn suggestion(id: &str, reason: &str, cell: String, text: &str, minor: &str, scale: u8) -> model::Flag {
    let mut f = model::Flag::new(if reason.starts_with("sep_hard") { "sep_hard_pair" } else { "numbers" }, reason);
    f.id = id.into();
    f.cell = Some(cell);
    f.suggestion = Some(text.into());
    f.args.insert("suggestion_minor".into(), minor.into());
    f.args.insert("suggestion_scale".into(), scale.to_string());
    f.warn()
}

/// Accept-all never takes a separator reading the same font can swap across the document
/// (`sep_hard_pair`, `sep_*_ask`): one Ctrl+Shift+Enter would make a whole-dinar statement 1000×
/// too small. Those stay open and unchanged; a dry run (the UI's count) reports the same.
#[tokio::test]
async fn accept_all_holds_separator_readings() {
    let st = state("acceptall-hard-pair");
    // Whole dinars, every one a hard pair, no total: `sep_hard_pair` on each, as the app links it.
    let t = model::build::table("t0", model::Shape::NoTotal, &[("amount", Role::Amount)], &[&["١٢٬٥٠٠"], &["٧٬٢٥٠"], &["٣٬١٠٧"]]);
    let mut d = model::build::doc(vec![t]);
    pipeline::revalidate(&mut d);
    let ids: Vec<String> = d.flags.iter().filter(|f| f.reason == "sep_hard_pair" && f.is_open() && f.suggestion.is_some()).map(|f| f.id.clone()).collect();
    assert_eq!(ids.len(), 3, "{:?}", d.flags);
    let before = d.tables.clone();
    let id = "doc-hard-pair".to_string();
    st.docs.lock().await.insert(id.clone(), Arc::new(tokio::sync::RwLock::new(server::state::Entry::new(d, vec![]))));
    let url = format!("/api/app/docs/{id}/accept-all");
    let rule = json!({ "check": "sep_hard_pair", "reason": "sep_hard_pair" });
    let (s, v) = call(&st, "POST", &url, Some(json!({ "check": "sep_hard_pair", "reason": "sep_hard_pair", "dry_run": true }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!((v["accepted"].clone(), v["held"].clone()), (json!([]), json!(ids)), "{v}");
    let (s, v) = call(&st, "POST", &url, Some(rule)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!((v["accepted"].clone(), v["held"].clone()), (json!([]), json!(ids)), "{v}");
    let docs = st.docs.lock().await;
    let e = docs.get(&id).unwrap().read().await;
    assert_eq!(e.doc.tables, before, "no value changed");
    for i in &ids {
        assert!(e.doc.flags.iter().any(|f| &f.id == i && f.is_open() && f.reason == "sep_hard_pair"), "{i} open: {:?}", e.doc.flags);
    }
    for reason in ["sep_hard_pair", "sep_group_for_decimal_ask", "sep_decimal_for_group_ask"] {
        assert!(server::ONE_BY_ONE.contains(&reason), "{reason}");
    }
}

/// A rule whose suggestions go both ways in one column (some raise the value, some lower it):
/// that column is held; a column where they go one way is accepted.
#[tokio::test]
async fn accept_all_holds_a_column_whose_suggestions_go_both_ways() {
    let st = state("acceptall-two-way");
    let t = model::build::table(
        "t0",
        model::Shape::NoTotal,
        &[("amount", Role::Amount), ("tax", Role::Tax)],
        &[&["12500", "10.00"], &["7250", "20.00"], &["3107", "5.00"]],
    );
    let mut d = model::build::doc(vec![t]);
    let rows: Vec<String> = d.tables[0].rows.iter().map(|r| r.id.clone()).collect();
    let at = |r: usize, c: &str| format!("t0/{}/{c}", rows[r]);
    d.flags.push(suggestion("up", "num_test", at(0, "tax"), "11.00", "1100", 2));
    d.flags.push(suggestion("down", "num_test", at(1, "tax"), "2.00", "200", 2));
    d.flags.push(suggestion("one", "num_test", at(2, "amount"), "3108", "3108", 0));
    let before = d.tables.clone();
    let id = "doc-two-way".to_string();
    st.docs.lock().await.insert(id.clone(), Arc::new(tokio::sync::RwLock::new(server::state::Entry::new(d, vec![]))));
    let url = format!("/api/app/docs/{id}/accept-all");
    let (_, v) = call(&st, "POST", &url, Some(json!({ "check": "numbers", "reason": "num_test", "dry_run": true }))).await;
    assert_eq!((v["accepted"].clone(), v["held"].clone()), (json!(["one"]), json!(["up", "down"])), "{v}");
    let (s, v) = call(&st, "POST", &url, Some(json!({ "check": "numbers", "reason": "num_test" }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!((v["accepted"].clone(), v["held"].clone()), (json!(["one"]), json!(["up", "down"])), "{v}");
    let docs = st.docs.lock().await;
    let after = &docs.get(&id).unwrap().read().await.doc.tables;
    let cell = |x: &Vec<model::Table>, r: usize, c: &str| x[0].rows[r].cell(c).unwrap().effective().cloned();
    for (r, c) in [(0, "tax"), (1, "tax"), (0, "amount"), (1, "amount"), (2, "tax")] {
        assert_eq!(cell(after, r, c), cell(&before, r, c), "{r} {c} unchanged");
    }
    assert_ne!(cell(after, 2, "amount"), cell(&before, 2, "amount"), "the one-way suggestion was accepted");
}

#[test]
fn no_worker_means_no_conversion_in_release() {
    // Without a worker exe and without the debug-only in-process mode: `sandbox`, never parsing here.
    let req = worker::Request { name: None, mode: model::Mode::Fast, password: None, probe: None, keep_unread: false };
    let r = server::run_conversion(None, false, std::path::Path::new("."), b"%PDF-1.7", &req, &mut |_| {}, &worker::Cancel::default());
    assert!(matches!(&r, Err((code, _)) if code == "sandbox"), "{:?}", r.err());
    assert_eq!(server::IN_PROCESS_ALLOWED, cfg!(debug_assertions));
}

#[test]
fn job_ids_are_server_made_unique_and_cleaned_up() {
    let st = state("jobs");
    let a = server::routes_job_guard(&st);
    let b = server::routes_job_guard(&st);
    assert_ne!(a.id, b.id);
    assert_eq!(a.id.len(), 16);
    let cancel = b.cancel.clone();
    assert_eq!(st.jobs.convert.lock().unwrap().len(), 2);
    a.finish();
    // Dropped without finishing (the client went away): removed AND cancelled.
    drop(b);
    assert!(st.jobs.convert.lock().unwrap().is_empty());
    assert!(cancel.is_cancelled());
}

/// Page images and documents never reach the browser's disk cache, refusals included.
#[tokio::test]
async fn every_api_response_is_no_store() {
    let st = state("nostore");
    let id = with_doc(&st).await;
    let get = |uri: String, token: bool| {
        let (app, tok) = (server::app(st.clone(), PORT), st.token.clone());
        async move {
            let mut req = Request::get(uri).header("host", format!("127.0.0.1:{PORT}"));
            if token {
                req = req.header(server::guard::TOKEN_HEADER, tok);
            }
            let resp = app.oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
            (resp.status(), resp.headers().get("cache-control").map(|v| v.to_str().unwrap().to_string()))
        }
    };
    let no_store = Some("no-store".to_string());
    for uri in ["/api/app/info".to_string(), format!("/api/app/docs/{id}"), format!("/api/app/docs/{id}/page/0"), "/api/app/no-such-route".to_string()] {
        assert_eq!(get(uri.clone(), true).await.1, no_store, "{uri}");
    }
    let (s, cache) = get("/api/app/info".into(), false).await;
    assert_eq!((s, cache), (StatusCode::FORBIDDEN, no_store.clone()), "the guard's refusal");
    // Outside /api/ the assets keep their own rule.
    assert_ne!(get("/main.js".into(), false).await.1, no_store);
}

#[tokio::test]
async fn the_page_with_the_token_needs_the_launch_key() {
    let st = state("key");
    let (s, body) = call_raw(&st, "GET", "/", vec![], "text/html").await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let text = String::from_utf8_lossy(&body);
    assert!(!text.contains(&st.token));
    assert!(text.contains(model::APP_NAME) && text.contains("افتح") && text.contains("Open"), "{text}");
    let (s, _) = call_raw(&st, "GET", "/?k=wrong", vec![], "text/html").await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let app = server::app(st.clone(), PORT);
    let req = Request::get(format!("/?k={}", st.launch_key)).header("host", format!("127.0.0.1:{PORT}")).body(Body::empty()).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.headers().get("cache-control").unwrap(), "no-store", "the page with the token is never cached");
    let (s, body) = call_raw(&st, "GET", &format!("/?k={}", st.launch_key), vec![], "text/html").await;
    assert_eq!(s, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains(&st.token));
    assert!(!server::guard::same_secret("", ""));
}

#[test]
fn a_forged_worker_answer_cannot_show_green() {
    let t = model::build::table("t0", model::Shape::TotalsOnly, &[("date", Role::Date), ("amount", Role::Amount)], &[&["2026-01-02", "10.00"]]);
    let mut d = model::build::doc(vec![t]);
    // What a compromised worker might send: a path in the hash, a green summary,
    // decisions and fixes nobody made.
    d.source.sha256 = "../../../evil".into();
    d.source.pages = 99;
    d.summary.state = model::State::Consistent;
    d.summary.open = 0;
    d.tables[0].rows[0].cells[1].fix = Some(model::Fix {
        original: "10.00".into(),
        value: model::Value::Money { minor: "999".into(), scale: 2 },
        raw: "9.99".into(),
        reason: "x".into(),
        by: model::FixBy::Accepted,
    });
    let mut accepted = model::Flag::new("numbers", "num_test");
    accepted.status = model::FlagStatus::Accepted;
    let mut user = model::Flag::new("user", "user_edit");
    user.status = model::FlagStatus::Edited;
    d.flags = vec![accepted, user];
    let ours = "a".repeat(64);
    server::distrust_worker_answer(&mut d, &ours, Some("x.pdf".into()), 1);
    assert_eq!(d.source.sha256, ours);
    assert_eq!(d.source.pages, 1);
    assert!(d.tables[0].rows[0].cells[1].fix.is_none());
    assert!(d.flags.iter().all(|f| f.check != "user" && f.status == model::FlagStatus::Open), "{:?}", d.flags);
    // Forged ids are gone: the worker's largest possible id cannot wrap the next one.
    let mut forged = model::Flag::new("pipeline", "pipe_text_unclear");
    forged.id = format!("f{}", u32::MAX);
    let mut twin = model::Flag::new("pipeline", "pipe_no_grid");
    twin.id = format!("f{}", u32::MAX);
    d.flags = vec![forged, twin];
    server::distrust_worker_answer(&mut d, &ours, Some("x.pdf".into()), 1);
    let mut ids: Vec<&str> = d.flags.iter().map(|f| f.id.as_str()).collect();
    let n = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), n, "every flag has its own id: {ids:?}");
    assert!(d.flags.iter().all(|f| !f.id.contains(&u32::MAX.to_string())), "{:?}", d.flags);
    // No printed total: the recomputed state cannot be green.
    assert_ne!(d.summary.state, model::State::Consistent);
}

#[test]
fn forged_flag_ids_are_renumbered() {
    let t = model::build::table("t0", model::Shape::TotalsOnly, &[("amount", Role::Amount)], &[&["1.00"]]);
    let mut d = model::build::doc(vec![t]);
    let mut a = model::Flag::new("pipeline", "pipe_total_issue");
    a.id = "f4294967295".into();
    let mut b = model::Flag::new("numbers", "num_x");
    b.id = "f4294967295".into();
    let mut c = model::Flag::new("pipeline", "pipe_other");
    c.id = "../x".into();
    d.flags = vec![a, b, c];
    server::distrust_worker_answer(&mut d, &"b".repeat(64), None, 0);
    let ids: Vec<&str> = d.flags.iter().map(|f| f.id.as_str()).collect();
    assert!(ids.iter().all(|i| i.len() <= 6 && (i.starts_with('p') || i.starts_with('f'))), "{ids:?}");
    let mut uniq = ids.clone();
    uniq.sort();
    uniq.dedup();
    assert_eq!(uniq.len(), ids.len(), "{ids:?}");
}

#[test]
fn page_images_must_match_their_pages() {
    use server::state::{MAX_PAGE_PX, check_page_images, decode_page};
    let png = |w: u32, h: u32| {
        let mut v = Vec::new();
        image::GrayImage::new(w, h).write_to(&mut std::io::Cursor::new(&mut v), image::ImageFormat::Png).unwrap();
        v
    };
    let page = |w: u32, h: u32| model::Page { width: w, height: h, ..Default::default() };
    let mut d = model::build::doc(vec![]);
    d.pages = vec![page(40, 30)];
    assert!(check_page_images(&d, &[png(40, 30)]).is_ok());
    assert!(check_page_images(&d, &[png(41, 30)]).is_err(), "size differs from the page");
    assert!(check_page_images(&d, &[]).is_err(), "one image per page");
    assert!(check_page_images(&d, &[b"not a png".to_vec()]).is_err());
    // A small page followed by megabytes that are not the page: refused at intake.
    let mut long = png(40, 30);
    long.resize(4 * 1024 * 1024, 0);
    assert!(check_page_images(&d, &[long]).is_err(), "longer than a 40x30 page can be");
    // A header claiming a huge image: refused before decoding.
    let mut huge = png(40, 30);
    huge[16..20].copy_from_slice(&(MAX_PAGE_PX + 1).to_be_bytes());
    d.pages = vec![page(MAX_PAGE_PX + 1, 30)];
    assert!(check_page_images(&d, std::slice::from_ref(&huge)).is_err());
    assert!(decode_page(&huge, &d.pages[0]).is_none());
    assert!(decode_page(&png(40, 30), &page(40, 30)).is_some());
}

#[test]
fn only_a_few_decoded_pages_are_kept() {
    use model::Images;
    let mut d = model::build::doc(vec![]);
    let mut pages = Vec::new();
    for i in 0..6 {
        d.pages.push(model::Page { i, width: 20, height: 10, ..Default::default() });
        let mut v = Vec::new();
        image::GrayImage::new(20, 10).write_to(&mut std::io::Cursor::new(&mut v), image::ImageFormat::Png).unwrap();
        pages.push(v);
    }
    let e = server::state::Entry::new(d, pages);
    for i in 0..6 {
        assert!(e.page_jpeg(i).is_some());
    }
    assert_eq!(e.cached_pages(), server::state::DECODED_PAGES);
}
