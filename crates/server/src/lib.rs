//! Local server: `/api/app/*` (JSON, token-guarded) and the embedded UI.
//! Each file in `routes/` registers its router in [`ROUTES`]; `build.rs` adds the `mod` lines.

mod assets;
pub mod guard;
pub mod state;

pub use state::{AppState, Settings};

pub use routes::docs::{JobGuard, ONE_BY_ONE, accept_all_split, distrust_worker_answer, run_conversion};

/// A new conversion job (exposed for tests).
pub fn routes_job_guard(st: &AppState) -> JobGuard {
    JobGuard::new(st)
}

/// Parse a user's text for a cell/field/word target (exposed for tests).
pub fn routes_parse_for_target(doc: &model::Document, target: &model::Target, raw: &str) -> Result<model::Value, &'static str> {
    routes::docs::parse_for_target(doc, target, raw)
}

use std::sync::mpsc;

use axum::{
    Router,
    extract::{DefaultBodyLimit, Request},
    http::{HeaderValue, header},
    middleware::{self, Next},
    response::Response,
};
use linkme::distributed_slice;

#[allow(clippy::all)]
mod routes {
    include!(concat!(env!("OUT_DIR"), "/routes_gen.rs"));
}

include!(concat!(env!("OUT_DIR"), "/features_gen.rs"));

/// One router per routes/*.rs file; paths are relative to `/api/app`.
#[distributed_slice]
pub static ROUTES: [fn() -> Router<AppState>];

pub fn app(state: AppState, port: u16) -> Router {
    let mut api = Router::new();
    for r in ROUTES {
        api = api.merge(r());
    }
    Router::new()
        .nest("/api/app", api)
        .fallback(assets::serve)
        .layer(DefaultBodyLimit::max(worker::MAX_INPUT))
        .layer(middleware::from_fn_with_state(guard::Guarded { port, token: state.token.clone() }, guard::check))
        // Outermost: the guard's refusals count too.
        .layer(middleware::from_fn(no_store_api))
        .with_state(state)
}

/// Nothing under `/api/` stays in the browser's disk cache: no page image, document or setting
/// lands in the WebView2 profile, which sits in the data folder a packaged worker can reach.
async fn no_store_api(req: Request, next: Next) -> Response {
    let api = req.uri().path().starts_with("/api/");
    let mut resp = next.run(req).await;
    if api {
        resp.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    resp
}

/// `AppState::worker_exe == None` converts in this process, unsandboxed: allowed
/// in debug builds only (tests, `INSTACONVERT_IN_PROCESS`). A release build answers `sandbox`.
pub const IN_PROCESS_ALLOWED: bool = cfg!(debug_assertions);

type ExitHandler = Box<dyn Fn() + Send + Sync>;
static EXIT: std::sync::OnceLock<ExitHandler> = std::sync::OnceLock::new();

/// How the app quits (the window closes its event loop). Without one
/// (`--serve`), [`request_exit`] ends the process.
pub fn set_exit_handler(f: impl Fn() + Send + Sync + 'static) {
    let _ = EXIT.set(Box::new(f));
}

pub fn request_exit() {
    match EXIT.get() {
        Some(f) => f(),
        None => std::process::exit(0),
    }
}

/// Bind 127.0.0.1:`port` (0 = any) and serve; the bound port is sent on `port_tx`.
pub async fn run(state: AppState, port: u16, port_tx: mpsc::Sender<u16>) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    let port = listener.local_addr()?.port();
    routes::improve::spawn_sender(state.clone());
    let app = app(state, port);
    port_tx.send(port)?;
    axum::serve(listener, app).await?;
    Ok(())
}
