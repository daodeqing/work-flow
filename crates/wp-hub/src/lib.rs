pub mod cli;
pub mod client_discovery;
pub mod decisions_client;
pub mod error;
pub mod github_client;
pub mod mcp_probe;
pub mod relay_client;
pub mod routes;
pub mod skill_installer;
pub mod state;
pub mod static_files;
pub mod sys;
pub mod watcher;
pub mod workflow_runtime;

use std::net::SocketAddr;
use std::time::Duration;

use axum::http::request::Parts;
use axum::http::{HeaderValue, Method};
use axum::routing::{any, get, post};
use axum::Router;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tower_http::cors::{AllowHeaders, AllowOrigin, Any, CorsLayer};
use wp_core::WpCore;

use crate::cli::HubConfig;
use crate::routes::{api_not_found, api_v1_router, mcp_http};
use crate::state::AppState;
use crate::static_files::{attach_static_routes, resolve_static_dir};
use crate::watcher::{start_auto_sync_watcher, RunningWatcher};

pub struct RunningHub {
    pub url: String,
    pub local_addr: SocketAddr,
    pub shutdown_tx: Option<oneshot::Sender<()>>,
    pub handle: JoinHandle<Result<(), String>>,
    pub sync_handle: Option<JoinHandle<()>>,
    pub watcher_handle: Option<RunningWatcher>,
}

impl RunningHub {
    pub async fn shutdown(mut self) -> Result<(), String> {
        if let Some(watcher) = self.watcher_handle.take() {
            watcher.stop();
        }
        if let Some(sync_handle) = self.sync_handle.take() {
            sync_handle.abort();
        }
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        match tokio::time::timeout(Duration::from_millis(350), &mut self.handle).await {
            Ok(joined) => joined.map_err(|err| format!("server task join error: {err}"))?,
            Err(_) => {
                self.handle.abort();
                Ok(())
            }
        }
    }
}

pub fn is_allowed_cors_origin(origin: &str) -> bool {
    let trimmed = origin.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("tauri://") {
        r
    } else if let Some(r) = lower.strip_prefix("http://") {
        r
    } else if let Some(r) = lower.strip_prefix("https://") {
        r
    } else {
        return false;
    };

    if rest.contains('/') || rest.contains('?') || rest.contains('#') || rest.contains('@') {
        return false;
    }

    let (host, port_opt) = if let Some(after_bracket) = rest.strip_prefix('[') {
        let Some((ipv6, suffix)) = after_bracket.split_once(']') else {
            return false;
        };
        let port_opt = if suffix.is_empty() {
            None
        } else if let Some(p) = suffix.strip_prefix(':') {
            Some(p)
        } else {
            return false;
        };
        (ipv6, port_opt)
    } else if let Some((h, p)) = rest.split_once(':') {
        (h, Some(p))
    } else {
        (rest, None)
    };

    if !matches!(host, "localhost" | "tauri.localhost" | "127.0.0.1" | "::1") {
        return false;
    }

    match port_opt {
        None => true,
        Some(p) => {
            !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) && p.parse::<u16>().is_ok()
        }
    }
}

fn origin_matches(origin: &HeaderValue, _parts: &Parts) -> bool {
    origin.to_str().is_ok_and(is_allowed_cors_origin)
}

fn build_cors_layer() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(origin_matches))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
            Method::HEAD,
        ])
        .allow_headers(AllowHeaders::mirror_request())
        .expose_headers(Any)
        .allow_private_network(true)
}

pub fn build_router(state: AppState) -> Router {
    let static_dir = state.static_dir.clone();
    let base = Router::new()
        .nest("/api/v1", api_v1_router())
        .route("/api", any(api_not_found))
        .route("/api/{*rest}", any(api_not_found))
        .route(
            "/mcp",
            post(mcp_http::mcp_post)
                .delete(mcp_http::mcp_delete)
                .get(mcp_http::mcp_get_not_allowed),
        )
        .route("/sse", get(mcp_http::mcp_sse))
        .route("/mcp/message", post(mcp_http::mcp_sse_message));

    attach_static_routes(base, static_dir.as_deref())
        .layer(build_cors_layer())
        .with_state(state)
}

pub async fn start_hub_server(hub_cfg: HubConfig) -> Result<RunningHub, String> {
    let core = WpCore::open_from_env(&hub_cfg.data_dir)
        .map_err(|e| e.to_string())?
        .with_relay_overrides(hub_cfg.relay_overrides.clone());
    let app_cfg = core.config().map_err(|e| e.to_string())?;
    let port = hub_cfg.port_override.unwrap_or(app_cfg.port);
    let static_dir = resolve_static_dir(hub_cfg.explicit_static_dir);

    let bind_addr: SocketAddr = format!("{}:{}", hub_cfg.host, port)
        .parse()
        .map_err(|err| format!("invalid bind address '{}:{port}': {err}", hub_cfg.host))?;

    let state = AppState::new(core, static_dir, hub_cfg.no_gui_open);

    let sync_interval_sec = std::env::var("WP_RELAY_SYNC_INTERVAL_SEC")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(60);
    let sync_handle = if sync_interval_sec > 0 {
        let bg_state = state.clone();
        Some(tokio::spawn(async move {
            let mut rx = bg_state.relay_configured_tx.subscribe();
            loop {
                if !*rx.borrow_and_update() && rx.wait_for(|&configured| configured).await.is_err()
                {
                    break;
                }
                let period = Duration::from_secs(sync_interval_sec);
                let mut ticker =
                    tokio::time::interval_at(tokio::time::Instant::now() + period, period);
                loop {
                    tokio::select! {
                        _ = ticker.tick() => {
                            if let Ok((Some(url), Some(tok))) = bg_state
                                .run_core(|core| core.effective_relay_credentials())
                                .await
                            {
                                if !url.trim().is_empty() && !tok.trim().is_empty() {
                                    let _ = routes::settings::execute_relay_sync(&bg_state).await;
                                }
                            }
                        }
                        changed = rx.changed() => {
                            if changed.is_err() {
                                return;
                            }
                            if !*rx.borrow_and_update() {
                                break;
                            }
                        }
                    }
                }
            }
        }))
    } else {
        None
    };

    let watcher_handle = Some(start_auto_sync_watcher(state.clone()));

    let app = build_router(state);

    let listener = TcpListener::bind(bind_addr)
        .await
        .map_err(|err| format!("failed to bind {bind_addr}: {err}"))?;
    let local_addr = listener
        .local_addr()
        .map_err(|err| format!("failed to read local address: {err}"))?;

    let url = format!("http://{local_addr}");
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let handle = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await
            .map_err(|err| format!("server error: {err}"))
    });

    Ok(RunningHub {
        url,
        local_addr,
        shutdown_tx: Some(shutdown_tx),
        handle,
        sync_handle,
        watcher_handle,
    })
}

pub async fn probe_existing_hub(host: &str, port: u16) -> Option<String> {
    let addr = format!("{host}:{port}");
    let fut = async {
        let mut stream = TcpStream::connect(&addr).await.ok()?;
        let req =
            format!("GET /api/v1/health HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
        stream.write_all(req.as_bytes()).await.ok()?;
        let mut buf = [0u8; 2048];
        let n = stream.read(&mut buf).await.ok()?;
        let resp = std::str::from_utf8(&buf[..n]).ok()?;
        if resp.starts_with("HTTP/1.1 200")
            && (resp.contains("\"status\":\"ok\"") || resp.contains("\"ok\""))
        {
            Some(format!("http://{addr}"))
        } else {
            None
        }
    };
    tokio::time::timeout(Duration::from_millis(600), fut)
        .await
        .ok()
        .flatten()
}
