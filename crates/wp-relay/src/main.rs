use std::net::SocketAddr;

use tokio::net::TcpListener;
use wp_relay::cli::RelayConfig;
use wp_relay::db::RelayDb;
use wp_relay::{build_router, RelayState};

#[tokio::main]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("wp-relay error: {err}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let cfg = RelayConfig::from_env_and_args()?;
    let db = RelayDb::open(&cfg.db_path).map_err(|err| err.message)?;
    let state = RelayState::new(db, cfg.token_hash, cfg.static_dir);
    let app = build_router(state);

    let listener = TcpListener::bind(cfg.listen_addr)
        .await
        .map_err(|err| format!("failed to bind {}: {err}", cfg.listen_addr))?;
    let local_addr = listener
        .local_addr()
        .map_err(|err| format!("failed to read local address: {err}"))?;

    eprintln!(
        "wp-relay listening on http://{local_addr} (db={})",
        cfg.db_path.display()
    );

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .map_err(|err| format!("server error: {err}"))
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
