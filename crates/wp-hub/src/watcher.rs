use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::Utc;
use notify_debouncer_mini::notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_mini::{new_debouncer, DebounceEventResult, DebouncedEventBatch, Debouncer};
use tokio::sync::{mpsc, Mutex as AsyncMutex};
use tokio::task::JoinHandle;
use wp_core::config::ResolvedClientRoots;
use wp_core::dto::common::{ClientSource, HubEvent};
use wp_core::dto::sessions::IndexSessionsRequest;
use wp_core::dto::sync::WatcherStatusDto;
use wp_core::workspace::strip_verbatim_prefix;

use crate::cli::is_truthy_env;
use crate::error::ApiError;
use crate::state::AppState;

const DEFAULT_DEBOUNCE_MS: u64 = 2000;
const DEFAULT_STARTUP_DELAY_MS: u64 = 2500;
const DEFAULT_AUTO_UPGRADE_BUDGET: usize = 30;
const IDLE_ACTIVITY_SYNC_MIN_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
struct WatchTarget {
    path: PathBuf,
    canon: PathBuf,
    client: ClientSource,
    recursive: RecursiveMode,
}

#[derive(Debug)]
enum WatchSignal {
    Clients(Vec<ClientSource>),
    RescanAll,
}

pub struct WatcherController {
    status: Mutex<WatcherStatusDto>,
    sync_lock: AsyncMutex<()>,
    last_activity_sync: Mutex<Option<Instant>>,
}

impl WatcherController {
    pub fn new(enabled: bool) -> Self {
        Self {
            status: Mutex::new(WatcherStatusDto {
                enabled,
                paused: false,
                state: if enabled {
                    "watching".to_string()
                } else {
                    "disabled".to_string()
                },
                watched_dirs: Vec::new(),
                last_sync_at: None,
                last_sync_duration_ms: None,
                last_indexed_files: 0,
                unimported_projects_count: 0,
                total_syncs: 0,
                last_error: None,
            }),
            sync_lock: AsyncMutex::new(()),
            last_activity_sync: Mutex::new(None),
        }
    }

    pub fn status(&self) -> WatcherStatusDto {
        self.status
            .lock()
            .map(|g| g.clone())
            .unwrap_or(WatcherStatusDto {
                enabled: false,
                paused: false,
                state: "error".to_string(),
                watched_dirs: Vec::new(),
                last_sync_at: None,
                last_sync_duration_ms: None,
                last_indexed_files: 0,
                unimported_projects_count: 0,
                total_syncs: 0,
                last_error: Some("watcher state lock poisoned".to_string()),
            })
    }

    pub fn is_paused(&self) -> bool {
        self.status.lock().map(|g| g.paused).unwrap_or(false)
    }

    pub fn set_watched_dirs(&self, dirs: Vec<String>, enabled: bool, error: Option<String>) {
        if let Ok(mut guard) = self.status.lock() {
            guard.enabled = enabled;
            guard.watched_dirs = dirs;
            guard.last_error = error;
            guard.state = if !enabled {
                "disabled".to_string()
            } else if guard.last_error.is_some() {
                "error".to_string()
            } else if guard.paused {
                "paused".to_string()
            } else {
                "watching".to_string()
            };
        }
    }

    pub fn set_paused(&self, paused: bool) -> WatcherStatusDto {
        if let Ok(mut guard) = self.status.lock() {
            guard.paused = paused;
            if guard.enabled {
                guard.state = if paused {
                    "paused".to_string()
                } else {
                    "watching".to_string()
                };
            }
            guard.clone()
        } else {
            self.status()
        }
    }

    pub fn update_unimported_count(&self, count: usize) -> bool {
        if let Ok(mut guard) = self.status.lock() {
            if guard.unimported_projects_count != count {
                guard.unimported_projects_count = count;
                return true;
            }
        }
        false
    }

    pub async fn run_incremental_sync(
        &self,
        state: &AppState,
        clients: Option<Vec<ClientSource>>,
        emit_if_unchanged: bool,
    ) -> Result<WatcherStatusDto, ApiError> {
        self.run_incremental_sync_with_budget(state, clients, emit_if_unchanged, None)
            .await
    }

    pub async fn run_incremental_sync_with_budget(
        &self,
        state: &AppState,
        clients: Option<Vec<ClientSource>>,
        emit_if_unchanged: bool,
        max_upgrade_files: Option<usize>,
    ) -> Result<WatcherStatusDto, ApiError> {
        let _guard = self.sync_lock.lock().await;

        let prev_unimported = {
            let mut st = self
                .status
                .lock()
                .map_err(|_| ApiError::internal("watcher state mutex poisoned"))?;
            st.state = "syncing".to_string();
            st.unimported_projects_count
        };
        let prev_total_syncs = self.status.lock().map(|st| st.total_syncs).unwrap_or(0);

        let started = Instant::now();
        let index_res = state
            .run_core(move |core| {
                core.index_sessions(IndexSessionsRequest {
                    clients,
                    max_upgrade_files,
                })
            })
            .await;

        let activity_res = match &index_res {
            Ok(idx) => {
                let activity_due = self
                    .last_activity_sync
                    .lock()
                    .ok()
                    .and_then(|g| *g)
                    .is_none_or(|t| t.elapsed() >= IDLE_ACTIVITY_SYNC_MIN_INTERVAL);
                let should_sync_activity = prev_total_syncs == 0
                    || emit_if_unchanged
                    || idx.indexed_files > 0
                    || activity_due;
                if should_sync_activity {
                    let res = state
                        .run_core(|core| core.sync_tracked_projects_activity())
                        .await;
                    if res.is_ok() {
                        if let Ok(mut g) = self.last_activity_sync.lock() {
                            *g = Some(Instant::now());
                        }
                    }
                    res
                } else {
                    Ok(wp_core::project_discovery::ProjectActivitySyncOutcome {
                        updated_projects: 0,
                        unimported_projects_count: prev_unimported,
                    })
                }
            }
            Err(_) => Ok(Default::default()),
        };

        let elapsed_ms = started.elapsed().as_millis() as u64;
        let synced_at = Utc::now().to_rfc3339();

        match (index_res, activity_res) {
            (Ok(idx), Ok(act)) => {
                let snapshot = {
                    let mut st = self
                        .status
                        .lock()
                        .map_err(|_| ApiError::internal("watcher state mutex poisoned"))?;
                    st.last_sync_at = Some(synced_at.clone());
                    st.last_sync_duration_ms = Some(elapsed_ms);
                    st.last_indexed_files = idx.indexed_files;
                    st.unimported_projects_count = act.unimported_projects_count;
                    st.total_syncs = st.total_syncs.saturating_add(1);
                    st.last_error = None;
                    st.state = if !st.enabled {
                        "disabled".to_string()
                    } else if st.paused {
                        "paused".to_string()
                    } else {
                        "watching".to_string()
                    };
                    st.clone()
                };

                if idx.indexed_files > 0 {
                    state.emit_event(HubEvent::SessionIndexed {
                        indexed_files: idx.indexed_files,
                        indexed_messages: idx.indexed_messages,
                    });
                    if prev_total_syncs > 0 && idx.indexed_messages > 0 {
                        if let Ok(Some((client, title, sid, proj_name))) = state
                            .run_core(|core| {
                                let recent = core.list_recent_sessions(None, Some(1))?;
                                let Some(hit) = recent.hits.into_iter().next() else {
                                    return Ok(None);
                                };
                                let proj_name = hit
                                    .project_path
                                    .as_deref()
                                    .and_then(|p| core.resolve_project(p).ok().map(|pr| pr.name));
                                Ok(Some((hit.client_source, hit.title, hit.id, proj_name)))
                            })
                            .await
                        {
                            state.emit_event(HubEvent::SessionReplyDetected {
                                client,
                                project_name: proj_name,
                                session_title: title,
                                session_id: sid,
                                detected_at: synced_at.clone(),
                            });
                        }
                    }
                }

                let changed = idx.indexed_files > 0
                    || act.updated_projects > 0
                    || prev_unimported != act.unimported_projects_count;

                if changed || emit_if_unchanged {
                    state.emit_event(HubEvent::WatcherSynced {
                        indexed_files: idx.indexed_files,
                        updated_projects: act.updated_projects,
                        unimported_projects_count: act.unimported_projects_count,
                        synced_at,
                    });
                }

                Ok(snapshot)
            }
            (Err(err), _) | (_, Err(err)) => {
                if let Ok(mut st) = self.status.lock() {
                    st.last_error = Some(err.to_string());
                    st.last_sync_duration_ms = Some(elapsed_ms);
                    st.state = if !st.enabled {
                        "disabled".to_string()
                    } else if st.paused {
                        "paused".to_string()
                    } else {
                        "watching".to_string()
                    };
                }
                Err(err)
            }
        }
    }

    pub async fn refresh_unimported_count(&self, state: &AppState) {
        if let Ok(act) = state
            .run_core(|core| core.sync_tracked_projects_activity())
            .await
        {
            let changed = self.update_unimported_count(act.unimported_projects_count);
            if changed || act.updated_projects > 0 {
                state.emit_event(HubEvent::WatcherSynced {
                    indexed_files: 0,
                    updated_projects: act.updated_projects,
                    unimported_projects_count: act.unimported_projects_count,
                    synced_at: Utc::now().to_rfc3339(),
                });
            }
        }
    }
}

pub struct RunningWatcher {
    debouncer: Option<Debouncer<RecommendedWatcher>>,
    worker_handle: Option<JoinHandle<()>>,
    startup_handle: Option<JoinHandle<()>>,
}

impl RunningWatcher {
    pub fn stop(mut self) {
        if let Some(h) = self.startup_handle.take() {
            h.abort();
        }
        if let Some(h) = self.worker_handle.take() {
            h.abort();
        }
        let _ = self.debouncer.take();
    }
}

pub fn start_auto_sync_watcher(state: AppState) -> RunningWatcher {
    if is_truthy_env("WP_DISABLE_AUTO_SYNC") {
        state.watcher.set_watched_dirs(Vec::new(), false, None);
        return RunningWatcher {
            debouncer: None,
            worker_handle: None,
            startup_handle: None,
        };
    }

    let roots = match state.core.resolved_client_roots() {
        Ok(r) => r,
        Err(err) => {
            state
                .watcher
                .set_watched_dirs(Vec::new(), false, Some(err.to_string()));
            return RunningWatcher {
                debouncer: None,
                worker_handle: None,
                startup_handle: None,
            };
        }
    };

    let custom_clients = state.core.list_custom_clients().unwrap_or_default();
    let targets = collect_watch_targets(&roots, state.core.data_root(), &custom_clients);
    let debounce_ms = std::env::var("WP_AUTO_SYNC_DEBOUNCE_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&v| v >= 50)
        .unwrap_or(DEFAULT_DEBOUNCE_MS);
    let explicit_startup_delay = std::env::var("WP_AUTO_SYNC_STARTUP_DELAY_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok());
    let isolated_env = is_truthy_env("WP_ISOLATED_CLIENTS") || is_truthy_env("WP_TEST_ISOLATE_ENV");
    let startup_delay_ms = explicit_startup_delay.or(if isolated_env {
        None
    } else {
        Some(DEFAULT_STARTUP_DELAY_MS)
    });

    let (tx, mut rx) = mpsc::channel::<WatchSignal>(16);
    let targets_for_cb = targets.clone();

    let debouncer_res = new_debouncer(
        Duration::from_millis(debounce_ms),
        move |res: DebounceEventResult| {
            let signal = match res {
                Ok(DebouncedEventBatch::Events(events)) => {
                    let mut clients: Vec<ClientSource> = Vec::new();
                    for ev in events {
                        let Some((client, rel_path)) =
                            classify_event_path(&ev.path, &targets_for_cb)
                        else {
                            continue;
                        };
                        if should_ignore_path(&rel_path) {
                            continue;
                        }
                        if !clients.contains(&client) {
                            clients.push(client);
                        }
                    }
                    if clients.is_empty() {
                        return;
                    }
                    WatchSignal::Clients(clients)
                }
                Ok(DebouncedEventBatch::Rescan) => WatchSignal::RescanAll,
                Ok(_) | Err(_) => return,
            };
            let _ = tx.try_send(signal);
        },
    );

    let mut debouncer = match debouncer_res {
        Ok(d) => Some(d),
        Err(err) => {
            state.watcher.set_watched_dirs(
                Vec::new(),
                true,
                Some(format!("failed to initialize file watcher: {err}")),
            );
            None
        }
    };

    let mut watched_display: Vec<String> = Vec::new();
    if let Some(ref mut d) = debouncer {
        for target in &targets {
            if d.watcher().watch(&target.path, target.recursive).is_ok() {
                let display = strip_verbatim_prefix(&target.path);
                if !watched_display.contains(&display) {
                    watched_display.push(display);
                }
            }
        }
        state.watcher.set_watched_dirs(watched_display, true, None);
    }

    let worker_state = state.clone();
    let worker_handle = Some(tokio::spawn(async move {
        while let Some(signal) = rx.recv().await {
            if worker_state.watcher.is_paused() {
                continue;
            }
            let clients = match signal {
                WatchSignal::Clients(mut c) => {
                    // Drain any coalesced signals queued while we were waking up.
                    let mut full_rescan = false;
                    while let Ok(more) = rx.try_recv() {
                        match more {
                            WatchSignal::Clients(more_c) => {
                                for item in more_c {
                                    if !c.contains(&item) {
                                        c.push(item);
                                    }
                                }
                            }
                            WatchSignal::RescanAll => {
                                full_rescan = true;
                            }
                        }
                    }
                    if full_rescan {
                        None
                    } else {
                        Some(c)
                    }
                }
                WatchSignal::RescanAll => {
                    while rx.try_recv().is_ok() {}
                    None
                }
            };
            let _ = worker_state
                .watcher
                .run_incremental_sync_with_budget(
                    &worker_state,
                    clients,
                    false,
                    Some(DEFAULT_AUTO_UPGRADE_BUDGET),
                )
                .await;
        }
    }));

    let startup_handle = startup_delay_ms.map(|delay_ms| {
        let startup_state = state;
        tokio::spawn(async move {
            if delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            }
            if startup_state.watcher.is_paused() {
                return;
            }
            let _ = startup_state
                .watcher
                .run_incremental_sync_with_budget(
                    &startup_state,
                    None,
                    false,
                    Some(DEFAULT_AUTO_UPGRADE_BUDGET),
                )
                .await;
        })
    });

    RunningWatcher {
        debouncer,
        worker_handle,
        startup_handle,
    }
}

fn collect_watch_targets(
    roots: &ResolvedClientRoots,
    data_root: &Path,
    custom_clients: &[wp_core::dto::workflows::CustomClientEntry],
) -> Vec<WatchTarget> {
    let mut out = Vec::new();
    let mut seen: HashSet<(String, bool)> = HashSet::new();

    let mut push_dir = |dir: PathBuf, client: ClientSource, recursive: RecursiveMode| {
        if !dir.is_dir() {
            return;
        }
        let canon = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        let key = (
            strip_verbatim_prefix(&canon).to_ascii_lowercase(),
            matches!(recursive, RecursiveMode::Recursive),
        );
        if seen.insert(key) {
            out.push(WatchTarget {
                path: dir,
                canon,
                client,
                recursive,
            });
        }
    };

    if let Some(ref codex) = roots.codex_home {
        push_dir(
            codex.join("sessions"),
            ClientSource::Codex,
            RecursiveMode::Recursive,
        );
        push_dir(
            codex.join("archived_sessions"),
            ClientSource::Codex,
            RecursiveMode::Recursive,
        );
        push_dir(
            codex.clone(),
            ClientSource::Codex,
            RecursiveMode::NonRecursive,
        );
    }

    if let Some(ref claude) = roots.claude_home {
        push_dir(
            claude.join("projects"),
            ClientSource::Claude,
            RecursiveMode::Recursive,
        );
        push_dir(
            claude.join("sessions"),
            ClientSource::Claude,
            RecursiveMode::Recursive,
        );
    }

    if let Some(ref ag) = roots.antigravity_root {
        push_dir(
            ag.join("brain"),
            ClientSource::Antigravity,
            RecursiveMode::Recursive,
        );
        push_dir(
            ag.clone(),
            ClientSource::Antigravity,
            RecursiveMode::NonRecursive,
        );
    }

    for extra_ag in wp_core::client_registry::resolve_antigravity_extra_roots(roots, custom_clients)
    {
        push_dir(
            extra_ag.join("brain"),
            ClientSource::Antigravity,
            RecursiveMode::Recursive,
        );
        push_dir(
            extra_ag,
            ClientSource::Antigravity,
            RecursiveMode::NonRecursive,
        );
    }

    for ud in wp_core::client_registry::resolve_t3_userdata_dirs(data_root, roots, custom_clients) {
        push_dir(
            ud.join("sessions"),
            ClientSource::T3,
            RecursiveMode::Recursive,
        );
        push_dir(ud, ClientSource::T3, RecursiveMode::NonRecursive);
    }

    for c in custom_clients {
        if let Some(sdir) =
            wp_core::client_registry::expand_user_path(&c.sessions_dir, roots.use_system_defaults)
        {
            let target_dir = if sdir.is_file() {
                sdir.parent().map(Path::to_path_buf).unwrap_or(sdir)
            } else {
                sdir
            };
            let cs = c
                .override_builtin_id
                .as_deref()
                .and_then(ClientSource::from_db_str)
                .or_else(|| ClientSource::from_db_str(&c.id))
                .unwrap_or(ClientSource::Manual);
            push_dir(target_dir, cs, RecursiveMode::Recursive);
        }
    }

    if !roots.use_system_defaults {
        if let Some(ref cindy) = roots.cindy_home {
            push_dir(
                cindy.join("sessions"),
                ClientSource::Cindy,
                RecursiveMode::Recursive,
            );
        }
        if let Some(ref cindy_global) = roots.cindy_global_home {
            push_dir(
                cindy_global.join("sessions"),
                ClientSource::Cindy,
                RecursiveMode::Recursive,
            );
        }
    }

    if let Some(ref t3) = roots.t3_export_dir {
        push_dir(t3.clone(), ClientSource::T3, RecursiveMode::Recursive);
    }

    out
}

pub(crate) fn should_ignore_path(path: &Path) -> bool {
    let raw = path.to_string_lossy().replace('\\', "/");
    let is_unix_abs = !cfg!(windows) && raw.starts_with('/');
    let segments: Vec<&str> = raw.split('/').filter(|s| !s.is_empty()).collect();
    let Some((&name, parents)) = segments.split_last() else {
        return true;
    };

    for (idx, seg) in parents.iter().enumerate() {
        let seg_lower = seg.to_ascii_lowercase();
        if matches!(
            seg_lower.as_str(),
            ".system_generated" | "scratch" | ".user_uploaded" | "node_modules" | ".git"
        ) {
            return true;
        }
        if seg_lower == "tmp" && !(is_unix_abs && idx == 0) {
            return true;
        }
    }

    let lower = name.to_ascii_lowercase();
    if lower.ends_with("-shm")
        || lower.ends_with(".tmp")
        || lower.ends_with(".lock")
        || lower.ends_with(".bak")
        || lower.ends_with(".part")
        || lower.ends_with(".crdownload")
        || lower.starts_with(".~")
    {
        return true;
    }

    let Some(ext) = Path::new(name).extension().and_then(|e| e.to_str()) else {
        return true;
    };
    !matches!(
        ext.to_ascii_lowercase().as_str(),
        "jsonl" | "zst" | "md" | "db" | "db-wal" | "json"
    )
}

fn classify_event_path(path: &Path, targets: &[WatchTarget]) -> Option<(ClientSource, PathBuf)> {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let clean_orig = strip_verbatim_prefix(&canon);
    let norm = clean_orig.to_ascii_lowercase();

    let mut best: Option<(usize, ClientSource, PathBuf)> = None;
    for t in targets {
        let base_orig = strip_verbatim_prefix(&t.canon);
        let base = base_orig.to_ascii_lowercase();
        let rel_opt = if norm == base {
            Some(PathBuf::new())
        } else if let Some(rest) = norm.strip_prefix(&base) {
            let sep_ok = rest.starts_with('/') || rest.starts_with('\\');
            if !sep_ok {
                None
            } else {
                let inner = &rest[1..];
                if matches!(t.recursive, RecursiveMode::Recursive)
                    || (!inner.contains('/') && !inner.contains('\\'))
                {
                    let rel_str = clean_orig.get(base_orig.len() + 1..).unwrap_or(inner);
                    Some(PathBuf::from(rel_str))
                } else {
                    None
                }
            }
        } else {
            None
        };

        if let Some(rel) = rel_opt {
            if best.as_ref().is_none_or(|(len, _, _)| base.len() > *len) {
                best = Some((base.len(), t.client, rel));
            }
        }
    }
    best.map(|(_, client, rel)| (client, rel))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn ignores_sqlite_shm_and_temp_artifacts_but_keeps_wal() {
        assert!(should_ignore_path(Path::new(
            "conversation_summaries.db-shm"
        )));
        assert!(should_ignore_path(Path::new("rollout.jsonl.tmp")));
        assert!(should_ignore_path(Path::new("index.lock")));
        assert!(!should_ignore_path(Path::new(
            "conversation_summaries.db-wal"
        )));
        assert!(!should_ignore_path(Path::new("rollout-001.jsonl")));
        assert!(!should_ignore_path(Path::new("rollout-001.jsonl.zst")));
        assert!(!should_ignore_path(Path::new("uuid-123/task.md")));
        assert!(!should_ignore_path(Path::new(
            "uuid-123/task.md.metadata.json"
        )));
        assert!(!should_ignore_path(Path::new("conversation_summaries.db")));
    }

    #[test]
    fn ignores_antigravity_system_generated_noisy_dirs_and_non_session_extensions() {
        assert!(should_ignore_path(Path::new(
            "brain/uuid-1/.system_generated/logs/transcript.jsonl"
        )));
        assert!(should_ignore_path(Path::new(
            "C:\\Users\\demo\\.gemini\\antigravity\\brain\\uuid-1\\.system_generated\\steps\\001\\output.json"
        )));
        assert!(should_ignore_path(Path::new(
            "brain/uuid-1/scratch/draft.md"
        )));
        assert!(should_ignore_path(Path::new(
            "brain/uuid-1/.user_uploaded/note.md"
        )));
        assert!(should_ignore_path(Path::new(
            "brain/uuid-1/node_modules/pkg/readme.md"
        )));
        assert!(should_ignore_path(Path::new("brain/uuid-1/.git/HEAD.json")));
        assert!(should_ignore_path(Path::new("brain/uuid-1/tmp/cache.json")));

        // Non-session extensions & extensionless files must be ignored
        assert!(should_ignore_path(Path::new("conversations/abc.pb")));
        assert!(should_ignore_path(Path::new("brain/uuid-1/screenshot.png")));
        assert!(should_ignore_path(Path::new("brain/uuid-1/debug.log")));
        assert!(should_ignore_path(Path::new("brain/uuid-1/plain.txt")));
        assert!(should_ignore_path(Path::new("brain/uuid-1/no_extension")));
    }

    #[test]
    fn collect_watch_targets_excludes_antigravity_conversations_and_delays_startup() {
        assert_eq!(DEFAULT_STARTUP_DELAY_MS, 2500);
        assert_eq!(DEFAULT_AUTO_UPGRADE_BUDGET, 30);

        let tmp = TempDir::new().unwrap();
        let ag_root = tmp.path().join("antigravity");
        std::fs::create_dir_all(ag_root.join("brain")).unwrap();
        std::fs::create_dir_all(ag_root.join("conversations")).unwrap();

        let roots = ResolvedClientRoots {
            antigravity_root: Some(ag_root.clone()),
            ..Default::default()
        };
        let targets = collect_watch_targets(&roots, tmp.path(), &[]);
        assert!(targets
            .iter()
            .any(|t| t.path == ag_root.join("brain")
                && matches!(t.recursive, RecursiveMode::Recursive)));
        assert!(targets
            .iter()
            .any(|t| t.path == ag_root && matches!(t.recursive, RecursiveMode::NonRecursive)));
        assert!(
            !targets.iter().any(|t| t.path.ends_with("conversations")),
            "antigravity/conversations must not be watched"
        );
    }
}
