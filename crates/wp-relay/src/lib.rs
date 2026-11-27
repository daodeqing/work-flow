pub mod auth;
pub mod cli;
pub mod db;
pub mod error;
pub mod rate_limit;
pub mod routes;
pub mod static_files;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use axum::extract::DefaultBodyLimit;
use axum::routing::{any, get, post};
use axum::Router;
use tower_http::cors::CorsLayer;

use crate::db::RelayDb;
use crate::error::RelayError;
use crate::rate_limit::RateLimiter;
use crate::static_files::attach_static_routes;

pub const MAX_BODY_BYTES: usize = 1024 * 1024;

#[derive(Clone)]
pub struct RelayState {
    pub db: RelayDb,
    pub token_hash: [u8; 32],
    pub rate_limiter: Arc<RateLimiter>,
    pub started_at: Instant,
    pub static_dir: Option<PathBuf>,
}

impl RelayState {
    pub fn new(db: RelayDb, token_hash: [u8; 32], static_dir: Option<PathBuf>) -> Self {
        Self {
            db,
            token_hash,
            rate_limiter: Arc::new(RateLimiter::new()),
            started_at: Instant::now(),
            static_dir,
        }
    }

    pub async fn run_db<F, T>(&self, f: F) -> Result<T, RelayError>
    where
        F: FnOnce(&RelayDb) -> Result<T, RelayError> + Send + 'static,
        T: Send + 'static,
    {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || f(&db))
            .await
            .map_err(|err| RelayError::internal(format!("blocking db task failed: {err}")))?
    }
}

pub fn build_router(state: RelayState) -> Router {
    let static_dir = state.static_dir.clone();
    let api_router = Router::new()
        .route("/webhook/idea", post(routes::webhook_idea))
        .route("/mobile/note", post(routes::mobile_note))
        .route("/mobile/overview", get(routes::mobile_overview))
        .route("/sync", post(routes::sync))
        .fallback(routes::api_not_found);

    let base = Router::new()
        .route("/healthz", get(routes::healthz))
        .nest("/api/v1", api_router)
        .route("/api", any(routes::api_not_found))
        .route("/api/{*rest}", any(routes::api_not_found));

    attach_static_routes(base, static_dir.as_deref())
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(CorsLayer::permissive())
        .with_state(state)
}
