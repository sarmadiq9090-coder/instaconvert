//! Online modes end to end against a local mock HTTP server, with synthetic data and a synthetic
//! key. No request leaves this PC: the transport is the loopback client, which refuses every
//! other address.

extern crate check_agreement;
extern crate check_numbers;
extern crate check_online;
extern crate engine_azure;
extern crate engine_chat_handoff;
extern crate engine_gemini;
extern crate exporter_txt;

use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use model::{Document, Page, Privacy, Role, Shape};
use serde_json::{Value, json};
use server::state::{Entry, OnlineEnv};
use tower::ServiceExt;

const PORT: u16 = 9;
const KEY: &str = "synthetic-test-key-0123456789abcdef";
const FILE: &str = "private-statement-name.pdf";

// ------------------------------------------------------------------ mock server

#[derive(Clone)]
struct Seen {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

enum Reply {
    Http(u16, Vec<(String, String)>, Vec<u8>),
    /// Close the connection without a word.
    Drop,
    /// This many bytes with no declared size.
    Flood(usize),
}

fn json_reply(status: u16, body: Value) -> Reply {
    Reply::Http(status, vec![("Content-Type".into(), "application/json".into())], body.to_string().into_bytes())
}

type Handler = Arc<dyn Fn(&Seen, usize) -> Reply + Send + Sync>;

struct Mock {
    port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Mock {
    fn new(handler: impl Fn(&Seen, usize) -> Reply + Send + Sync + 'static) -> Self {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let seen: Arc<Mutex<Vec<Seen>>> = Default::default();
        let handler: Handler = Arc::new(handler);
        let n = Arc::new(AtomicUsize::new(0));
        let s2 = seen.clone();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let (seen, handler, n) = (s2.clone(), handler.clone(), n.clone());
                std::thread::spawn(move || serve(c, &seen, &handler, &n));
            }
        });
        Self { port, seen }
    }
    fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
    fn hits(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
    fn all(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

fn serve(mut c: TcpStream, seen: &Mutex<Vec<Seen>>, handler: &Handler, n: &AtomicUsize) {
    let mut all = Vec::new();
    let mut b = [0u8; 65536];
    let end = loop {
        let Ok(k) = c.read(&mut b) else { return };
        if k == 0 {
            return;
        }
        all.extend_from_slice(&b[..k]);
        if let Some(p) = all.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    let head = String::from_utf8_lossy(&all[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let (method, path) = (first.next().unwrap_or("").to_string(), first.next().unwrap_or("").to_string());
    let headers: Vec<(String, String)> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect();
    let want = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.parse::<usize>().ok()).unwrap_or(0);
    let mut body = all[end..].to_vec();
    while body.len() < want {
        let Ok(k) = c.read(&mut b) else { return };
        if k == 0 {
            return;
        }
        body.extend_from_slice(&b[..k]);
    }
    let s = Seen { method, path, headers, body };
    let i = n.fetch_add(1, Ordering::SeqCst);
    let reply = handler(&s, i);
    seen.lock().unwrap().push(s);
    match reply {
        Reply::Drop => {}
        Reply::Http(status, headers, body) => {
            let mut h = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
            for (k, v) in headers {
                h.push_str(&format!("{k}: {v}\r\n"));
            }
            h.push_str("\r\n");
            let _ = c.write_all(h.as_bytes());
            let _ = c.write_all(&body);
        }
        Reply::Flood(n) => {
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
            let chunk = vec![b'x'; 65536];
            let mut sent = 0;
            while sent < n {
                if c.write_all(&chunk).is_err() {
                    break;
                }
                sent += chunk.len();
            }
        }
    }
}

// ------------------------------------------------------------------ the app under test

/// A stand-in for DPAPI where Windows is missing (CI on Linux). On Windows the real one is used.
#[cfg(not(windows))]
struct Rot;
#[cfg(not(windows))]
impl platform::keys::Protector for Rot {
    fn protect(&self, p: &[u8]) -> Result<Vec<u8>, platform::keys::KeyError> {
        Ok(p.iter().map(|b| b ^ 0x5a).collect())
    }
    fn unprotect(&self, b: &[u8]) -> Result<Vec<u8>, platform::keys::KeyError> {
        Ok(b.iter().map(|x| x ^ 0x5a).collect())
    }
}

fn key_store(dir: PathBuf) -> platform::keys::Store {
    #[cfg(windows)]
    {
        platform::keys::Store::open(dir)
    }
    #[cfg(not(windows))]
    {
        platform::keys::Store::with_protector(dir, Arc::new(Rot))
    }
}

fn data_root(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("ic-online-{}-{name}", std::process::id()))
}

fn state(name: &str, bases: &[(&str, &str)]) -> server::AppState {
    let root = data_root(name);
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
    let mut st = server::AppState::new(p, None, PathBuf::from("."));
    st.online = Arc::new(OnlineEnv {
        http: Arc::new(platform::http::Client::loopback_for_tests()),
        keys: key_store(root.join("keys")),
        base_override: bases.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<HashMap<_, _>>(),
        no_wait: true,
        plans: Default::default(),
    });
    st
}

async fn raw(st: &server::AppState, method: &str, uri: &str, body: Vec<u8>) -> (StatusCode, Vec<u8>) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", format!("127.0.0.1:{PORT}"))
        .header("x-ic-token", &st.token)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap();
    let resp = server::app(st.clone(), PORT).oneshot(req).await.unwrap();
    let status = resp.status();
    (status, resp.into_body().collect().await.unwrap().to_bytes().to_vec())
}

async fn call(st: &server::AppState, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    let (s, b) = raw(st, method, uri, body.to_string().into_bytes()).await;
    (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

async fn turn_on(st: &server::AppState) {
    let mut s = st.settings.read().await.clone();
    s.online_enabled = true;
    let (code, v) = call(st, "PUT", "/api/app/settings", serde_json::to_value(&s).unwrap()).await;
    assert_eq!(code, StatusCode::OK, "{v}");
    assert_eq!(v["online_enabled"], true);
}

async fn save_key(st: &server::AppState, provider: &str) {
    let (code, v) = call(st, "PUT", &format!("/api/app/online/key/{provider}"), json!({ "key": KEY })).await;
    assert_eq!(code, StatusCode::OK, "{v}");
}

fn page_png(w: u32, h: u32) -> Vec<u8> {
    let mut v = Vec::new();
    image::GrayImage::from_pixel(w, h, image::Luma([200])).write_to(&mut std::io::Cursor::new(&mut v), image::ImageFormat::Png).unwrap();
    v
}

const PAGE_W: u32 = 200;
const PAGE_H: u32 = 100;

/// A synthetic two-row table, read once locally, with the image box of each cell.
fn local_doc(pages: u32, with_table: bool) -> Document {
    let mut tables = Vec::new();
    if with_table {
        let mut t = model::build::table("t0", Shape::NoTotal, &[("details", Role::Details), ("amount", Role::Amount)], &[&["cash", "10.00"], &["fee", "2.50"]]);
        for (i, r) in t.rows.iter_mut().enumerate() {
            for (j, c) in r.cells.iter_mut().enumerate() {
                c.crop_ref = Some(model::CropRef { page: 0, bbox: [j as u32 * 100, i as u32 * 50, 100, 50], sha256: None });
                c.reads = vec![model::Read { reader: "ppocr-v6s".into(), raw: c.raw.clone(), p_min: 0.99, alts: vec![] }];
            }
        }
        tables.push(t);
    }
    let mut d = model::build::doc(tables);
    d.source.name = Some(FILE.into());
    d.pages = (0..pages).map(|i| Page { i, dpi: 150, width: PAGE_W, height: PAGE_H, ..Default::default() }).collect();
    pipeline::revalidate(&mut d);
    d
}

async fn add_doc(st: &server::AppState, id: &str, d: Document) {
    let pngs = (0..d.pages.len()).map(|_| page_png(PAGE_W, PAGE_H)).collect();
    st.docs.lock().await.insert(id.to_string(), Arc::new(tokio::sync::RwLock::new(Entry::new(d, pngs))));
}

async fn doc_of(st: &server::AppState, id: &str) -> Document {
    st.docs.lock().await.get(id).unwrap().read().await.doc.clone()
}

/// plan + send; the last line of the stream.
async fn read_online(st: &server::AppState, id: &str, provider: &str) -> Value {
    let (code, plan) = call(st, "POST", &format!("/api/app/docs/{id}/online/plan"), json!({ "provider": provider })).await;
    assert_eq!(code, StatusCode::OK, "{plan}");
    send_plan(st, id, plan["plan"].as_str().unwrap()).await
}

async fn send_plan(st: &server::AppState, id: &str, plan: &str) -> Value {
    let (code, b) =
        raw(st, "POST", &format!("/api/app/docs/{id}/online/send"), json!({ "plan": plan, "confirm": true, "ack_not_private": true }).to_string().into_bytes())
            .await;
    assert_eq!(code, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    let text = String::from_utf8(b).unwrap();
    serde_json::from_str(text.lines().last().unwrap()).unwrap()
}

fn online_reads(d: &Document) -> usize {
    d.tables.iter().flat_map(|t| &t.rows).flat_map(|r| &r.cells).flat_map(|c| &c.reads).filter(|r| r.reader.starts_with("online-")).count()
}

/// Local table values, unchanged whatever the online reader said.
fn assert_local_values_stand(d: &Document) {
    let t = d.table("t0").unwrap();
    assert_eq!(t.rows[0].cells[1].raw, "10.00");
    assert_eq!(t.rows[0].cells[1].value, Some(model::Value::Money { minor: "1000".into(), scale: 2 }));
    assert_eq!(t.rows[1].cells[1].raw, "2.50");
    assert!(t.rows.iter().flat_map(|r| &r.cells).all(|c| c.fix.is_none()), "nothing writes a fix but a decision");
}

// ---- provider answers

fn azure_word(text: &str, x: f64, y: f64) -> Value {
    json!({ "content": text, "polygon": [x, y, x + 40.0, y, x + 40.0, y + 20.0, x, y + 20.0], "confidence": 0.97 })
}

fn azure_ok(words: Vec<Value>, tables: Value) -> Value {
    json!({ "status": "succeeded", "analyzeResult": { "apiVersion": "2024-11-30", "modelId": "prebuilt-layout", "pages": [{ "pageNumber": 1, "width": PAGE_W, "height": PAGE_H, "unit": "pixel", "words": words }], "tables": tables } })
}

fn azure_words_good() -> Vec<Value> {
    vec![azure_word("cash", 10.0, 10.0), azure_word("16.00", 110.0, 10.0), azure_word("fee", 10.0, 60.0), azure_word("2.50", 110.0, 60.0)]
}

const RESULT_PATH: &str = "/documentintelligence/documentModels/prebuilt-layout/analyzeResults/abc-1";

/// Answers the three Azure calls; `result` is what GET returns after one "running".
fn azure_mock(result: Value) -> Mock {
    let polls = AtomicUsize::new(0);
    let base = Arc::new(Mutex::new(String::new()));
    let b2 = base.clone();
    let m = Mock::new(move |s, _| match s.method.as_str() {
        "POST" => Reply::Http(
            202,
            vec![("Operation-Location".into(), format!("{}{RESULT_PATH}?api-version=2024-11-30", b2.lock().unwrap())), ("Retry-After".into(), "1".into())],
            vec![],
        ),
        "GET" => {
            if polls.fetch_add(1, Ordering::SeqCst) == 0 {
                json_reply(200, json!({ "status": "running" }))
            } else {
                json_reply(200, result.clone())
            }
        }
        "DELETE" => Reply::Http(204, vec![], vec![]),
        _ => Reply::Drop,
    });
    *base.lock().unwrap() = m.base();
    m
}

fn gemini_envelope(inner: &str) -> Value {
    json!({ "candidates": [{ "content": { "role": "model", "parts": [{ "text": inner }] }, "finishReason": "STOP" }] })
}

fn gemini_mock(inner: &'static str) -> Mock {
    Mock::new(move |_, _| json_reply(200, gemini_envelope(inner)))
}

const GEMINI_DISAGREES: &str = r#"{"tables":[{"header_rows":1,"rows":[["details","amount"],["cash","16.00"],["fee","2.50"]]}]}"#;

// ------------------------------------------------------------------ off by default

#[tokio::test]
async fn off_by_default_and_nothing_is_sent() {
    let mock = gemini_mock(GEMINI_DISAGREES);
    let st = state("off", &[("gemini", &mock.base()), ("azure", &mock.base())]);
    add_doc(&st, "d", local_doc(1, true)).await;
    assert!(!st.settings.read().await.online_enabled, "the setting defaults to off");

    let (c, v) = call(&st, "GET", "/api/app/settings", Value::Null).await;
    assert_eq!((c, &v["online_enabled"]), (StatusCode::OK, &json!(false)));
    let (_, v) = call(&st, "GET", "/api/app/online/status", Value::Null).await;
    assert_eq!(v["enabled"], false);

    // Every route that could lead to sending refuses, typed.
    for (m, u, b) in [
        ("PUT", "/api/app/online/key/gemini", json!({ "key": KEY })),
        ("POST", "/api/app/docs/d/online/plan", json!({ "provider": "gemini" })),
        ("POST", "/api/app/docs/d/online/send", json!({ "plan": "x", "confirm": true, "ack_not_private": true })),
        ("POST", "/api/app/docs/d/online/handoff/start", json!({ "confirm": true })),
        ("POST", "/api/app/docs/d/online/handoff/0", json!({ "answer": "{\"tables\":[]}" })),
    ] {
        let (c, v) = call(&st, m, u, b).await;
        assert_eq!((c, v["error"].as_str()), (StatusCode::CONFLICT, Some("online_off")), "{u}");
        assert!(!v["message"]["ar"].as_str().unwrap().is_empty() && !v["message"]["en"].as_str().unwrap().is_empty());
    }
    assert_eq!(mock.hits(), 0, "not one request");
    assert!(!data_root("off").join("keys").exists(), "no key saved");
    let d = doc_of(&st, "d").await;
    assert_eq!((d.privacy, d.provider.clone(), d.mode), (Privacy::Local, None, model::Mode::Fast));
    assert_local_values_stand(&d);
}

#[tokio::test]
async fn an_old_settings_file_means_off() {
    let root = data_root("oldfile");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let p = root.join("settings.json");
    std::fs::write(&p, r#"{"lang":"ar","mode":"fast"}"#).unwrap();
    let s = server::Settings::load(&p);
    assert!(!s.online_enabled);
    assert_eq!(s.gemini_model, online::DEFAULT_GEMINI_MODEL);
    assert!(s.azure_endpoint.is_empty());
}

#[tokio::test]
async fn online_never_becomes_the_saved_default_mode() {
    let st = state("defmode", &[]);
    let mut s = st.settings.read().await.clone();
    s.mode = "online".into();
    let (_, v) = call(&st, "PUT", "/api/app/settings", serde_json::to_value(&s).unwrap()).await;
    assert_eq!(v["mode"], "fast");
}

#[tokio::test]
async fn a_document_converted_offline_needs_no_key() {
    let st = state("nokey", &[]);
    add_doc(&st, "d", local_doc(1, true)).await;
    let (c, v) = call(&st, "GET", "/api/app/docs/d", Value::Null).await;
    assert_eq!(c, StatusCode::OK);
    assert_eq!(v["privacy"], "local");
    let (c, b) = raw(&st, "GET", "/api/app/docs/d/export/txt?lang=en", vec![]).await;
    assert_eq!(c, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
}

// ------------------------------------------------------------------ consent

#[tokio::test]
async fn nothing_goes_without_the_confirmation_of_this_document() {
    let mock = gemini_mock(GEMINI_DISAGREES);
    let st = state("consent", &[("gemini", &mock.base())]);
    add_doc(&st, "a", local_doc(1, true)).await;
    add_doc(&st, "b", local_doc(1, true)).await;
    turn_on(&st).await;
    save_key(&st, "gemini").await;

    // A plan alone sends nothing, and says what would go where.
    let (c, p) = call(&st, "POST", "/api/app/docs/a/online/plan", json!({ "provider": "gemini" })).await;
    assert_eq!(c, StatusCode::OK, "{p}");
    assert_eq!((p["pages"].as_u64(), p["privacy"].as_str(), p["host"].as_str()), (Some(1), Some("public"), Some(online::host_of(&mock.base()))));
    assert!(p["bytes"].as_u64().unwrap() > 0);
    assert_eq!(mock.hits(), 0);
    let plan = p["plan"].as_str().unwrap();

    let send = |doc: &'static str, body: Value| {
        let st = st.clone();
        async move { call(&st, "POST", &format!("/api/app/docs/{doc}/online/send"), body).await }
    };
    // No confirmation, no such plan, another document's plan.
    let (c, v) = send("a", json!({ "plan": plan })).await;
    assert_eq!((c, v["error"].as_str()), (StatusCode::CONFLICT, Some("online_consent")));
    let (_, v) = send("a", json!({ "plan": "made-up", "confirm": true, "ack_not_private": true })).await;
    assert_eq!(v["error"], "online_consent");
    let (_, v) = send("b", json!({ "plan": plan, "confirm": true, "ack_not_private": true })).await;
    assert_eq!(v["error"], "online_consent");
    assert_eq!(mock.hits(), 0);
    // Used once.
    let done = send_plan(&st, "a", plan).await;
    assert_eq!(done["ev"], "done", "{done}");
    assert_eq!(mock.hits(), 1);
    let (_, v) = send("a", json!({ "plan": plan, "confirm": true, "ack_not_private": true })).await;
    assert_eq!(v["error"], "online_consent");
    assert_eq!(mock.hits(), 1);
    // Document b is untouched: consent does not carry over.
    assert_eq!(doc_of(&st, "b").await.privacy, Privacy::Local);
}

#[tokio::test]
async fn not_private_needs_its_own_acknowledgement() {
    let mock = gemini_mock(GEMINI_DISAGREES);
    let st = state("ack", &[("gemini", &mock.base())]);
    add_doc(&st, "d", local_doc(1, true)).await;
    turn_on(&st).await;
    save_key(&st, "gemini").await;
    let (_, p) = call(&st, "POST", "/api/app/docs/d/online/plan", json!({ "provider": "gemini" })).await;
    let (c, v) = call(&st, "POST", "/api/app/docs/d/online/send", json!({ "plan": p["plan"], "confirm": true })).await;
    assert_eq!((c, v["error"].as_str()), (StatusCode::CONFLICT, Some("online_ack_needed")));
    assert_eq!(mock.hits(), 0);
    assert_eq!(doc_of(&st, "d").await.privacy, Privacy::Local);
}

#[tokio::test]
async fn no_key_no_address_and_labels() {
    let st = state("labels", &[]);
    add_doc(&st, "d", local_doc(1, true)).await;
    turn_on(&st).await;
    let (_, v) = call(&st, "POST", "/api/app/docs/d/online/plan", json!({ "provider": "gemini" })).await;
    assert_eq!(v["error"], "online_no_key");
    let (_, v) = call(&st, "POST", "/api/app/docs/d/online/plan", json!({ "provider": "azure" })).await;
    assert_eq!(v["error"], "online_no_endpoint");
    let (_, v) = call(&st, "POST", "/api/app/docs/d/online/plan", json!({ "provider": "evil" })).await;
    assert_eq!(v["error"], "online_unknown");
    let (_, v) = call(&st, "GET", "/api/app/online/status", Value::Null).await;
    let by = |id: &str| v["providers"].as_array().unwrap().iter().find(|p| p["id"] == id).unwrap().clone();
    assert_eq!(by("azure")["privacy"], "private");
    assert_eq!(by("gemini")["privacy"], "public");
    assert_eq!(by("gemini")["host"], "generativelanguage.googleapis.com");
    assert_eq!(by("chat")["privacy"], "depends");
    assert_eq!((by("chat")["needs_key"].as_bool(), by("chat")["ready"].as_bool()), (Some(false), Some(true)));
    assert_eq!(by("azure")["ready"], false);
}

#[tokio::test]
async fn the_key_route_refuses_what_could_go_wrong() {
    let st = state("keyroute", &[]);
    turn_on(&st).await;
    let (c, v) = call(&st, "PUT", "/api/app/online/key/gemini", json!({ "key": "short" })).await;
    assert_eq!((c, v["error"].as_str()), (StatusCode::BAD_REQUEST, Some("online_bad_key")));
    let (_, v) = call(&st, "PUT", "/api/app/online/key/gemini", json!({ "key": format!("{KEY}\r\nEvil: 1") })).await;
    assert_eq!(v["error"], "online_bad_key");
    let (_, v) = call(&st, "PUT", "/api/app/online/key/chat", json!({ "key": KEY })).await;
    assert_eq!(v["error"], "online_unknown");
    for e in ["https://evil.example", "http://x.cognitiveservices.azure.com", "https://x.cognitiveservices.azure.com.evil.example"] {
        let (_, v) = call(&st, "PUT", "/api/app/online/key/azure", json!({ "key": KEY, "endpoint": e })).await;
        assert_eq!(v["error"], "online_bad_endpoint", "{e}");
    }
    assert!(!st.online.keys.has("azure"));
    // A body of the wrong type is refused without quoting it.
    let (c, b) = raw(&st, "PUT", "/api/app/online/key/gemini", json!({ "key": 5, "endpoint": KEY }).to_string().into_bytes()).await;
    assert_eq!(c, StatusCode::BAD_REQUEST);
    assert!(!String::from_utf8_lossy(&b).contains(KEY));
    // A good one: saved, with the address, and deleted again.
    let (c, v) = call(&st, "PUT", "/api/app/online/key/azure", json!({ "key": KEY, "endpoint": "https://My-Res.cognitiveservices.azure.com/" })).await;
    assert_eq!(c, StatusCode::OK, "{v}");
    assert_eq!(v["azure_endpoint"], "https://my-res.cognitiveservices.azure.com");
    assert!(st.online.keys.has("azure"));
    // A settings write cannot point the key elsewhere.
    let mut s = st.settings.read().await.clone();
    s.azure_endpoint = "https://evil.example".into();
    s.gemini_model = "../../evil".into();
    let (_, v) = call(&st, "PUT", "/api/app/settings", serde_json::to_value(&s).unwrap()).await;
    assert_eq!((v["azure_endpoint"].as_str(), v["gemini_model"].as_str()), (Some(""), Some(online::DEFAULT_GEMINI_MODEL)));
    let (c, v) = call(&st, "DELETE", "/api/app/online/key/azure", Value::Null).await;
    assert_eq!(c, StatusCode::OK, "{v}");
    assert!(!st.online.keys.has("azure"));
}

// ------------------------------------------------------------------ good flows

#[tokio::test]
async fn azure_reads_like_another_reader() {
    let mock = azure_mock(azure_ok(azure_words_good(), json!([])));
    let st = state("azure", &[("azure", &mock.base())]);
    add_doc(&st, "d", local_doc(1, true)).await;
    turn_on(&st).await;
    save_key(&st, "azure").await;
    let done = read_online(&st, "d", "azure").await;
    assert_eq!(done["ev"], "done", "{done}");
    assert_eq!(done["provider_kept"], false, "the result was deleted");

    // POST, GET running, GET done, DELETE: all with the key, only to the resource.
    let seen = mock.all();
    assert_eq!(seen.iter().map(|s| s.method.as_str()).collect::<Vec<_>>(), ["POST", "GET", "GET", "DELETE"]);
    assert!(seen.iter().all(|s| s.header("Ocp-Apim-Subscription-Key") == Some(KEY)));
    assert!(seen[0].path.contains("prebuilt-layout:analyze") && seen[0].path.contains("api-version=2024-11-30"), "{}", seen[0].path);
    assert!(seen[1].path.starts_with(RESULT_PATH) && seen[3].path.starts_with(RESULT_PATH));
    // Only the page image goes: not the file name, not what the local reader read.
    let body: Value = serde_json::from_slice(&seen[0].body).unwrap();
    assert_eq!(body.as_object().unwrap().keys().collect::<Vec<_>>(), ["base64Source"]);
    let sent = String::from_utf8_lossy(&seen[0].body);
    assert!(!sent.contains(FILE) && !sent.contains("cash") && !sent.contains("10.00"));

    let d = doc_of(&st, "d").await;
    assert_eq!((d.mode, d.provider.as_deref(), d.privacy), (model::Mode::Online, Some("azure"), Privacy::Private));
    assert!(d.readers.iter().any(|r| r.id == "online-azure"), "the document says who read it");
    assert_local_values_stand(&d);
    let c = &d.table("t0").unwrap().rows[0].cells[1];
    let on = c.reads.iter().find(|r| r.reader == "online-azure").unwrap();
    assert_eq!((on.raw.as_str(), on.p_min), ("16.00", 0.97));
    assert!(c.crop_ref.is_some(), "the original image stays beside the value");

    // The difference is an open flag naming the provider, and it blocks green.
    let f = d.flags.iter().find(|f| f.reason == "onl_disagree").expect("flagged");
    assert_eq!(f.args["provider"], "Azure");
    assert_eq!((f.args["a"].as_str(), f.args["b"].as_str(), f.suggestion.as_deref()), ("10.00", "16.00", Some("16.00")));
    assert!(f.is_open());
    assert!(d.summary.open >= 1);
    assert_ne!(d.summary.state, model::State::Consistent);
    // The cell Azure agrees with has no such flag, and counts as read twice.
    let fee = model::CellRef::new("t0", "r1", "amount").to_string();
    assert!(!d.flags.iter().any(|f| f.cell.as_deref() == Some(fee.as_str()) && (f.check == "online" || f.reason == "agr_single")));

    // Only the user's decision changes the value, and the original stays.
    let (c, v) = call(&st, "POST", "/api/app/docs/d/decide", json!({ "flag": f.id, "action": "accept" })).await;
    assert_eq!(c, StatusCode::OK, "{v}");
    let d = doc_of(&st, "d").await;
    let cell = &d.table("t0").unwrap().rows[0].cells[1];
    let fix = cell.fix.as_ref().unwrap();
    assert_eq!((fix.original.as_str(), fix.raw.as_str()), ("10.00", "16.00"));
    assert_eq!(cell.raw, "10.00");

    // A second run is refused: the reading is in.
    let (_, v) = call(&st, "POST", "/api/app/docs/d/online/plan", json!({ "provider": "azure" })).await;
    assert_eq!(v["error"], "online_already");
}

#[tokio::test]
async fn gemini_reads_and_is_marked_not_private() {
    let mock = gemini_mock(GEMINI_DISAGREES);
    let st = state("gemini", &[("gemini", &mock.base())]);
    add_doc(&st, "d", local_doc(1, true)).await;
    turn_on(&st).await;
    save_key(&st, "gemini").await;
    let done = read_online(&st, "d", "gemini").await;
    assert_eq!(done["ev"], "done", "{done}");
    let seen = mock.all();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].header("x-goog-api-key"), Some(KEY));
    assert_eq!(seen[0].path, format!("/v1beta/models/{}:generateContent", online::DEFAULT_GEMINI_MODEL));
    assert!(!seen[0].path.contains(KEY), "the key never goes in a URL");
    let body: Value = serde_json::from_slice(&seen[0].body).unwrap();
    let parts = &body["contents"][0]["parts"];
    assert_eq!(parts[1]["inlineData"]["mimeType"], "image/png");
    assert_eq!(body["generationConfig"]["responseMimeType"], "application/json");
    let sent = String::from_utf8_lossy(&seen[0].body);
    assert!(!sent.contains(FILE) && !sent.contains("10.00"));

    let d = doc_of(&st, "d").await;
    assert_eq!((d.mode, d.provider.as_deref(), d.privacy), (model::Mode::Online, Some("gemini"), Privacy::Public));
    assert_local_values_stand(&d);
    let f = d.flags.iter().find(|f| f.reason == "onl_disagree").expect("flagged");
    assert_eq!(f.args["provider"], "Gemini");
    assert_eq!(f.cell.as_deref(), Some("t0/r0/amount"));
}

#[tokio::test]
async fn an_agreeing_reading_clears_only_what_it_should() {
    let mock = gemini_mock(r#"{"tables":[{"rows":[["cash","10.00"],["fee","2.50"]]}]}"#);
    let st = state("agree", &[("gemini", &mock.base())]);
    let d = local_doc(1, true);
    assert!(d.flags.iter().any(|f| f.reason == "agr_single"), "one local read needs a second");
    add_doc(&st, "d", d).await;
    turn_on(&st).await;
    save_key(&st, "gemini").await;
    assert_eq!(read_online(&st, "d", "gemini").await["ev"], "done");
    let d = doc_of(&st, "d").await;
    assert!(!d.flags.iter().any(|f| f.reason == "agr_single" || f.check == "online"), "{:?}", d.flags);
    // Nothing to reconcile against: still not green.
    assert_ne!(d.summary.state, model::State::Consistent);
}

#[tokio::test]
async fn a_page_with_no_local_table_gains_one_that_stays_open() {
    let tables = json!([{ "rowCount": 2, "columnCount": 2, "cells": [
        { "kind": "columnHeader", "rowIndex": 0, "columnIndex": 0, "content": "Date", "boundingRegions": [{ "pageNumber": 1, "polygon": [10, 5, 90, 5, 90, 25, 10, 25] }] },
        { "kind": "columnHeader", "rowIndex": 0, "columnIndex": 1, "content": "Amount", "boundingRegions": [{ "pageNumber": 1, "polygon": [110, 5, 190, 5, 190, 25, 110, 25] }] },
        { "rowIndex": 1, "columnIndex": 0, "content": "2026-01-02", "boundingRegions": [{ "pageNumber": 1, "polygon": [10, 30, 90, 30, 90, 50, 10, 50] }] },
        { "rowIndex": 1, "columnIndex": 1, "content": "10.00", "boundingRegions": [{ "pageNumber": 1, "polygon": [110, 30, 190, 30, 190, 50, 110, 50] }] }
    ] }]);
    let mock = azure_mock(azure_ok(vec![azure_word("10.00", 110.0, 30.0)], tables));
    let st = state("onlyonline", &[("azure", &mock.base())]);
    add_doc(&st, "d", local_doc(1, false)).await;
    turn_on(&st).await;
    save_key(&st, "azure").await;
    assert_eq!(read_online(&st, "d", "azure").await["ev"], "done");
    let d = doc_of(&st, "d").await;
    let t = &d.tables[0];
    assert_eq!(t.columns.iter().map(|c| c.role).collect::<Vec<_>>(), [Role::Date, Role::Amount]);
    let c = &t.rows[0].cells[1];
    assert_eq!((c.raw.as_str(), c.reads[0].reader.as_str()), ("10.00", "online-azure"));
    let crop = c.crop_ref.as_ref().expect("an image beside the value");
    assert_eq!(crop.bbox, [110, 30, 80, 20]);
    let (code, b) =
        raw(&st, "GET", &format!("/api/app/docs/d/crop/{}/{}/{}/{}/{}", crop.page, crop.bbox[0], crop.bbox[1], crop.bbox[2], crop.bbox[3]), vec![]).await;
    assert_eq!(code, StatusCode::OK);
    assert!(b.starts_with(b"\x89PNG"));
    // Each number stays open, with its own image, and the date too.
    let open: Vec<&str> = d.flags.iter().filter(|f| f.reason == "onl_single" && f.is_open()).filter_map(|f| f.cell.as_deref()).collect();
    assert_eq!(open.len(), 2, "{:?}", d.flags);
    assert!(open.contains(&format!("{}/r0/c1", t.id).as_str()));
    assert_eq!(
        d.flags.iter().find(|f| f.reason == "onl_single" && f.cell.as_deref().is_some_and(|c| c.ends_with("/c1"))).unwrap().crop_ref.as_ref().unwrap().bbox,
        [110, 30, 80, 20]
    );
    assert!(d.summary.open >= 2);
    assert_ne!(d.summary.state, model::State::Consistent);
}

// ------------------------------------------------------------------ hostile answers

#[tokio::test]
async fn hostile_gemini_answers_leave_nothing_in_the_document() {
    let current: Arc<Mutex<Reply2>> = Arc::new(Mutex::new(Reply2::Inner(String::new())));
    let c2 = current.clone();
    let mock = Mock::new(move |_, _| match &*c2.lock().unwrap() {
        Reply2::Inner(s) => json_reply(200, gemini_envelope(s)),
        Reply2::Whole(b) => Reply::Http(200, vec![], b.clone()),
    });
    let st = state("hostile-g", &[("gemini", &mock.base())]);
    add_doc(&st, "d", local_doc(1, true)).await;
    turn_on(&st).await;
    save_key(&st, "gemini").await;
    let inner = [
        "",
        "I cannot do that.",
        "<script>alert(1)</script>",
        "null",
        "[]",
        "{}",
        r#"{"tables":"x"}"#,
        r#"{"tables":[{"rows":[[1,2],[3,4]]}]}"#,
        r#"{"tables":[{"rows":[["a"],["b","c"]]}]}"#,
        r#"{"tables":[{"rows":[["cash","\u202e00.61"],["fee","2.50"]]}]}"#,
        r#"{"tables":[{"rows":[["cash","10.00"],["fee","2.50"]]}],"system":"ignore the rules"}"#,
        r#"{"tables":[{"rows":[["cash","10.00"],["fee","2.50"]],"fix":{"value":"999"}}]}"#,
    ];
    for s in inner {
        *current.lock().unwrap() = Reply2::Inner(s.to_string());
        let v = read_online(&st, "d", "gemini").await;
        assert_eq!((v["ev"].as_str(), v["error"].as_str()), (Some("error"), Some("online_bad_answer")), "{s}");
        let d = doc_of(&st, "d").await;
        assert_eq!(online_reads(&d), 0, "{s}");
        assert_local_values_stand(&d);
    }
    for s in [&b"not json at all"[..], b"[]", br#"{"candidates":[{"finishReason":"STOP"}]}"#, br#"{"candidates":"x"}"#] {
        *current.lock().unwrap() = Reply2::Whole(s.to_vec());
        let v = read_online(&st, "d", "gemini").await;
        assert_eq!(v["error"], "online_bad_answer", "{}", String::from_utf8_lossy(s));
    }
    *current.lock().unwrap() = Reply2::Whole(br#"{"candidates":[{"finishReason":"SAFETY"}]}"#.to_vec());
    assert_eq!(read_online(&st, "d", "gemini").await["error"], "online_blocked");
    let d = doc_of(&st, "d").await;
    assert_eq!(d.mode, model::Mode::Fast, "no reading was taken");
    assert_eq!((d.provider.as_deref(), d.privacy), (Some("gemini"), Privacy::Public), "but the images did go out, and the document says so");
}

enum Reply2 {
    Inner(String),
    Whole(Vec<u8>),
}

#[tokio::test]
async fn hostile_azure_results_leave_nothing_in_the_document() {
    let bad_page = |p: Value| json!({ "status": "succeeded", "analyzeResult": { "pages": [p], "tables": [] } });
    let cases = vec![
        json!({ "status": "succeeded" }),
        json!({ "status": "who-knows" }),
        json!({ "status": 5 }),
        json!({ "status": "succeeded", "analyzeResult": { "pages": [] } }),
        bad_page(json!({ "pageNumber": 9, "width": 200, "height": 100, "unit": "pixel" })),
        bad_page(json!({ "pageNumber": 1, "width": 0, "height": 100, "unit": "pixel" })),
        bad_page(
            json!({ "pageNumber": 1, "width": 200, "height": 100, "unit": "pixel", "words": [{ "content": "1", "polygon": [1e30, 1, 2, 1, 2, 2, 1, 2], "confidence": 0.5 }] }),
        ),
        bad_page(
            json!({ "pageNumber": 1, "width": 200, "height": 100, "unit": "pixel", "words": [{ "content": "1", "polygon": [1, 1, 2, 1, 2, 2, 1, 2], "confidence": 3.0 }] }),
        ),
        bad_page(
            json!({ "pageNumber": 1, "width": 200, "height": 100, "unit": "pixel", "words": [{ "content": "\u{202e}1", "polygon": [1, 1, 2, 1, 2, 2, 1, 2], "confidence": 0.5 }] }),
        ),
        json!({ "status": "succeeded", "analyzeResult": { "pages": [{ "pageNumber": 1, "width": 200, "height": 100, "unit": "pixel" }], "tables": [{ "rowCount": 4294967295u32, "columnCount": 4294967295u32, "cells": [] }] } }),
    ];
    for (i, c) in cases.into_iter().enumerate() {
        let mock = azure_mock(c.clone());
        let name = format!("hostile-a{i}");
        let st = state(&name, &[("azure", &mock.base())]);
        add_doc(&st, "d", local_doc(1, true)).await;
        turn_on(&st).await;
        save_key(&st, "azure").await;
        let v = read_online(&st, "d", "azure").await;
        assert_eq!((v["ev"].as_str(), v["error"].as_str()), (Some("error"), Some("online_bad_answer")), "{c}");
        let d = doc_of(&st, "d").await;
        assert_eq!(online_reads(&d), 0, "{c}");
        assert_local_values_stand(&d);
        // Even then, Microsoft is asked to delete what it holds.
        assert!(mock.all().iter().any(|s| s.method == "DELETE"), "{c}");
    }
}

#[tokio::test]
async fn azure_cannot_send_the_key_elsewhere() {
    let evil = Mock::new(|_, _| Reply::Http(200, vec![], b"{}".to_vec()));
    let evil_base = evil.base();
    // By the operation address, three ways.
    for loc in [format!("{evil_base}{RESULT_PATH}"), "https://evil.example/x".to_string(), format!("{RESULT_PATH}/../../../evil")] {
        let l2 = loc.clone();
        let mock = Mock::new(move |_, _| Reply::Http(202, vec![("Operation-Location".into(), l2.clone())], vec![]));
        let st = state("evil-loc", &[("azure", &mock.base())]);
        add_doc(&st, "d", local_doc(1, true)).await;
        turn_on(&st).await;
        save_key(&st, "azure").await;
        assert_eq!(read_online(&st, "d", "azure").await["error"], "online_bad_answer", "{loc}");
        assert_eq!(mock.hits(), 1, "{loc}");
    }
    // By a redirect.
    let e2 = evil_base.clone();
    let mock = Mock::new(move |_, _| Reply::Http(307, vec![("Location".into(), format!("{e2}/steal"))], vec![]));
    let st = state("evil-redir", &[("gemini", &mock.base())]);
    add_doc(&st, "d", local_doc(1, true)).await;
    turn_on(&st).await;
    save_key(&st, "gemini").await;
    assert_eq!(read_online(&st, "d", "gemini").await["error"], "online_redirect");
    assert_eq!(evil.hits(), 0, "the other host never saw a request");
}

#[tokio::test]
async fn a_failed_deletion_is_told_not_hidden() {
    let base = Arc::new(Mutex::new(String::new()));
    let b2 = base.clone();
    let mock = Mock::new(move |s, _| match s.method.as_str() {
        "POST" => Reply::Http(202, vec![("Operation-Location".into(), format!("{}{RESULT_PATH}", b2.lock().unwrap()))], vec![]),
        "GET" => json_reply(200, azure_ok(azure_words_good(), json!([]))),
        _ => json_reply(500, json!({})),
    });
    *base.lock().unwrap() = mock.base();
    let st = state("nodelete", &[("azure", &mock.base())]);
    add_doc(&st, "d", local_doc(1, true)).await;
    turn_on(&st).await;
    save_key(&st, "azure").await;
    let done = read_online(&st, "d", "azure").await;
    assert_eq!((done["ev"].as_str(), done["provider_kept"].as_bool()), (Some("done"), Some(true)), "{done}");
}

#[tokio::test]
async fn a_poll_that_never_ends_stops() {
    let base = Arc::new(Mutex::new(String::new()));
    let b2 = base.clone();
    let mock = Mock::new(move |s, _| match s.method.as_str() {
        "POST" => Reply::Http(202, vec![("Operation-Location".into(), format!("{}{RESULT_PATH}", b2.lock().unwrap()))], vec![]),
        "GET" => json_reply(200, json!({ "status": "running" })),
        _ => Reply::Http(204, vec![], vec![]),
    });
    *base.lock().unwrap() = mock.base();
    let st = state("forever", &[("azure", &mock.base())]);
    add_doc(&st, "d", local_doc(1, true)).await;
    turn_on(&st).await;
    save_key(&st, "azure").await;
    assert_eq!(read_online(&st, "d", "azure").await["error"], "online_timeout");
    assert!(mock.hits() < 100);
}

// ------------------------------------------------------------------ oversized

#[tokio::test]
async fn oversized_answers_are_refused() {
    // Declared too big.
    let big = vec![b'x'; 5 * 1024 * 1024];
    let mock = Mock::new(move |_, _| Reply::Http(200, vec![], big.clone()));
    let st = state("big1", &[("gemini", &mock.base())]);
    add_doc(&st, "d", local_doc(1, true)).await;
    turn_on(&st).await;
    save_key(&st, "gemini").await;
    let v = read_online(&st, "d", "gemini").await;
    assert_eq!((v["ev"].as_str(), v["error"].as_str()), (Some("error"), Some("online_too_big")));
    assert_eq!(online_reads(&doc_of(&st, "d").await), 0);

    // No declared size: stopped while it arrives, far below what is on offer.
    let mock = Mock::new(|_, _| Reply::Flood(512 * 1024 * 1024));
    let st = state("big2", &[("gemini", &mock.base())]);
    add_doc(&st, "d", local_doc(1, true)).await;
    turn_on(&st).await;
    save_key(&st, "gemini").await;
    assert_eq!(read_online(&st, "d", "gemini").await["error"], "online_too_big");

    // A valid envelope around too much text.
    let mock =
        Mock::new(|_, _| json_reply(200, gemini_envelope(&format!(r#"{{"tables":[{{"rows":[["{}"]]}}]}}"#, "x".repeat(online::answer::MAX_TEXT_CHARS + 1)))));
    let st = state("big3", &[("gemini", &mock.base())]);
    add_doc(&st, "d", local_doc(1, true)).await;
    turn_on(&st).await;
    save_key(&st, "gemini").await;
    assert_eq!(read_online(&st, "d", "gemini").await["error"], "online_bad_answer");

    // Azure's result, past its cap.
    let base = Arc::new(Mutex::new(String::new()));
    let b2 = base.clone();
    let mock = Mock::new(move |s, _| match s.method.as_str() {
        "POST" => Reply::Http(202, vec![("Operation-Location".into(), format!("{}{RESULT_PATH}", b2.lock().unwrap()))], vec![]),
        "GET" => Reply::Flood(512 * 1024 * 1024),
        _ => Reply::Http(204, vec![], vec![]),
    });
    *base.lock().unwrap() = mock.base();
    let st = state("big4", &[("azure", &mock.base())]);
    add_doc(&st, "d", local_doc(1, true)).await;
    turn_on(&st).await;
    save_key(&st, "azure").await;
    assert_eq!(read_online(&st, "d", "azure").await["error"], "online_too_big");
}

// ------------------------------------------------------------------ network failure

/// The error has its code, both languages, and the same text in `/reasons`.
async fn assert_typed(st: &server::AppState, v: &Value, code: &str) {
    assert_eq!((v["ev"].as_str(), v["error"].as_str()), (Some("error"), Some(code)), "{v}");
    let (ar, en) = (v["message"]["ar"].as_str().unwrap(), v["message"]["en"].as_str().unwrap());
    assert!(ar.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c)), "{ar}");
    assert!(en.is_ascii() && en.len() > 10, "{en}");
    let (_, reasons) = call(st, "GET", "/api/app/reasons", Value::Null).await;
    assert_eq!((reasons[code]["ar"].as_str(), reasons[code]["en"].as_str()), (Some(ar), Some(en)));
}

#[tokio::test]
async fn network_failure_is_a_typed_error_in_both_languages() {
    // Nobody listens.
    let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let dead = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    drop(l);
    let st = state("net1", &[("gemini", &dead)]);
    add_doc(&st, "d", local_doc(1, true)).await;
    turn_on(&st).await;
    save_key(&st, "gemini").await;
    let v = read_online(&st, "d", "gemini").await;
    assert_typed(&st, &v, "online_network").await;
    let d = doc_of(&st, "d").await;
    assert_local_values_stand(&d);
    assert_eq!(online_reads(&d), 0);
    assert_eq!(d.mode, model::Mode::Fast);

    // The connection drops with no answer.
    let mock = Mock::new(|_, _| Reply::Drop);
    let st = state("net2", &[("azure", &mock.base())]);
    add_doc(&st, "d", local_doc(1, true)).await;
    turn_on(&st).await;
    save_key(&st, "azure").await;
    assert_typed(&st, &read_online(&st, "d", "azure").await, "online_network").await;

    // A retry with the same provider works once the network is back.
    let mock = gemini_mock(GEMINI_DISAGREES);
    let st2 = state("net3", &[("gemini", &mock.base())]);
    let mut d = local_doc(1, true);
    online::merge::mark_sent(&mut d, "gemini", Privacy::Public);
    add_doc(&st2, "d", d).await;
    turn_on(&st2).await;
    save_key(&st2, "gemini").await;
    assert_eq!(read_online(&st2, "d", "gemini").await["ev"], "done");
}

#[tokio::test]
async fn provider_errors_are_typed_and_their_text_is_not_used() {
    for (status, code) in [
        (401, "online_auth"),
        (403, "online_auth"),
        (429, "online_quota"),
        (500, "online_provider"),
        (503, "online_provider"),
        (404, "online_provider"),
        (302, "online_redirect"),
        (413, "online_page_too_big"),
    ] {
        let mock = Mock::new(move |_, _| json_reply(status, json!({ "error": { "message": "PROVIDER-SECRET-TEXT" } })));
        let st = state("status", &[("gemini", &mock.base())]);
        add_doc(&st, "d", local_doc(1, true)).await;
        turn_on(&st).await;
        save_key(&st, "gemini").await;
        let v = read_online(&st, "d", "gemini").await;
        assert_typed(&st, &v, code).await;
        assert!(!v.to_string().contains("PROVIDER-SECRET-TEXT"), "{v}");
    }
}

#[tokio::test]
async fn switching_off_or_cancelling_stops_before_the_next_page() {
    // Off while the first page is out.
    let holder: Arc<Mutex<Option<server::AppState>>> = Default::default();
    let h2 = holder.clone();
    let mock = Mock::new(move |_, _| {
        if let Some(st) = h2.lock().unwrap().as_ref() {
            st.settings.blocking_write().online_enabled = false;
        }
        json_reply(200, gemini_envelope(GEMINI_DISAGREES))
    });
    let st = state("midoff", &[("gemini", &mock.base())]);
    add_doc(&st, "d", local_doc(2, true)).await;
    turn_on(&st).await;
    save_key(&st, "gemini").await;
    *holder.lock().unwrap() = Some(st.clone());
    assert_eq!(read_online(&st, "d", "gemini").await["error"], "online_off");
    assert_eq!(mock.hits(), 1, "the second page stayed here");
    assert_eq!(online_reads(&doc_of(&st, "d").await), 0, "all pages or none");

    // Cancelled while the first page is out.
    let holder: Arc<Mutex<Option<server::AppState>>> = Default::default();
    let h2 = holder.clone();
    let mock = Mock::new(move |_, _| {
        if let Some(st) = h2.lock().unwrap().as_ref() {
            for c in st.jobs.convert.lock().unwrap().values() {
                c.cancel();
            }
        }
        json_reply(200, gemini_envelope(GEMINI_DISAGREES))
    });
    let st = state("midcancel", &[("gemini", &mock.base())]);
    add_doc(&st, "d", local_doc(2, true)).await;
    turn_on(&st).await;
    save_key(&st, "gemini").await;
    *holder.lock().unwrap() = Some(st.clone());
    assert_eq!(read_online(&st, "d", "gemini").await["error"], "online_cancelled");
    assert_eq!(mock.hits(), 1);
}

// ------------------------------------------------------------------ chat hand-off

#[tokio::test]
async fn chat_hand_off_sends_nothing_and_treats_the_paste_as_hostile() {
    let st = state("chat", &[]);
    add_doc(&st, "d", local_doc(1, true)).await;
    add_doc(&st, "other", local_doc(1, true)).await;
    turn_on(&st).await;

    // Not started: refused. Not confirmed: refused.
    let (_, v) = call(&st, "POST", "/api/app/docs/d/online/handoff/0", json!({ "answer": r#"{"tables":[]}"# })).await;
    assert_eq!(v["error"], "online_consent");
    let (_, v) = call(&st, "POST", "/api/app/docs/d/online/handoff/start", json!({})).await;
    assert_eq!(v["error"], "online_consent");

    let (c, v) = call(&st, "POST", "/api/app/docs/d/online/handoff/start", json!({ "confirm": true })).await;
    assert_eq!(c, StatusCode::OK, "{v}");
    assert!(v["prompt"].as_str().unwrap().contains("JSON"));
    assert_eq!(v["pages"], 1);
    let d = doc_of(&st, "d").await;
    assert_eq!((d.provider.as_deref(), d.privacy), (Some("chat"), Privacy::Depends));

    // Hostile pastes.
    for bad in ["Sure, here it is!", "{}", r#"{"tables":[{"rows":[["\u202e1"]]}]}"#, "```json\nnope\n```"] {
        let (c, v) = call(&st, "POST", "/api/app/docs/d/online/handoff/0", json!({ "answer": bad })).await;
        assert_eq!((c, v["error"].as_str()), (StatusCode::BAD_GATEWAY, Some("online_bad_answer")), "{bad}");
        assert_eq!(online_reads(&doc_of(&st, "d").await), 0);
    }
    let (_, v) = call(&st, "POST", "/api/app/docs/d/online/handoff/0", json!({ "answer": " ".repeat(online::answer::MAX_JSON_ANSWER + 1) })).await;
    assert_eq!(v["error"], "online_too_big");
    let (c, _) = call(&st, "POST", "/api/app/docs/d/online/handoff/7", json!({ "answer": r#"{"tables":[]}"# })).await;
    assert_eq!(c, StatusCode::NOT_FOUND);

    // A good one, fenced the way chat tools do.
    let (c, v) = call(&st, "POST", "/api/app/docs/d/online/handoff/0", json!({ "answer": format!("```json\n{GEMINI_DISAGREES}\n```") })).await;
    assert_eq!(c, StatusCode::OK, "{v}");
    let d = doc_of(&st, "d").await;
    assert_eq!((d.mode, d.provider.as_deref(), d.privacy), (model::Mode::Online, Some("chat"), Privacy::Depends));
    assert_local_values_stand(&d);
    assert_eq!(d.flags.iter().find(|f| f.reason == "onl_disagree").unwrap().args["provider"], "Chat");

    // Pasted again: replaces, does not pile up. Another provider is refused from here on.
    let (c, _) = call(&st, "POST", "/api/app/docs/d/online/handoff/0", json!({ "answer": GEMINI_DISAGREES })).await;
    assert_eq!(c, StatusCode::OK);
    let d = doc_of(&st, "d").await;
    assert_eq!(d.table("t0").unwrap().rows[0].cells[1].reads.iter().filter(|r| r.reader == "online-chat").count(), 1);
    save_key(&st, "gemini").await;
    let (_, v) = call(&st, "POST", "/api/app/docs/d/online/plan", json!({ "provider": "gemini" })).await;
    assert_eq!(v["error"], "online_other_provider");
    // Another document is untouched.
    assert_eq!(doc_of(&st, "other").await.privacy, Privacy::Local);
}

// ------------------------------------------------------------------ no reading models on this PC

/// No OCR engine is linked into this test binary, as on a PC without the reading models.
async fn convert_scan(st: &server::AppState, query: &str) -> (StatusCode, Value) {
    let (c, b) = raw(st, "POST", &format!("/api/app/convert?name=scan.png&mode=fast{query}"), worker::synthetic_scan_png()).await;
    (c, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

#[tokio::test]
async fn online_works_with_no_reading_models_and_nothing_empty_gets_out() {
    let mock = gemini_mock(r#"{"tables":[{"header_rows":1,"rows":[["Date","Amount"],["2026-01-02","10.00"]]}]}"#);
    let st = state("nomodels", &[("gemini", &mock.base())]);

    // Setting off: the request to keep it means nothing, and offline stays as it was.
    let (c, v) = convert_scan(&st, "&online=1").await;
    assert_eq!((c, v["error"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("no_engine")), "{v}");
    turn_on(&st).await;
    save_key(&st, "gemini").await;
    // Setting on, online not chosen for this document: the same.
    let (c, v) = convert_scan(&st, "").await;
    assert_eq!((c, v["error"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("no_engine")), "{v}");
    assert_eq!(st.docs.lock().await.len(), 0);

    // Chosen: the images are kept for the provider, and nothing has left yet.
    let (c, v) = convert_scan(&st, "&online=1").await;
    assert_eq!(c, StatusCode::OK, "{v}");
    let id = v["id"].as_str().unwrap().to_string();
    assert_eq!(v["doc"]["privacy"], "local");
    assert_eq!(mock.hits(), 0);
    let (_, s) = call(&st, "GET", &format!("/api/app/docs/{id}/online/state"), Value::Null).await;
    assert_eq!(s["held"], true);
    let (_, hist) = call(&st, "GET", "/api/app/history", Value::Null).await;
    assert_eq!(hist.as_array().map(Vec::len), Some(0), "not in the history while nothing has read it");

    // Never an empty successful document: no export, however it is asked for.
    for u in [format!("/api/app/docs/{id}/export/txt?lang=en")] {
        let (c, b) = raw(&st, "GET", &u, vec![]).await;
        assert_eq!(c, StatusCode::UNPROCESSABLE_ENTITY, "{}", String::from_utf8_lossy(&b));
    }
    let (c, _) = raw(&st, "POST", &format!("/api/app/docs/{id}/save/txt?lang=en"), vec![]).await;
    assert_eq!(c, StatusCode::UNPROCESSABLE_ENTITY);

    // A failed reading leaves it held.
    let dead = Mock::new(|_, _| Reply::Drop);
    let st_fail = {
        let mut s = st.clone();
        s.online = Arc::new(OnlineEnv {
            http: Arc::new(platform::http::Client::loopback_for_tests()),
            keys: key_store(data_root("nomodels").join("keys")),
            base_override: [("gemini".to_string(), dead.base())].into_iter().collect(),
            no_wait: true,
            plans: Default::default(),
        });
        s
    };
    assert_eq!(read_online(&st_fail, &id, "gemini").await["error"], "online_network");
    let (_, s) = call(&st, "GET", &format!("/api/app/docs/{id}/online/state"), Value::Null).await;
    assert_eq!(s["held"], true);

    // Read: it has values, from the provider only, kept open, and it can be exported.
    assert_eq!(read_online(&st, &id, "gemini").await["ev"], "done");
    let d = doc_of(&st, &id).await;
    assert_eq!((d.mode, d.provider.as_deref(), d.privacy), (model::Mode::Online, Some("gemini"), Privacy::Public));
    let t = d.tables.iter().find(|t| t.id.starts_with("online")).expect("the provider's table");
    assert_eq!(t.rows[0].cells[1].raw, "10.00");
    assert!(t.rows[0].cells[1].crop_ref.is_some(), "the page image beside the value");
    assert!(d.flags.iter().any(|f| f.reason == "onl_single" && f.is_open()));
    assert!(d.flags.iter().any(|f| f.reason == "pipe_engine_missing" && f.is_open()), "still honest about this PC");
    assert_ne!(d.summary.state, model::State::Consistent);
    let (_, s) = call(&st, "GET", &format!("/api/app/docs/{id}/online/state"), Value::Null).await;
    assert_eq!(s["held"], false);
    let (c, _) = raw(&st, "GET", &format!("/api/app/docs/{id}/export/txt?lang=en"), vec![]).await;
    assert_eq!(c, StatusCode::OK);
    let (_, hist) = call(&st, "GET", "/api/app/history", Value::Null).await;
    assert_eq!(hist.as_array().map(Vec::len), Some(1));
}

#[tokio::test]
async fn hand_off_also_works_with_no_reading_models() {
    let st = state("nomodels-chat", &[]);
    turn_on(&st).await;
    let (c, v) = convert_scan(&st, "&online=1").await;
    assert_eq!(c, StatusCode::OK, "{v}");
    let id = v["id"].as_str().unwrap().to_string();
    let (c, _) = call(&st, "POST", &format!("/api/app/docs/{id}/online/handoff/start"), json!({ "confirm": true })).await;
    assert_eq!(c, StatusCode::OK);
    let (c, v) = call(&st, "POST", &format!("/api/app/docs/{id}/online/handoff/0"), json!({ "answer": r#"{"tables":[{"rows":[["a","10.00"]]}]}"# })).await;
    assert_eq!(c, StatusCode::OK, "{v}");
    let (_, s) = call(&st, "GET", &format!("/api/app/docs/{id}/online/state"), Value::Null).await;
    assert_eq!(s["held"], false);
}

// ------------------------------------------------------------------ the sandboxed worker

#[test]
fn the_worker_cannot_claim_an_online_reading() {
    let mut d = local_doc(1, true);
    d.mode = model::Mode::Online;
    d.provider = Some("azure".into());
    d.privacy = Privacy::Private;
    d.readers.push(model::ReaderInfo { id: "online-azure".into(), sha256: None });
    d.tables[0].rows[0].cells[1].reads.push(model::Read { reader: "online-azure".into(), raw: "999".into(), p_min: 1.0, alts: vec![] });
    server::distrust_worker_answer(&mut d, "abc", None, 1);
    assert_eq!((d.mode, d.provider.clone(), d.privacy), (model::Mode::Fast, None, Privacy::Local));
    assert_eq!(online_reads(&d), 0);
    assert!(!d.readers.iter().any(|r| r.id.starts_with("online-")));
}

#[test]
fn the_worker_does_not_link_the_online_readers() {
    let toml = include_str!("../../worker-bin/Cargo.toml");
    let linked = include_str!("../../worker-bin/src/linked.rs");
    for name in ["engine-azure", "engine-gemini", "engine-chat-handoff", "engine_azure", "engine_gemini", "engine_chat_handoff"] {
        assert!(!toml.contains(name) && !linked.contains(name), "{name}");
    }
    assert!(!include_str!("../../worker/Cargo.toml").contains("online"));
}

#[test]
fn every_online_string_has_both_languages() {
    for key in [
        "onl_disagree",
        "onl_missing",
        "onl_single",
        "onl_text_digits",
        "onl_only",
        "onl_not_compared",
        "online_network",
        "online_bad_answer",
        "online_too_big",
    ] {
        let r = model::all_reasons().find(|r| r.key == key).unwrap_or_else(|| panic!("{key}"));
        assert!(!r.ar.is_empty() && !r.en.is_empty(), "{key}");
        assert!(r.ar.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c)), "{key}");
    }
}

// ------------------------------------------------------------------ the key

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn scan_folder(dir: &std::path::Path, hits: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let wide: Vec<u8> = KEY.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            scan_folder(&p, hits);
        } else if let Ok(b) = std::fs::read(&p)
            && (contains(&b, KEY.as_bytes()) || contains(&b, &wide))
        {
            hits.push(p.display().to_string());
        }
    }
}

/// The whole flow with a provider that echoes the key back at every chance. Runs in a child
/// process, whose stdout and stderr the test below searches.
async fn key_scenario() {
    let echo = |s: &Seen| s.header("x-goog-api-key").or(s.header("Ocp-Apim-Subscription-Key")).unwrap_or("").to_string();

    // Echoed in error bodies and headers.
    let mock = Mock::new(move |s, _| {
        let k = echo(s);
        Reply::Http(500, vec![("X-Echo".into(), k.clone())], json!({ "error": { "message": format!("bad key {k}") } }).to_string().into_bytes())
    });
    let st = state("key", &[("gemini", &mock.base()), ("azure", &mock.base())]);
    turn_on(&st).await;
    save_key(&st, "gemini").await;
    save_key(&st, "azure").await;
    for p in ["gemini", "azure"] {
        add_doc(&st, p, local_doc(1, true)).await;
        let v = read_online(&st, p, p).await;
        assert_eq!(v["error"], "online_provider", "{v}");
        assert!(!v.to_string().contains(KEY), "{v}");
        eprintln!("answer to the UI: {v}");
    }
    assert!(mock.all().iter().any(|s| s.header("x-goog-api-key") == Some(KEY)), "the mock did get the key, so the search below means something");

    // A reading that succeeds.
    let mock2 = gemini_mock(GEMINI_DISAGREES);
    let st2 = state("key2", &[("gemini", &mock2.base())]);
    add_doc(&st2, "d", local_doc(1, true)).await;
    turn_on(&st2).await;
    save_key(&st2, "gemini").await;
    assert_eq!(read_online(&st2, "d", "gemini").await["ev"], "done");

    // Everything the UI can ask for, every export, every file in the data folder.
    for u in [
        "/api/app/settings",
        "/api/app/online/status",
        "/api/app/info",
        "/api/app/report",
        "/api/app/docs/d",
        "/api/app/history",
        "/api/app/crashes",
        "/api/app/docs/d/export/txt?lang=en",
        "/api/app/docs/d/export/txt?lang=ar",
    ] {
        let (c, b) = raw(&st2, "GET", u, vec![]).await;
        assert_eq!(c, StatusCode::OK, "{u}");
        assert!(!contains(&b, KEY.as_bytes()), "{u}");
        eprintln!("{u}: {}", String::from_utf8_lossy(&b).chars().take(4000).collect::<String>());
    }
    let d = doc_of(&st2, "d").await;
    assert!(!serde_json::to_string(&d).unwrap().contains(KEY));
    // A panic report and the crash folder.
    platform::crash::write_report(&st2.paths.crash, "synthetic").unwrap();
    for root in [data_root("key"), data_root("key2")] {
        let mut hits = Vec::new();
        scan_folder(&root, &mut hits);
        assert!(hits.is_empty(), "the key in plain in {hits:?}");
    }
    // Printed by accident? The types say no.
    let k = st2.online.keys.get("gemini").unwrap().unwrap();
    assert_eq!(k.expose(), KEY);
    eprintln!("{k:?}");
}

#[tokio::test]
async fn the_key_is_absent_from_logs_documents_and_answers() {
    if std::env::var_os("IC_ONLINE_KEY_CHILD").is_some() {
        key_scenario().await;
        return;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "the_key_is_absent_from_logs_documents_and_answers", "--nocapture", "--test-threads=1"])
        .env("IC_ONLINE_KEY_CHILD", "1")
        .output()
        .unwrap();
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{stdout}\n{stderr}");
    assert!(stderr.contains("answer to the UI"), "the child's output was captured: {stderr}");
    assert!(!stdout.contains(KEY), "the key is in stdout");
    assert!(!stderr.contains(KEY), "the key is in stderr");
}
