//! HTTP surfaces of the KX-Bridge:
//! - the v2 API (`api/openapi.yaml`) on the UI listener, and its
//!   `x-surface: mcp` subset on the MCP listener;
//! - the Moonraker subset OrcaSlicer uses (`api/moonraker-compat.md`), on the
//!   UI listener only;
//! - the single-file UI at `/`.
//!
//! This library talks only to [`kx_core::CoreHandle`]. `main.rs` wires the
//! printer link and the slicer into the core.

mod auth;
pub mod config;
mod error;
mod extract;
mod moonraker;
mod sse;
mod v2;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use kx_core::ports::{Clock, SystemClock};
use kx_core::{CoreHandle, Surface};

use crate::auth::Auth;
use crate::error::{ApiError, OrcaError};

/// The static tokens, one per listener.
#[derive(Clone)]
pub struct Tokens {
    pub ui: String,
    pub mcp: String,
}

/// What every handler reaches. One per listener.
#[derive(Clone)]
struct AppState(Arc<Inner>);

struct Inner {
    core: CoreHandle,
    /// Who calls through this listener's v2 routes.
    surface: Surface,
    auth: Auth,
    clock: Arc<dyn Clock>,
    /// Zero of Moonraker's `eventtime`.
    started: Instant,
    ui: Option<PathBuf>,
}

impl std::ops::Deref for AppState {
    type Target = Inner;

    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl AppState {
    fn new(core: CoreHandle, surface: Surface, auth: Auth, ui: Option<PathBuf>) -> Self {
        Self(Arc::new(Inner { core, surface, auth, clock: Arc::new(SystemClock), started: Instant::now(), ui }))
    }
}

/// The LAN listener: the UI document, the whole v2 API and the Moonraker
/// subset. `ui` is the file with the single HTML document served at `/`.
pub fn ui_router(core: CoreHandle, tokens: &Tokens, ui: Option<PathBuf>) -> Router {
    let state = AppState::new(core, Surface::Ui, Auth::new(&tokens.ui, &tokens.mcp), ui);
    Router::new()
        .route("/", axum::routing::get(document))
        .merge(v2::shared(&state))
        .merge(v2::ui_only(&state))
        .merge(moonraker::routes(&state))
        .fallback(not_found)
        .method_not_allowed_fallback(not_found)
        .layer(axum::middleware::from_fn(log))
        .with_state(state)
}

/// The localhost listener behind the tunnel. Anything that is not an `mcp`
/// operation does not exist here.
pub fn mcp_router(core: CoreHandle, tokens: &Tokens) -> Router {
    let state = AppState::new(core, Surface::Mcp, Auth::new(&tokens.mcp, &tokens.ui), None);
    Router::new()
        .merge(v2::shared(&state))
        .fallback(problem_not_found)
        .method_not_allowed_fallback(problem_not_found)
        .layer(axum::middleware::from_fn(log))
        .with_state(state)
}

/// Reads the file each time, so a new UI needs no restart, which would lose
/// sight of a running print. The policy keeps the page, which holds the token,
/// from talking to any other host.
async fn document(State(state): State<AppState>) -> Response {
    const POLICY: &str = "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; \
                          img-src 'self' data: blob:; font-src 'self' data:; base-uri 'none'; form-action 'none'";
    let headers = [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CACHE_CONTROL, "no-cache"),
        (header::CONTENT_SECURITY_POLICY, POLICY),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    let Some(path) = &state.ui else {
        return (headers, "<!doctype html><title>KX-Bridge</title><p>No UI is installed (ui_file).").into_response();
    };
    match tokio::fs::read(path).await {
        Ok(page) => (headers, page).into_response(),
        Err(error) => {
            tracing::error!(path = %path.display(), %error, "cannot read the UI");
            let page =
                "<!doctype html><title>KX-Bridge</title><p>The UI cannot be read (ui_file). The log has the reason.";
            (StatusCode::SERVICE_UNAVAILABLE, headers, page).into_response()
        }
    }
}

async fn not_found(uri: Uri) -> Response {
    if uri.path().starts_with("/api/") {
        problem_not_found().await.into_response()
    } else {
        OrcaError::not_found().into_response()
    }
}

async fn problem_not_found() -> ApiError {
    ApiError::not_found("no such operation")
}

/// Never logs the query: it may carry a stream token.
async fn log(request: Request, next: Next) -> Response {
    let (method, path, start) = (request.method().clone(), request.uri().path().to_owned(), Instant::now());
    let response = next.run(request).await;
    let (status, ms) = (response.status().as_u16(), start.elapsed().as_millis() as u64);
    if status >= 500 {
        tracing::warn!(%method, path, status, ms, "request");
    } else {
        tracing::debug!(%method, path, status, ms, "request");
    }
    response
}
