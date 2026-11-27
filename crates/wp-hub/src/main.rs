use wp_hub::cli::HubConfig;
use wp_hub::{start_hub_server, sys};

#[tokio::main]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("wp-hub error: {err}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let hub_cfg = HubConfig::from_env_and_args().map_err(|e| e.to_string())?;
    let data_dir = hub_cfg.data_dir.clone();
    let open_browser = hub_cfg.open_browser;

    let running = start_hub_server(hub_cfg).await?;
    let url = running.url.clone();

    eprintln!(
        "wp-hub listening on {url} (data_dir={})",
        data_dir.display()
    );

    if open_browser {
        if let Err(err) = sys::open_browser_url(&url) {
            eprintln!("wp-hub warning: failed to open browser for {url}: {err}");
        }
    }

    shutdown_signal().await;
    running.shutdown().await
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
