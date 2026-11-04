//! Local server: `/api/app/*` (JSON, token-guarded) and the embedded UI.
//! Each file in `routes/` registers its router in [`ROUTES`]; `build.rs` adds the `mod` lines.

mod assets;
mod guard;
pub mod state;

pub use state::{AppState, Settings};

use std::sync::mpsc;

use axum::{Router, extract::DefaultBodyLimit, middleware};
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
        .with_state(state)
}

/// Bind 127.0.0.1:`port` (0 = any) and serve; the bound port is sent on `port_tx`.
pub async fn run(state: AppState, port: u16, port_tx: mpsc::Sender<u16>) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    let port = listener.local_addr()?.port();
    let app = app(state, port);
    port_tx.send(port)?;
    axum::serve(listener, app).await?;
    Ok(())
}
