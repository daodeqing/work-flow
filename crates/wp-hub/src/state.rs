use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use tokio::sync::{broadcast, mpsc, watch, Mutex as AsyncMutex};
use wp_core::dto::common::HubEvent;
use wp_core::{WpCore, WpResult};

use crate::error::ApiError;
use crate::github_client::GitHubHttpClient;
use crate::relay_client::RelayHttpClient;

fn is_relay_configured(core: &WpCore) -> bool {
    matches!(
        core.effective_relay_credentials(),
        Ok((Some(url), Some(tok))) if !url.trim().is_empty() && !tok.trim().is_empty()
    )
}

#[derive(Clone)]
pub struct AppState {
    pub core: Arc<WpCore>,
    pub events: broadcast::Sender<HubEvent>,
    pub started_at: Instant,
    pub static_dir: Option<PathBuf>,
    pub no_gui_open: bool,
    pub mcp_sse_sessions: Arc<Mutex<HashMap<String, mpsc::Sender<String>>>>,
    pub mcp_session_versions: Arc<Mutex<HashMap<String, String>>>,
    pub github_client: GitHubHttpClient,
    pub relay_client: RelayHttpClient,
    pub relay_sync_lock: Arc<AsyncMutex<()>>,
    pub relay_configured_tx: watch::Sender<bool>,
}

impl AppState {
    pub fn new(core: WpCore, static_dir: Option<PathBuf>, no_gui_open: bool) -> Self {
        let (events, _) = broadcast::channel(256);
        let relay_configured = is_relay_configured(&core);
        let (relay_configured_tx, _) = watch::channel(relay_configured);
        Self {
            core: Arc::new(core),
            events,
            started_at: Instant::now(),
            static_dir,
            no_gui_open,
            mcp_sse_sessions: Arc::new(Mutex::new(HashMap::new())),
            mcp_session_versions: Arc::new(Mutex::new(HashMap::new())),
            github_client: GitHubHttpClient::new(),
            relay_client: RelayHttpClient::new(),
            relay_sync_lock: Arc::new(AsyncMutex::new(())),
            relay_configured_tx,
        }
    }

    pub fn refresh_relay_configured(&self) {
        let configured = is_relay_configured(&self.core);
        self.relay_configured_tx.send_if_modified(|val| {
            if *val == configured {
                false
            } else {
                *val = configured;
                true
            }
        });
    }

    pub async fn run_core<F, T>(&self, f: F) -> Result<T, ApiError>
    where
        F: FnOnce(&WpCore) -> WpResult<T> + Send + 'static,
        T: Send + 'static,
    {
        let core = Arc::clone(&self.core);
        tokio::task::spawn_blocking(move || f(&core))
            .await
            .map_err(|err| ApiError::internal(format!("blocking task failed: {err}")))?
            .map_err(ApiError::from)
    }

    pub fn emit_event(&self, event: HubEvent) {
        let _ = self.events.send(event);
    }
}
