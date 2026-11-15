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
        .route("/docs/{id}/user-edit", post(user_edit))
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
    /// Stream `application/x-ndjson` events (also with `Accept: application/x-ndjson`).
    stream: Option<String>,
    /// `1`: the user chose online reading for this document. With the setting on, a document
    /// nothing here can read is kept with its images instead of refused.
    online: Option<String>,
}

fn file_name_only(n: &str) -> String {
    n.rsplit(['/', '\\']).next().unwrap_or("").chars().filter(|c| !c.is_control()).take(200).collect()
}

/// A running conversion in `Jobs::convert`. Dropping it (finished, failed, or
/// the request went away) removes it; if the conversion did not finish, the
/// worker is killed. Ids are server-generated (random 64-bit), never chosen by
/// a client, so one job can never collide with or replace another.
pub struct JobGuard {
    jobs: Arc<crate::state::Jobs>,
    pub id: String,
    pub cancel: worker::Cancel,
    finished: bool,
}

impl JobGuard {
    pub fn new(st: &AppState) -> Self {
        let cancel = worker::Cancel::default();
        let mut map = st.jobs.convert.lock().unwrap_or_else(|e| e.into_inner());
        let id = loop {
            let mut b = [0u8; 8];
            getrandom::fill(&mut b).expect("OS random numbers");
            let id: String = b.iter().map(|x| format!("{x:02x}")).collect();
            if !map.contains_key(&id) {
                break id;
            }
        };
        map.insert(id.clone(), cancel.clone());
        drop(map);
        Self { jobs: st.jobs.clone(), id, cancel, finished: false }
    }
    pub fn finish(mut self) {
        self.finished = true;
    }
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        self.jobs.convert.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.id);
        if !self.finished {
            self.cancel.cancel();
        }
    }
}

/// `POST /convert?name=&mode=fast|accurate[&stream=1]` with the file as the body.
///
/// Plain: `{id, doc}`. Streaming (`application/x-ndjson`, one JSON per line):
/// `{ev:"start",pages,job}`, `{ev:"page",i,columns,rows,flags}`…, then
/// `{ev:"done",id,doc}` or `{ev:"error",error}` (`error`: password, unsupported,
/// corrupt, too_big, no_pdfium, no_engine, no_vc_runtime, no_text_read, sandbox, cancelled, internal).
async fn convert(State(st): State<AppState>, Query(q): Query<ConvertQ>, headers: HeaderMap, body: Bytes) -> Response {
    if body.is_empty() {
        return err(StatusCode::BAD_REQUEST, "empty");
    }
    // The password travels in a header, goes to the worker's stdin, and is dropped.
    let password = headers.get("x-ic-password").and_then(|v| v.to_str().ok()).map(String::from).filter(|s| !s.is_empty());
    let keep_unread = q.online.as_deref() == Some("1") && st.settings.read().await.online_enabled;
    let stream = matches!(q.stream.as_deref(), Some("1" | "true")) || headers.get(header::ACCEPT).and_then(|v| v.to_str().ok()).is_some_and(|a| a.contains("application/x-ndjson"));
    if !stream {
        // If the client goes away, this future is dropped and the JobGuard kills the worker.
        return match convert_and_store(&st, body.to_vec(), q.name.as_deref(), q.mode.as_deref(), password, None, keep_unread).await {
            Ok((id, doc)) => Json(json!({ "id": id, "doc": doc })).into_response(),
            Err((status, code)) => err(status, &code),
        };
    }
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<serde_json::Value>();
    let (name, mode) = (q.name.clone(), q.mode.clone());
    tokio::spawn(async move {
        let fut = convert_and_store(&st, body.to_vec(), name.as_deref(), mode.as_deref(), password, Some(tx.clone()), keep_unread);
        tokio::pin!(fut);
        // The client disconnected: drop the conversion (its JobGuard kills the worker).
        let r = tokio::select! {
            r = &mut fut => r,
            _ = tx.closed() => return,
        };
        let _ = tx.send(match r {
            Ok((id, doc)) => json!({ "ev": "done", "id": id, "doc": doc }),
            Err((_, code)) => json!({ "ev": "error", "error": code }),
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

/// The sandboxed worker, or (debug builds, tests) this process. Without a worker
/// exe and without `allow_in_process` the answer is `sandbox`: never parse
/// untrusted bytes here by accident.
pub fn run_conversion(
    exe: Option<&std::path::Path>,
    allow_in_process: bool,
    lib: &std::path::Path,
    bytes: &[u8],
    req: &worker::Request,
    on_event: &mut dyn FnMut(worker::Progress),
    cancel: &worker::Cancel,
) -> Result<worker::Output, (String, String)> {
    match exe {
        Some(exe) => worker::convert_in_child_with(exe, bytes, req, on_event, cancel),
        None if allow_in_process => worker::convert_bytes_with(bytes, req, lib, on_event),
        None => Err(("sandbox".to_string(), "no sandboxed worker".to_string())),
    }
}

/// The worker parsed untrusted bytes and may be compromised: in the parent,
/// overwrite what we know ourselves (sha256, name, page count), drop anything
/// only a review may produce (decisions, fixes, user flags), give every flag a
/// fresh id (a forged id could wrap the next id, or make a decision hit the wrong
/// flag), then re-run every check and recompute the summary, so a forged answer
/// cannot show green. The worker has no network: anything it says about an online
/// provider is forged too, and where a value came from must stay true.
pub fn distrust_worker_answer(doc: &mut Document, sha256: &str, name: Option<String>, images: usize) {
    doc.source.sha256 = sha256.to_string();
    doc.source.name = name;
    doc.source.pages = images as u32;
    doc.provider = None;
    doc.privacy = model::Privacy::Local;
    if doc.mode == Mode::Online {
        doc.mode = Mode::Fast;
    }
    doc.readers.retain(|r| !r.id.starts_with(online::READER_PREFIX));
    for t in &mut doc.tables {
        for r in &mut t.rows {
            for c in &mut r.cells {
                c.reads.retain(|x| !online::merge::is_online_read(x));
            }
        }
    }
    doc.flags.retain(|f| f.check != "user");
    // Our own ids, small and dense (p0.. for the pipeline's, f0.. for checks'):
    // a forged id ("f4294967295", text, duplicates) never reaches the review.
    let (mut p, mut c) = (0u32, 0u32);
    for f in &mut doc.flags {
        f.status = model::FlagStatus::Open;
        if f.check == "pipeline" {
            f.id = format!("p{p}");
            p += 1;
        } else {
            f.id = format!("f{c}");
            c += 1;
        }
    }
    for t in &mut doc.tables {
        for r in &mut t.rows {
            for c in &mut r.cells {
                c.fix = None;
            }
        }
    }
    for f in &mut doc.fields {
        f.fix = None;
    }
    for p in &mut doc.pages {
        for w in &mut p.words {
            w.fix = None;
        }
    }
    pipeline::revalidate(doc);
}

/// Convert `bytes` in the sandboxed worker and keep the result (also used by
/// the inbox). Progress events go to `events`: only the worker's typed
/// `start`/`page` events (`start` gets the server's job id for `POST /jobs/{id}/cancel`).
/// Errors: (HTTP status, code).
pub async fn convert_and_store(
    st: &AppState,
    bytes: Vec<u8>,
    name: Option<&str>,
    mode: Option<&str>,
    password: Option<String>,
    events: Option<tokio::sync::mpsc::UnboundedSender<serde_json::Value>>,
    keep_unread: bool,
) -> Result<(String, Document), (StatusCode, String)> {
    let mode = match mode {
        Some("accurate") => Mode::Accurate,
        _ => Mode::Fast,
    };
    let name = name.map(file_name_only);
    // Our own facts about the input, never the worker's.
    let sha256 = worker::sha256_hex(&bytes);
    let req = worker::Request { name: name.clone(), mode, password, probe: None, keep_unread };
    let (exe, lib) = (st.worker_exe.clone(), st.lib_dir.clone());
    let guard = JobGuard::new(st);
    let (job, cancel) = (guard.id.clone(), guard.cancel.clone());
    let res = tokio::task::spawn_blocking(move || {
        let mut on_event = |ev: worker::Progress| {
            let mut v = serde_json::to_value(&ev).unwrap_or_default();
            if matches!(ev, worker::Progress::Start { .. }) {
                v["job"] = json!(job);
            }
            if let Some(tx) = &events
                && tx.send(v).is_err()
            {
                cancel.cancel(); // nobody is listening any more
            }
        };
        run_conversion(exe.as_deref(), crate::IN_PROCESS_ALLOWED, &lib, &bytes, &req, &mut on_event, &cancel)
    })
    .await;
    guard.finish();
    let mut out: worker::Output = match res {
        Ok(Ok(o)) => o,
        Ok(Err((code, _detail))) => return Err((StatusCode::UNPROCESSABLE_ENTITY, code)),
        Err(_) => return Err((StatusCode::INTERNAL_SERVER_ERROR, "internal".into())),
    };
    // Page images must match their pages before anything decodes them.
    if let Err(e) = crate::state::check_page_images(&out.doc, &out.pages) {
        eprintln!("worker answer refused: {e}");
        return Err((StatusCode::UNPROCESSABLE_ENTITY, "internal".into()));
    }
    // The checks re-run on the parent's side: CPU work, off the async threads.
    let images = out.pages.len();
    let mut doc = out.doc;
    let doc = tokio::task::spawn_blocking(move || {
        distrust_worker_answer(&mut doc, &sha256, name, images);
        (doc, sha256)
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "internal".to_string()))?;
    let (doc, sha256) = doc;
    out.doc = doc;
    let mut rnd = [0u8; 4];
    getrandom::fill(&mut rnd).expect("OS random numbers");
    let id = format!("{}{}", &sha256[..16], rnd.iter().map(|x| format!("{x:02x}")).collect::<String>());
    // Our own judgement on the checked document: only a request that asked can be held, and a
    // held document enters the history when it has been read.
    let held = keep_unread && worker::would_be_refused(&out.doc);
    if !held {
        crate::routes::history::record(st, &id, &out.doc).await;
    }
    let doc = out.doc.clone();
    let mut new = Entry::new(out.doc, out.pages);
    new.held_for_online = held;
    st.docs.lock().await.insert(id.clone(), Arc::new(RwLock::new(new)));
    Ok((id, doc))
}

pub(crate) async fn entry(st: &AppState, id: &str) -> Option<Arc<RwLock<Entry>>> {
    st.docs.lock().await.get(id).cloned()
}

async fn doc(State(st): State<AppState>, Path(id): Path<String>) -> Response {
    match entry(&st, &id).await {
        Some(e) => Json(e.read().await.doc.clone()).into_response(),
        None => err(StatusCode::NOT_FOUND, "no such document"),
    }
}

fn png(bytes: Vec<u8>) -> Response {
    ([(header::CONTENT_TYPE, "image/png")], bytes).into_response()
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
    // Decoding a page (up to 12000 px a side) is CPU work: off the async threads.
    let c = model::CropRef { page, bbox: [x, y, w.min(4000), h.min(4000)], sha256: None };
    match tokio::task::spawn_blocking(move || e.blocking_read().crop_png(&c)).await {
        Ok(Some(p)) => png(p),
        Ok(None) => err(StatusCode::NOT_FOUND, "no such crop"),
        Err(_) => err(StatusCode::INTERNAL_SERVER_ERROR, "internal"),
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

/// Parse what the user typed for `target` (cell, `field/<key>` or `word/<page>/<i>`).
/// Fields by key: subtotal/vat/total → money; doc_date/invoice_date → date;
/// vat_rate → money (a trailing % is allowed); anything else → text.
pub fn parse_for_target(doc: &Document, target: &model::Target, raw: &str) -> Result<model::Value, &'static str> {
    use model::{Role, Target};
    let raw = raw.trim();
    match target {
        Target::Cell(cref) => {
            let t = doc.table(&cref.table).ok_or("no such table")?;
            let col = t.columns.iter().find(|c| c.key == cref.col).ok_or("no such column")?;
            pipeline::parse_value(col.role, raw, col.cur.as_deref(), true).ok_or("unparsed")
        }
        Target::Field(key) => {
            // The document's currency: the first money column that names one.
            let cur = doc.tables.iter().flat_map(|t| t.columns.iter()).find(|c| c.role.is_money() && c.cur.is_some()).and_then(|c| c.cur.clone());
            let role = match key.as_str() {
                "subtotal" | "vat" | "total" | "vat_rate" => Role::Amount,
                "doc_date" | "invoice_date" => Role::Date,
                _ => Role::Details,
            };
            let raw = if key == "vat_rate" { raw.trim_end_matches(['%', '٪']).trim() } else { raw };
            pipeline::parse_value(role, raw, cur.as_deref(), true).ok_or("unparsed")
        }
        Target::Word(..) => {
            if raw.is_empty() {
                Err("unparsed")
            } else {
                Ok(model::Value::Text { s: raw.to_string() })
            }
        }
    }
}

/// Re-run every check after a decision. A decision never changes a table's columns, so an
/// open layout flag can stop being raised only because the learned layouts changed (switched
/// off, forgotten, another one learned). That must not clear it: only the user's decision does.
pub(crate) fn recheck(doc: &mut Document) {
    let open: Vec<model::Flag> = doc.flags.iter().filter(|f| f.check == "templates" && f.status == model::FlagStatus::Open).cloned().collect();
    pipeline::revalidate(doc);
    let same = |a: &model::Flag, b: &model::Flag| a.check == b.check && a.cell == b.cell && a.reason == b.reason;
    let gone: Vec<model::Flag> = open.into_iter().filter(|o| !doc.flags.iter().any(|f| same(f, o))).collect();
    if !gone.is_empty() {
        doc.flags.extend(gone);
        // The same order as `revalidate`: errors first. The sort is stable.
        doc.flags.sort_by_key(|f| f.severity.clone() as u8);
        model::recompute_summary(doc);
    }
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
            let target = f.target().ok_or("not a cell")?;
            let value = parse_for_target(doc, &target, &raw)?;
            Decision::Edit { raw, value }
        }
        _ => return Err("bad action"),
    };
    model::apply_decision(doc, &r.flag, d).map_err(decision_err)?;
    recheck(doc);
    Ok(())
}

fn decision_err(e: model::DecisionError) -> &'static str {
    match e {
        model::DecisionError::NoSuchFlag => "no such flag",
        model::DecisionError::NoSuggestion => "no suggestion",
        model::DecisionError::NotACell => "not a cell",
        model::DecisionError::NoSuchCell => "no such cell",
    }
}

#[derive(Deserialize)]
struct UserEditReq {
    /// `t0/r17/amount`, `field/<key>` or `word/<page>/<i>`.
    target: String,
    raw: String,
}

/// Work on one open document off the async threads, holding its write lock: the checks
/// re-run after every decision, and that is CPU work (a long document takes a while).
///
/// The work finishes even if the request goes away meanwhile, so a client that retries may
/// apply it twice. Every caller is idempotent for that: a decision sets a status, accept-all
/// accepts what is open, and `model::user_edit` reuses the target's existing `user` flag
/// (the same edit twice is one flag with that value; tests/api.rs checks it).
pub(crate) async fn on_blocking<R: Send + 'static>(e: Arc<RwLock<Entry>>, f: impl FnOnce(&mut Entry) -> R + Send + 'static) -> Result<R, Response> {
    tokio::task::spawn_blocking(move || f(&mut e.blocking_write())).await.map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "internal"))
}

/// F2 on an unflagged target: `model::user_edit` records a `user` flag (undo = reopen it).
/// Answers `{flag, doc}`.
async fn user_edit(State(st): State<AppState>, Path(id): Path<String>, Json(r): Json<UserEditReq>) -> Response {
    let Some(e) = entry(&st, &id).await else { return err(StatusCode::NOT_FOUND, "no such document") };
    let Some(target) = model::Target::parse(&r.target) else { return err(StatusCode::BAD_REQUEST, "bad target") };
    let ticket = st.improve_ticket().await;
    let res = on_blocking(e, move |e| {
        let value = parse_for_target(&e.doc, &target, &r.raw)?;
        let flag = model::user_edit(&mut e.doc, &r.target, r.raw.clone(), value).map_err(decision_err)?;
        recheck(&mut e.doc);
        let stats = if ticket.is_some() { platform::improve::derive(&e.doc, std::slice::from_ref(&flag)) } else { Vec::new() };
        Ok::<_, &'static str>((json!({ "flag": flag, "doc": e.doc }), stats))
    });
    match res.await {
        Ok(Ok((v, stats))) => {
            st.improve_keep(ticket, stats).await;
            Json(v).into_response()
        }
        Ok(Err(m)) => err(StatusCode::BAD_REQUEST, m),
        Err(r) => r,
    }
}

async fn decide(State(st): State<AppState>, Path(id): Path<String>, Json(r): Json<DecideReq>) -> Response {
    let Some(e) = entry(&st, &id).await else { return err(StatusCode::NOT_FOUND, "no such document") };
    // Only a decision that changes a value can teach anything.
    let ticket = if matches!(r.action.as_str(), "accept" | "edit") { st.improve_ticket().await } else { None };
    let res = on_blocking(e, move |e| {
        apply(&mut e.doc, &r)?;
        let stats = if ticket.is_some() { platform::improve::derive(&e.doc, std::slice::from_ref(&r.flag)) } else { Vec::new() };
        Ok::<_, &'static str>((json!(e.doc), stats))
    });
    match res.await {
        Ok(Ok((v, stats))) => {
            st.improve_keep(ticket, stats).await;
            Json(v).into_response()
        }
        Ok(Err(m)) => err(StatusCode::BAD_REQUEST, m),
        Err(r) => r,
    }
}

#[derive(Deserialize)]
struct AcceptAll {
    check: String,
    reason: String,
    /// Only say which flags would be accepted and which are held (the UI's count): `{accepted,
    /// held}`, nothing changed.
    #[serde(default)]
    dry_run: bool,
}

/// Reasons accept-all never accepts: an Arabic-Indic separator reading that the same font can
/// swap across a whole document («١٬٢٣٤» or «١٫٢٣٤», ×1000 either way). Each is decided one by one.
pub const ONE_BY_ONE: &[&str] = &["sep_hard_pair", "sep_group_for_decimal_ask", "sep_decimal_for_group_ask"];

/// The open suggestions of one rule that accept-all may accept, and those it holds for review one
/// by one: every flag of a [`ONE_BY_ONE`] reason, and every flag in a column where the rule's
/// suggestions go both ways (some raise the value, some lower it).
pub fn accept_all_split(doc: &Document, check: &str, reason: &str) -> (Vec<String>, Vec<String>) {
    let cands: Vec<&model::Flag> = doc.flags.iter().filter(|f| f.is_open() && f.check == check && f.reason == reason && f.suggestion.is_some()).collect();
    if ONE_BY_ONE.contains(&reason) {
        return (Vec::new(), cands.iter().map(|f| f.id.clone()).collect());
    }
    // (table/column, the suggestion is above the value in effect) of a money suggestion.
    let way = |f: &model::Flag| -> Option<(String, bool)> {
        let c = f.cell_ref()?;
        let cell = doc.tables.iter().find(|t| t.id == c.table)?.rows.iter().find(|r| r.id == c.row)?.cell(&c.col)?;
        let now = cell.effective()?.money()?;
        let to = model::Money::from_parts(f.args.get("suggestion_minor")?, f.args.get("suggestion_scale")?.parse().ok()?).ok()?;
        let d = to.checked_sub(now).ok()?;
        (!d.is_zero()).then(|| (format!("{}/{}", c.table, c.col), d.minor > 0))
    };
    let mut ways: std::collections::HashMap<String, (bool, bool)> = std::collections::HashMap::new();
    for f in &cands {
        if let Some((k, up)) = way(f) {
            let w = ways.entry(k).or_default();
            if up { w.0 = true } else { w.1 = true }
        }
    }
    let (mut take, mut held) = (Vec::new(), Vec::new());
    for f in cands {
        let both = way(f).is_some_and(|(k, _)| ways.get(&k).is_some_and(|w| w.0 && w.1));
        if both { held.push(f.id.clone()) } else { take.push(f.id.clone()) }
    }
    (take, held)
}

/// Ctrl+Shift+Enter: accept every open suggestion of one rule (the UI confirms the count first),
/// except those [`accept_all_split`] holds for review one by one, which stay open and unchanged.
/// Answers `{accepted: [flag ids], skipped: [{id, reason}], held: [flag ids], doc}`: only flags
/// that were really accepted are counted. With `dry_run`, `{accepted, held}` only.
async fn accept_all(State(st): State<AppState>, Path(id): Path<String>, Json(r): Json<AcceptAll>) -> Response {
    let Some(e) = entry(&st, &id).await else { return err(StatusCode::NOT_FOUND, "no such document") };
    if r.dry_run {
        let (take, held) = accept_all_split(&e.read().await.doc, &r.check, &r.reason);
        return Json(json!({ "accepted": take, "held": held })).into_response();
    }
    let ticket = st.improve_ticket().await;
    let res = on_blocking(e, move |e| {
        let (ids, held) = accept_all_split(&e.doc, &r.check, &r.reason);
        let mut accepted = Vec::new();
        let mut skipped = Vec::new();
        for id in ids {
            match model::apply_decision(&mut e.doc, &id, Decision::Accept) {
                Ok(()) => accepted.push(id),
                Err(m) => skipped.push(json!({ "id": id, "reason": decision_err(m) })),
            }
        }
        recheck(&mut e.doc);
        let stats = if ticket.is_some() { platform::improve::derive(&e.doc, &accepted) } else { Vec::new() };
        (json!({ "accepted": accepted, "skipped": skipped, "held": held, "doc": e.doc }), stats)
    });
    match res.await {
        Ok((v, stats)) => {
            st.improve_keep(ticket, stats).await;
            Json(v).into_response()
        }
        Err(r) => r,
    }
}

#[derive(Deserialize)]
struct ExportQ {
    review: Option<bool>,
    lang: Option<String>,
}

async fn render(st: &AppState, id: &str, fmt: &str, q: &ExportQ) -> Result<(Vec<u8>, String, &'static str), Response> {
    let ex = model::exporter(fmt).ok_or_else(|| err(StatusCode::NOT_FOUND, "no such format"))?;
    let e = entry(st, id).await.ok_or_else(|| err(StatusCode::NOT_FOUND, "no such document"))?;
    if e.read().await.held_for_online {
        return Err(err(StatusCode::UNPROCESSABLE_ENTITY, "no_text_read"));
    }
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
