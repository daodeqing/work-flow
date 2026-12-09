use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::{broadcast, mpsc, oneshot, watch, Mutex as AsyncMutex};
use wp_core::dto::common::HubEvent;
use wp_core::dto::github::GitHubOAuthFlowStatusDto;
use wp_core::dto::intelligence::WorkflowHabitsDto;
use wp_core::{WpCore, WpResult};

use crate::cli::is_truthy_env;
use crate::decisions_client::DecisionsHttpClient;
use crate::error::ApiError;
use crate::github_client::GitHubHttpClient;
use crate::relay_client::RelayHttpClient;
use crate::watcher::WatcherController;

pub const GH_CLI_PROBE_CACHE_TTL: Duration = Duration::from_secs(120);
pub const HABITS_CACHE_TTL: Duration = Duration::from_secs(60);
pub const DEFAULT_GITHUB_SNAPSHOT_TTL_SECS: u64 = 300;
pub const GITHUB_AUTO_SYNC_COOLDOWN: Duration = Duration::from_secs(60);
pub const DEFAULT_GITHUB_MANUAL_SYNC_COOLDOWN_SECS: u64 = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhCliProbeResult {
    pub gh_cli_available: bool,
    pub gh_cli_logged_in: bool,
    pub gh_cli_username: Option<String>,
}

#[derive(Clone, Debug)]
pub struct GhCliProbeCacheEntry {
    pub cache_key: Option<String>,
    pub result: GhCliProbeResult,
    pub cached_at: Instant,
}

#[derive(Clone, Debug)]
pub struct HabitsCacheEntry {
    pub data: WorkflowHabitsDto,
    pub cached_at: Instant,
}

pub struct OAuthFlowRecord {
    pub status: GitHubOAuthFlowStatusDto,
    pub created_at: Instant,
    pub cancel_tx: Option<oneshot::Sender<()>>,
}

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
    pub github_oauth_flows: Arc<Mutex<HashMap<String, OAuthFlowRecord>>>,
    pub gh_cli_probe_cache: Arc<Mutex<Option<GhCliProbeCacheEntry>>>,
    pub github_sync_lock: Arc<AsyncMutex<()>>,
    pub github_last_auto_sync: Arc<Mutex<Option<Instant>>>,
    pub github_last_manual_sync: Arc<Mutex<Option<Instant>>>,
    pub habits_cache: Arc<Mutex<HashMap<Option<u32>, HabitsCacheEntry>>>,
    pub relay_client: RelayHttpClient,
    pub decisions_client: DecisionsHttpClient,
    pub relay_sync_lock: Arc<AsyncMutex<()>>,
    pub relay_configured_tx: watch::Sender<bool>,
    pub watcher: Arc<WatcherController>,
}

impl AppState {
    pub fn new(core: WpCore, static_dir: Option<PathBuf>, no_gui_open: bool) -> Self {
        let (events, _) = broadcast::channel(256);
        let relay_configured = is_relay_configured(&core);
        let (relay_configured_tx, _) = watch::channel(relay_configured);
        let watcher_enabled = !is_truthy_env("WP_DISABLE_AUTO_SYNC");
        Self {
            core: Arc::new(core),
            events,
            started_at: Instant::now(),
            static_dir,
            no_gui_open,
            mcp_sse_sessions: Arc::new(Mutex::new(HashMap::new())),
            mcp_session_versions: Arc::new(Mutex::new(HashMap::new())),
            github_client: GitHubHttpClient::new(),
            github_oauth_flows: Arc::new(Mutex::new(HashMap::new())),
            gh_cli_probe_cache: Arc::new(Mutex::new(None)),
            github_sync_lock: Arc::new(AsyncMutex::new(())),
            github_last_auto_sync: Arc::new(Mutex::new(None)),
            github_last_manual_sync: Arc::new(Mutex::new(None)),
            habits_cache: Arc::new(Mutex::new(HashMap::new())),
            relay_client: RelayHttpClient::new(),
            decisions_client: DecisionsHttpClient::new(),
            relay_sync_lock: Arc::new(AsyncMutex::new(())),
            relay_configured_tx,
            watcher: Arc::new(WatcherController::new(watcher_enabled)),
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

    pub fn get_cached_gh_cli_probe(&self, cache_key: &Option<String>) -> Option<GhCliProbeResult> {
        let guard = self.gh_cli_probe_cache.lock().ok()?;
        let entry = guard.as_ref()?;
        if &entry.cache_key == cache_key && entry.cached_at.elapsed() < GH_CLI_PROBE_CACHE_TTL {
            Some(entry.result.clone())
        } else {
            None
        }
    }

    pub fn set_cached_gh_cli_probe(&self, cache_key: Option<String>, result: GhCliProbeResult) {
        if let Ok(mut guard) = self.gh_cli_probe_cache.lock() {
            *guard = Some(GhCliProbeCacheEntry {
                cache_key,
                result,
                cached_at: Instant::now(),
            });
        }
    }

    pub fn invalidate_gh_cli_probe_cache(&self) {
        if let Ok(mut guard) = self.gh_cli_probe_cache.lock() {
            *guard = None;
        }
    }

    pub fn get_cached_habits(&self, days: Option<u32>) -> Option<WorkflowHabitsDto> {
        let guard = self.habits_cache.lock().ok()?;
        let entry = guard.get(&days)?;
        if entry.cached_at.elapsed() < HABITS_CACHE_TTL {
            Some(entry.data.clone())
        } else {
            None
        }
    }

    pub fn set_cached_habits(&self, days: Option<u32>, data: WorkflowHabitsDto) {
        if let Ok(mut guard) = self.habits_cache.lock() {
            guard.insert(
                days,
                HabitsCacheEntry {
                    data,
                    cached_at: Instant::now(),
                },
            );
        }
    }

    pub fn invalidate_habits_cache(&self) {
        if let Ok(mut guard) = self.habits_cache.lock() {
            guard.clear();
        }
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
        if matches!(
            event,
            HubEvent::IdeaCreated { .. }
                | HubEvent::ProjectUpdated { .. }
                | HubEvent::ProjectDeleted { .. }
                | HubEvent::HandoffCreated { .. }
                | HubEvent::SyncCompleted { .. }
                | HubEvent::SessionIndexed { .. }
                | HubEvent::WatcherSynced { .. }
                | HubEvent::WorkflowUpdated { .. }
                | HubEvent::RegistryUpdated { .. }
        ) {
            self.invalidate_habits_cache();
        }
        let _ = self.events.send(event);
    }
}
