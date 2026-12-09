use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::Json;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{oneshot, Semaphore};
use uuid::Uuid;
use wp_core::dto::common::HubEvent;
use wp_core::dto::github::{
    DispatchWorkflowRequest, GitHubAccountStatusDto, GitHubActionsRunItemDto, GitHubAuthOptionsDto,
    GitHubAutoMatchResponse, GitHubOAuthFlowStatusDto, GitHubPrDetailDto, GitHubRepoItemDto,
    GitHubRunnerTokenDto, GitHubWorkflowDispatchDto, ImportGitHubReposRequest,
    ImportGitHubReposResponse, SaveGitHubTokenRequest, StartGitHubOAuthRequest,
};
use wp_core::dto::progress::ProjectProgressDetailDto;
use wp_core::github::{validate_github_repo_slug, LinkedGitHubProjectSyncTarget};

use crate::cli::is_truthy_env;
use crate::error::{ApiError, AppJson, AppQuery, OptionalJson};
use crate::github_client::DeviceTokenPollOutcome;
use crate::state::{
    AppState, OAuthFlowRecord, DEFAULT_GITHUB_MANUAL_SYNC_COOLDOWN_SECS,
    DEFAULT_GITHUB_SNAPSHOT_TTL_SECS, GITHUB_AUTO_SYNC_COOLDOWN,
};
use crate::sys;

const OAUTH_FLOW_TTL: Duration = Duration::from_secs(15 * 60);
const DEFAULT_OAUTH_SCOPE: &str = "repo read:user";
const DEFAULT_VERIFICATION_URI: &str = "https://github.com/login/device";

#[derive(Debug, Clone, Deserialize, Default)]
pub struct RefreshQuery {
    pub refresh: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ActionsRunsQuery {
    pub branch: Option<String>,
    pub limit: Option<usize>,
}

fn mask_client_id(raw: &str) -> String {
    let chars: Vec<char> = raw.trim().chars().collect();
    if chars.len() <= 8 {
        return "••••••••".to_string();
    }
    let head: String = chars.iter().take(4).collect();
    let tail: String = chars.iter().skip(chars.len() - 4).collect();
    format!("{head}••••{tail}")
}

fn resolve_gh_bin() -> Option<String> {
    if let Ok(raw) = std::env::var("WP_GH_BIN") {
        let trimmed = raw.trim().to_string();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    if is_truthy_env("WP_ISOLATED_CLIENTS") || is_truthy_env("WP_TEST_ISOLATE_ENV") {
        return None;
    }
    #[cfg(not(windows))]
    {
        if let Some(path_os) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_os) {
                let candidate = dir.join("gh");
                if candidate.is_file() {
                    return Some("gh".to_string());
                }
            }
        }
        for std_path in ["/usr/bin/gh", "/usr/local/bin/gh", "/opt/homebrew/bin/gh"] {
            if std::path::Path::new(std_path).is_file() {
                return Some(std_path.to_string());
            }
        }
    }
    Some("gh".to_string())
}

fn parse_gh_username(output: &str) -> Option<String> {
    for line in output.lines() {
        let trimmed = line.trim();
        for needle in [
            "Logged in to github.com account ",
            "Logged in to github.com as ",
        ] {
            if let Some(rest) = trimmed.split_once(needle).map(|(_, r)| r) {
                let candidate = rest
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_');
                if !candidate.is_empty() {
                    return Some(candidate.to_string());
                }
            }
        }
    }
    None
}

pub(crate) fn extract_device_code(text: &str) -> Option<String> {
    for raw_tok in text.split_whitespace() {
        let tok = raw_tok.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
        if tok.len() == 9 {
            let bytes = tok.as_bytes();
            if bytes[4] == b'-'
                && bytes[0..4]
                    .iter()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                && bytes[5..9]
                    .iter()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            {
                return Some(tok.to_string());
            }
        }
    }
    None
}

fn extract_verification_uri(text: &str) -> Option<String> {
    for raw_tok in text.split_whitespace() {
        let tok = raw_tok.trim_matches(|c: char| {
            matches!(c, '"' | '\'' | '(' | ')' | '[' | ']' | '.' | ',' | ';')
        });
        if tok.starts_with("https://github.com/login/device")
            || tok.starts_with("https://") && tok.contains("/login/device")
        {
            return Some(tok.to_string());
        }
    }
    None
}

fn probe_gh_cli_sync() -> (bool, bool, Option<String>) {
    let Some(gh_bin) = resolve_gh_bin() else {
        return (false, false, None);
    };

    let mut ver_cmd = std::process::Command::new(&gh_bin);
    sys::configure_background_command(&mut ver_cmd);
    ver_cmd.arg("--version");
    let Ok(ver_out) = ver_cmd.output() else {
        return (false, false, None);
    };
    if !ver_out.status.success() {
        return (false, false, None);
    }

    let mut st_cmd = std::process::Command::new(&gh_bin);
    sys::configure_background_command(&mut st_cmd);
    st_cmd.args(["auth", "status", "--hostname", "github.com"]);
    let Ok(st_out) = st_cmd.output() else {
        return (true, false, None);
    };

    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&st_out.stdout),
        String::from_utf8_lossy(&st_out.stderr)
    );
    let username = parse_gh_username(&combined);
    let logged_in = st_out.status.success() && username.is_some();
    (true, logged_in, if logged_in { username } else { None })
}

fn read_gh_cli_token_sync() -> Result<String, ApiError> {
    let gh_bin = resolve_gh_bin().ok_or_else(|| {
        ApiError::validation("GitHub CLI (gh) is not available in this environment")
    })?;
    let mut cmd = std::process::Command::new(&gh_bin);
    sys::configure_background_command(&mut cmd);
    cmd.args(["auth", "token", "--hostname", "github.com"]);
    let out = cmd
        .output()
        .map_err(|err| ApiError::validation(format!("Failed to invoke GitHub CLI: {err}")))?;
    if !out.status.success() {
        return Err(ApiError::validation(
            "Local GitHub CLI is not logged in to github.com",
        ));
    }
    let token = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if token.is_empty() {
        return Err(ApiError::validation(
            "Local GitHub CLI returned an empty token",
        ));
    }
    Ok(token)
}

async fn finalize_github_connection(
    state: &AppState,
    token: &str,
    auto_match_after: bool,
) -> Result<(GitHubAccountStatusDto, usize), ApiError> {
    let clean_token = token.trim().to_string();
    if clean_token.is_empty() {
        return Err(ApiError::validation("GitHub token cannot be empty"));
    }

    let username = state.github_client.verify_user(&clean_token).await?;
    state
        .run_core({
            let tok = clean_token.clone();
            let user = username.clone();
            move |core| core.save_github_account(&tok, &user)
        })
        .await?;

    let mut cached_repos: Vec<GitHubRepoItemDto> = Vec::new();
    if let Ok(repos) = state.github_client.list_user_repos(&clean_token).await {
        cached_repos = repos.clone();
        let _ = state
            .run_core(move |core| core.save_github_repos_catalog(&repos))
            .await;
    }

    let mut matched_count = 0usize;
    if auto_match_after {
        if let Ok(match_res) = state
            .run_core({
                let repos = cached_repos.clone();
                move |core| core.auto_match_projects_to_github(&repos)
            })
            .await
        {
            matched_count = match_res.matched.len();
            let sem = Arc::new(Semaphore::new(4));
            let mut handles = Vec::new();
            for item in match_res.matched.iter().take(8) {
                let repo_slug = item.github_repo.clone();
                let cli = state.github_client.clone();
                let st = state.clone();
                let tok = clean_token.clone();
                let permit_sem = Arc::clone(&sem);
                handles.push(tokio::spawn(async move {
                    let Ok(_permit) = permit_sem.acquire().await else {
                        return;
                    };
                    if let Ok(snap) = cli.fetch_repo_snapshot(&tok, &repo_slug).await {
                        let _ = st
                            .run_core(move |core| core.save_github_repo_snapshot(&snap))
                            .await;
                    }
                }));
            }
            for h in handles {
                let _ = h.await;
            }
            for item in &match_res.matched {
                if let Ok(proj) = state
                    .run_core({
                        let pid = item.project_id.clone();
                        move |core| core.resolve_project(&pid)
                    })
                    .await
                {
                    state.emit_event(HubEvent::ProjectUpdated {
                        project_id: proj.id,
                        slug: proj.slug,
                        status: proj.status,
                    });
                }
            }
        }
    }

    let status = state
        .run_core(|core| core.get_github_account_status())
        .await?;
    Ok((status, matched_count))
}

fn prune_stale_oauth_flows(state: &AppState) {
    if let Ok(mut map) = state.github_oauth_flows.lock() {
        let now = Instant::now();
        map.retain(|_, rec| now.duration_since(rec.created_at) < OAUTH_FLOW_TTL);
    }
}

fn update_oauth_flow<F>(state: &AppState, flow_id: &str, f: F)
where
    F: FnOnce(&mut GitHubOAuthFlowStatusDto),
{
    if let Ok(mut map) = state.github_oauth_flows.lock() {
        if let Some(rec) = map.get_mut(flow_id) {
            f(&mut rec.status);
        }
    }
}

pub async fn get_status(
    State(state): State<AppState>,
) -> Result<Json<GitHubAccountStatusDto>, ApiError> {
    let status = state
        .run_core(|core| core.get_github_account_status())
        .await?;
    Ok(Json(status))
}

pub async fn get_auth_options(
    State(state): State<AppState>,
) -> Result<Json<GitHubAuthOptionsDto>, ApiError> {
    let oauth_client_id = state
        .run_core(|core| core.effective_github_oauth_client_id())
        .await?;
    let cache_key = resolve_gh_bin();
    let probe = if cache_key.is_none() {
        crate::state::GhCliProbeResult {
            gh_cli_available: false,
            gh_cli_logged_in: false,
            gh_cli_username: None,
        }
    } else if let Some(cached) = state.get_cached_gh_cli_probe(&cache_key) {
        cached
    } else {
        let (gh_cli_available, gh_cli_logged_in, gh_cli_username) = match tokio::time::timeout(
            std::time::Duration::from_secs(3),
            tokio::task::spawn_blocking(probe_gh_cli_sync),
        )
        .await
        {
            Ok(Ok(res)) => res,
            _ => (false, false, None),
        };
        let res = crate::state::GhCliProbeResult {
            gh_cli_available,
            gh_cli_logged_in,
            gh_cli_username,
        };
        state.set_cached_gh_cli_probe(cache_key, res.clone());
        res
    };

    let gh_cli_available = probe.gh_cli_available;
    let gh_cli_logged_in = probe.gh_cli_logged_in;
    let gh_cli_username = probe.gh_cli_username;

    let oauth_client_id_configured = oauth_client_id.is_some();
    let oauth_client_id_preview = oauth_client_id.as_deref().map(mask_client_id);
    let browser_login_available = oauth_client_id_configured || gh_cli_available;
    let preferred_mode = if oauth_client_id_configured {
        "device_flow"
    } else if gh_cli_available {
        "gh_cli_web"
    } else {
        "pat_only"
    }
    .to_string();

    Ok(Json(GitHubAuthOptionsDto {
        oauth_client_id_configured,
        oauth_client_id_preview,
        gh_cli_available,
        gh_cli_logged_in,
        gh_cli_username,
        browser_login_available,
        preferred_mode,
    }))
}

pub async fn connect_gh_cli(
    State(state): State<AppState>,
) -> Result<Json<GitHubAccountStatusDto>, ApiError> {
    let token = tokio::task::spawn_blocking(read_gh_cli_token_sync)
        .await
        .map_err(|err| ApiError::internal(format!("gh CLI task failed: {err}")))??;
    let (status, _) = finalize_github_connection(&state, &token, true).await?;
    state.invalidate_gh_cli_probe_cache();
    Ok(Json(status))
}

pub async fn start_oauth(
    State(state): State<AppState>,
    OptionalJson(req): OptionalJson<StartGitHubOAuthRequest>,
) -> Result<Json<GitHubOAuthFlowStatusDto>, ApiError> {
    prune_stale_oauth_flows(&state);

    let should_open_browser = req.open_browser.unwrap_or(true) && !state.no_gui_open;
    let explicit_client_id = req
        .client_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let configured_client_id = state
        .run_core(|core| core.effective_github_oauth_client_id())
        .await?;
    let client_id = explicit_client_id.or(configured_client_id);

    if let Some(cid) = client_id {
        let dto = start_native_device_flow(state, cid, should_open_browser).await?;
        return Ok(Json(dto));
    }

    let Some(gh_bin) = resolve_gh_bin() else {
        return Err(ApiError::validation(
            "Configure a GitHub OAuth Client ID or install GitHub CLI (gh) to use browser login",
        ));
    };

    let dto = start_gh_cli_web_flow(state, gh_bin, should_open_browser).await?;
    Ok(Json(dto))
}

async fn start_native_device_flow(
    state: AppState,
    client_id: String,
    should_open_browser: bool,
) -> Result<GitHubOAuthFlowStatusDto, ApiError> {
    let code_resp = state
        .github_client
        .request_device_code(&client_id, DEFAULT_OAUTH_SCOPE)
        .await?;

    let browser_opened = if should_open_browser {
        sys::open_browser_url(&code_resp.verification_uri).is_ok()
    } else {
        false
    };

    let flow_id = Uuid::new_v4().to_string();
    let expires_at =
        (Utc::now() + chrono::Duration::seconds(code_resp.expires_in as i64)).to_rfc3339();

    let dto = GitHubOAuthFlowStatusDto {
        flow_id: flow_id.clone(),
        mode: "device_flow".to_string(),
        status: "pending".to_string(),
        user_code: Some(code_resp.user_code.clone()),
        verification_uri: code_resp.verification_uri.clone(),
        browser_opened,
        expires_at: Some(expires_at),
        interval_sec: code_resp.interval,
        account: None,
        matched_count: None,
        error: None,
    };

    let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
    {
        let mut map = state
            .github_oauth_flows
            .lock()
            .map_err(|_| ApiError::internal("oauth flow lock poisoned"))?;
        map.insert(
            flow_id.clone(),
            OAuthFlowRecord {
                status: dto.clone(),
                created_at: Instant::now(),
                cancel_tx: Some(cancel_tx),
            },
        );
    }

    let bg_state = state.clone();
    let bg_flow_id = flow_id.clone();
    let device_code = code_resp.device_code;
    let deadline = Instant::now() + Duration::from_secs(code_resp.expires_in.min(900));
    let mut poll_interval = Duration::from_secs(code_resp.interval.max(1));

    tokio::spawn(async move {
        let mut consecutive_net_errors: u8 = 0;
        loop {
            if Instant::now() >= deadline {
                update_oauth_flow(&bg_state, &bg_flow_id, |s| {
                    s.status = "expired".to_string();
                    s.error = Some("Authorization code expired".to_string());
                });
                break;
            }

            tokio::select! {
                _ = &mut cancel_rx => {
                    update_oauth_flow(&bg_state, &bg_flow_id, |s| {
                        s.status = "cancelled".to_string();
                    });
                    break;
                }
                _ = tokio::time::sleep(poll_interval) => {}
            }

            match bg_state
                .github_client
                .poll_device_access_token(&client_id, &device_code)
                .await
            {
                Ok(DeviceTokenPollOutcome::Authorized(token)) => {
                    match finalize_github_connection(&bg_state, &token, true).await {
                        Ok((account, matched_count)) => {
                            update_oauth_flow(&bg_state, &bg_flow_id, |s| {
                                s.status = "completed".to_string();
                                s.account = Some(account);
                                s.matched_count = Some(matched_count);
                                s.error = None;
                            });
                        }
                        Err(err) => {
                            update_oauth_flow(&bg_state, &bg_flow_id, |s| {
                                s.status = "failed".to_string();
                                s.error = Some(err.to_string());
                            });
                        }
                    }
                    break;
                }
                Ok(DeviceTokenPollOutcome::Pending) => {
                    consecutive_net_errors = 0;
                }
                Ok(DeviceTokenPollOutcome::SlowDown(next_sec)) => {
                    consecutive_net_errors = 0;
                    let secs = next_sec.unwrap_or_else(|| poll_interval.as_secs() + 5);
                    poll_interval = Duration::from_secs(secs.max(5));
                    update_oauth_flow(&bg_state, &bg_flow_id, |s| {
                        s.interval_sec = poll_interval.as_secs();
                    });
                }
                Ok(DeviceTokenPollOutcome::Expired) => {
                    update_oauth_flow(&bg_state, &bg_flow_id, |s| {
                        s.status = "expired".to_string();
                        s.error = Some("Authorization code expired".to_string());
                    });
                    break;
                }
                Ok(DeviceTokenPollOutcome::Denied) => {
                    update_oauth_flow(&bg_state, &bg_flow_id, |s| {
                        s.status = "failed".to_string();
                        s.error = Some("Authorization denied by user".to_string());
                    });
                    break;
                }
                Ok(DeviceTokenPollOutcome::Error(msg)) => {
                    update_oauth_flow(&bg_state, &bg_flow_id, |s| {
                        s.status = "failed".to_string();
                        s.error = Some(msg);
                    });
                    break;
                }
                Err(err) => {
                    consecutive_net_errors = consecutive_net_errors.saturating_add(1);
                    if consecutive_net_errors >= 5 {
                        update_oauth_flow(&bg_state, &bg_flow_id, |s| {
                            s.status = "failed".to_string();
                            s.error = Some(err.to_string());
                        });
                        break;
                    }
                }
            }
        }
    });

    Ok(dto)
}

async fn start_gh_cli_web_flow(
    state: AppState,
    gh_bin: String,
    should_open_browser: bool,
) -> Result<GitHubOAuthFlowStatusDto, ApiError> {
    let mut cmd = tokio::process::Command::new(&gh_bin);
    sys::configure_background_tokio_command(&mut cmd);
    sys::apply_github_proxy_env_tokio(&mut cmd);
    cmd.args([
        "auth",
        "login",
        "--hostname",
        "github.com",
        "--git-protocol",
        "https",
        "--web",
        "--skip-ssh-key",
        "--scopes",
        "repo,read:user",
    ])
    .env_remove("GH_TOKEN")
    .env_remove("GITHUB_TOKEN")
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);

    if !should_open_browser {
        let noop = if cfg!(windows) { "rem" } else { "true" };
        cmd.env("GH_BROWSER", noop);
    }

    let mut child = cmd.spawn().map_err(|err| {
        ApiError::validation(format!(
            "Failed to launch GitHub CLI browser login ({gh_bin}): {err}"
        ))
    })?;

    let mut stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let (line_tx, mut line_rx) = tokio::sync::mpsc::channel::<String>(64);
    if let Some(out) = stdout {
        let tx = line_tx.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(out).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if tx.send(line).await.is_err() {
                    break;
                }
            }
        });
    }
    if let Some(err) = stderr {
        let tx = line_tx.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(err).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if tx.send(line).await.is_err() {
                    break;
                }
            }
        });
    }
    drop(line_tx);

    let mut user_code: Option<String> = None;
    let mut verification_uri = DEFAULT_VERIFICATION_URI.to_string();
    let mut gh_opened_browser = false;
    let mut gh_open_failed = false;
    let mut last_line = String::new();

    let wait_deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    while user_code.is_none() {
        let rem = wait_deadline.saturating_duration_since(tokio::time::Instant::now());
        if rem.is_zero() {
            break;
        }
        match tokio::time::timeout(rem, line_rx.recv()).await {
            Ok(Some(line)) => {
                if !line.trim().is_empty() {
                    last_line = line.trim().to_string();
                }
                if let Some(uri) = extract_verification_uri(&line) {
                    verification_uri = uri;
                }
                if line.contains("Opening http") {
                    gh_opened_browser = true;
                }
                if line.contains("Failed opening") {
                    gh_open_failed = true;
                }
                if let Some(code) = extract_device_code(&line) {
                    user_code = Some(code);
                    break;
                }
            }
            Ok(None) => break,
            Err(_) => break,
        }
    }

    if user_code.is_none() {
        let _ = child.kill().await;
        let detail = if last_line.is_empty() {
            "GitHub CLI did not return a device authorization code".to_string()
        } else {
            format!("GitHub CLI did not return a device code: {last_line}")
        };
        return Err(ApiError::validation(detail));
    }

    // Advance gh's "Press Enter to open..." prompt if stdin is waiting.
    if let Some(mut s) = stdin.take() {
        let _ = s.write_all(b"\n").await;
        let _ = s.flush().await;
    }

    // Briefly observe if gh itself launched the browser; if not, open directly via OS handler.
    if should_open_browser && !gh_opened_browser {
        let settle = tokio::time::Instant::now() + Duration::from_millis(450);
        while tokio::time::Instant::now() < settle {
            let rem = settle.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(rem, line_rx.recv()).await {
                Ok(Some(line)) => {
                    if let Some(uri) = extract_verification_uri(&line) {
                        verification_uri = uri;
                    }
                    if line.contains("Opening http") {
                        gh_opened_browser = true;
                        break;
                    }
                    if line.contains("Failed opening") {
                        gh_open_failed = true;
                        break;
                    }
                }
                _ => break,
            }
        }
    }

    let browser_opened = if !should_open_browser {
        false
    } else if gh_opened_browser && !gh_open_failed {
        true
    } else {
        sys::open_browser_url(&verification_uri).is_ok()
    };

    let flow_id = Uuid::new_v4().to_string();
    let expires_at = (Utc::now() + chrono::Duration::seconds(900)).to_rfc3339();
    let dto = GitHubOAuthFlowStatusDto {
        flow_id: flow_id.clone(),
        mode: "gh_cli_web".to_string(),
        status: "pending".to_string(),
        user_code,
        verification_uri,
        browser_opened,
        expires_at: Some(expires_at),
        interval_sec: 3,
        account: None,
        matched_count: None,
        error: None,
    };

    let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
    {
        let mut map = state
            .github_oauth_flows
            .lock()
            .map_err(|_| ApiError::internal("oauth flow lock poisoned"))?;
        map.insert(
            flow_id.clone(),
            OAuthFlowRecord {
                status: dto.clone(),
                created_at: Instant::now(),
                cancel_tx: Some(cancel_tx),
            },
        );
    }

    let bg_state = state.clone();
    let bg_flow_id = flow_id.clone();

    tokio::spawn(async move {
        let drain_task = tokio::spawn(async move {
            let mut last = String::new();
            while let Some(line) = line_rx.recv().await {
                let t = line.trim();
                if !t.is_empty() {
                    last = t.to_string();
                }
            }
            last
        });

        let wait_outcome = tokio::select! {
            _ = &mut cancel_rx => {
                let _ = child.kill().await;
                Err("cancelled".to_string())
            }
            _ = tokio::time::sleep(Duration::from_secs(900)) => {
                let _ = child.kill().await;
                Err("expired".to_string())
            }
            status_res = child.wait() => {
                Ok(status_res)
            }
        };

        match wait_outcome {
            Err(kind) if kind == "cancelled" => {
                update_oauth_flow(&bg_state, &bg_flow_id, |s| {
                    s.status = "cancelled".to_string();
                });
            }
            Err(_) => {
                update_oauth_flow(&bg_state, &bg_flow_id, |s| {
                    s.status = "expired".to_string();
                    s.error = Some("Authorization timed out".to_string());
                });
            }
            Ok(Ok(exit)) if exit.success() => {
                match tokio::task::spawn_blocking(read_gh_cli_token_sync).await {
                    Ok(Ok(token)) => {
                        match finalize_github_connection(&bg_state, &token, true).await {
                            Ok((account, matched_count)) => {
                                update_oauth_flow(&bg_state, &bg_flow_id, |s| {
                                    s.status = "completed".to_string();
                                    s.account = Some(account);
                                    s.matched_count = Some(matched_count);
                                    s.error = None;
                                });
                            }
                            Err(err) => {
                                update_oauth_flow(&bg_state, &bg_flow_id, |s| {
                                    s.status = "failed".to_string();
                                    s.error = Some(err.to_string());
                                });
                            }
                        }
                    }
                    Ok(Err(err)) => {
                        update_oauth_flow(&bg_state, &bg_flow_id, |s| {
                            s.status = "failed".to_string();
                            s.error = Some(err.to_string());
                        });
                    }
                    Err(err) => {
                        update_oauth_flow(&bg_state, &bg_flow_id, |s| {
                            s.status = "failed".to_string();
                            s.error = Some(format!("Failed reading gh token: {err}"));
                        });
                    }
                }
            }
            Ok(Ok(_)) => {
                let last_msg = drain_task.await.unwrap_or_default();
                let lower = last_msg.to_ascii_lowercase();
                let is_net_err = lower.contains("wsarecv")
                    || lower.contains("timed out")
                    || lower.contains("connection reset")
                    || lower.contains("dial tcp")
                    || lower.contains("eof")
                    || lower.contains("tls");
                let friendly = if last_msg.is_empty() {
                    "GitHub browser authorization did not complete".to_string()
                } else if is_net_err {
                    format!(
                        "连接 GitHub 授权接口超时或中断，请确认系统代理正常后重试（若本机 gh 已登录可直接点击右侧「关联」按钮）。详情：{last_msg}"
                    )
                } else {
                    last_msg
                };
                update_oauth_flow(&bg_state, &bg_flow_id, |s| {
                    s.status = "failed".to_string();
                    s.error = Some(friendly);
                });
            }
            Ok(Err(err)) => {
                update_oauth_flow(&bg_state, &bg_flow_id, |s| {
                    s.status = "failed".to_string();
                    s.error = Some(format!("Failed waiting for GitHub CLI: {err}"));
                });
            }
        }
    });

    Ok(dto)
}

pub async fn get_oauth_status(
    State(state): State<AppState>,
    Path(flow_id): Path<String>,
) -> Result<Json<GitHubOAuthFlowStatusDto>, ApiError> {
    let map = state
        .github_oauth_flows
        .lock()
        .map_err(|_| ApiError::internal("oauth flow lock poisoned"))?;
    let rec = map
        .get(flow_id.trim())
        .ok_or_else(|| ApiError::not_found("GitHub OAuth flow not found"))?;
    Ok(Json(rec.status.clone()))
}

pub async fn cancel_oauth(
    State(state): State<AppState>,
    Path(flow_id): Path<String>,
) -> Result<Json<GitHubOAuthFlowStatusDto>, ApiError> {
    let mut map = state
        .github_oauth_flows
        .lock()
        .map_err(|_| ApiError::internal("oauth flow lock poisoned"))?;
    let rec = map
        .get_mut(flow_id.trim())
        .ok_or_else(|| ApiError::not_found("GitHub OAuth flow not found"))?;
    if let Some(tx) = rec.cancel_tx.take() {
        let _ = tx.send(());
    }
    if rec.status.status == "pending" {
        rec.status.status = "cancelled".to_string();
    }
    Ok(Json(rec.status.clone()))
}

pub async fn save_token(
    State(state): State<AppState>,
    AppJson(req): AppJson<SaveGitHubTokenRequest>,
) -> Result<Json<GitHubAccountStatusDto>, ApiError> {
    let (status, _) = finalize_github_connection(&state, &req.token, false).await?;
    state.invalidate_gh_cli_probe_cache();
    Ok(Json(status))
}

pub async fn clear_token(
    State(state): State<AppState>,
) -> Result<Json<GitHubAccountStatusDto>, ApiError> {
    let status = state.run_core(|core| core.clear_github_account()).await?;
    state.invalidate_gh_cli_probe_cache();
    Ok(Json(status))
}

pub async fn list_repos(
    State(state): State<AppState>,
    AppQuery(q): AppQuery<RefreshQuery>,
) -> Result<Json<Vec<GitHubRepoItemDto>>, ApiError> {
    let cached = state
        .run_core(|core| core.list_cached_github_repos())
        .await?;
    if !q.refresh.unwrap_or(false) && !cached.is_empty() {
        return Ok(Json(cached));
    }

    let Some(token) = state
        .run_core(|core| core.get_github_token_internal())
        .await?
    else {
        return Ok(Json(cached));
    };

    let repos = state.github_client.list_user_repos(&token).await?;
    let repos_clone = repos.clone();
    state
        .run_core(move |core| core.save_github_repos_catalog(&repos_clone))
        .await?;
    Ok(Json(repos))
}

pub async fn auto_match(
    State(state): State<AppState>,
    OptionalJson(_): OptionalJson<serde_json::Value>,
) -> Result<Json<GitHubAutoMatchResponse>, ApiError> {
    let mut repos = state
        .run_core(|core| core.list_cached_github_repos())
        .await?;
    let token_opt = state
        .run_core(|core| core.get_github_token_internal())
        .await?;

    if repos.is_empty() {
        if let Some(ref token) = token_opt {
            if let Ok(fetched) = state.github_client.list_user_repos(token).await {
                let fetched_c = fetched.clone();
                let _ = state
                    .run_core(move |core| core.save_github_repos_catalog(&fetched_c))
                    .await;
                repos = fetched;
            }
        }
    }

    let result = state
        .run_core(move |core| core.auto_match_projects_to_github(&repos))
        .await?;

    if let Some(token) = token_opt {
        let sem = Arc::new(Semaphore::new(4));
        let mut handles = Vec::new();
        for item in result.matched.iter().take(8) {
            let repo_slug = item.github_repo.clone();
            let cli = state.github_client.clone();
            let st = state.clone();
            let tok = token.clone();
            let permit_sem = Arc::clone(&sem);
            handles.push(tokio::spawn(async move {
                let Ok(_permit) = permit_sem.acquire().await else {
                    return;
                };
                if let Ok(snap) = cli.fetch_repo_snapshot(&tok, &repo_slug).await {
                    let _ = st
                        .run_core(move |core| core.save_github_repo_snapshot(&snap))
                        .await;
                }
            }));
        }
        for h in handles {
            let _ = h.await;
        }
    }

    for item in &result.matched {
        if let Ok(proj) = state
            .run_core({
                let pid = item.project_id.clone();
                move |core| core.resolve_project(&pid)
            })
            .await
        {
            state.emit_event(HubEvent::ProjectUpdated {
                project_id: proj.id,
                slug: proj.slug,
                status: proj.status,
            });
        }
    }

    Ok(Json(result))
}

pub async fn import_repos(
    State(state): State<AppState>,
    AppJson(req): AppJson<ImportGitHubReposRequest>,
) -> Result<Json<ImportGitHubReposResponse>, ApiError> {
    let result = state
        .run_core(move |core| core.import_github_repos(req))
        .await?;

    if !result.imported.is_empty() {
        let token_opt = state
            .run_core(|core| core.get_github_token_internal())
            .await
            .ok()
            .flatten();

        if let Some(token) = token_opt {
            let sem = Arc::new(Semaphore::new(4));
            let mut handles = Vec::new();
            for proj in result.imported.iter().take(8) {
                let Some(repo_slug) = proj.github_repo.clone() else {
                    continue;
                };
                let cli = state.github_client.clone();
                let st = state.clone();
                let tok = token.clone();
                let permit_sem = Arc::clone(&sem);
                handles.push(tokio::spawn(async move {
                    let Ok(_permit) = permit_sem.acquire().await else {
                        return;
                    };
                    if let Ok(snap) = cli.fetch_repo_snapshot(&tok, &repo_slug).await {
                        let _ = st
                            .run_core(move |core| core.save_github_repo_snapshot(&snap))
                            .await;
                    }
                }));
            }
            for h in handles {
                let _ = h.await;
            }
        }

        for proj in &result.imported {
            state.emit_event(HubEvent::ProjectUpdated {
                project_id: proj.id.clone(),
                slug: proj.slug.clone(),
                status: proj.status,
            });
        }
    }

    Ok(Json(result))
}

pub async fn sync_project_github(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProjectProgressDetailDto>, ApiError> {
    let project = state
        .run_core({
            let pid = id.clone();
            move |core| core.resolve_project(&pid)
        })
        .await?;

    let repo_slug = project
        .github_repo
        .clone()
        .ok_or_else(|| ApiError::validation("Project is not linked to a GitHub repository"))?;

    let token = state
        .run_core(|core| core.get_github_token_internal())
        .await?
        .ok_or_else(|| ApiError::validation("GitHub PAT is not configured in Settings"))?;

    let snap = state
        .github_client
        .fetch_repo_snapshot(&token, &repo_slug)
        .await?;
    state
        .run_core(move |core| core.save_github_repo_snapshot(&snap))
        .await?;

    state.emit_event(HubEvent::ProjectUpdated {
        project_id: project.id.clone(),
        slug: project.slug.clone(),
        status: project.status,
    });

    let detail = state
        .run_core(move |core| core.get_project_progress(&id, true))
        .await?;
    Ok(Json(detail))
}

pub async fn get_pr_detail(
    State(state): State<AppState>,
    Path((owner, repo, number)): Path<(String, String, u64)>,
) -> Result<Json<GitHubPrDetailDto>, ApiError> {
    let slug = validate_github_repo_slug(&format!("{owner}/{repo}"))?;
    let token = state
        .run_core(|core| core.get_github_token_internal())
        .await?
        .ok_or_else(|| ApiError::validation("GitHub PAT is not configured in Settings"))?;
    let detail = state
        .github_client
        .fetch_pr_detail(&token, &slug, number)
        .await?;
    Ok(Json(detail))
}

pub async fn create_runner_token(
    State(state): State<AppState>,
    Path((owner, repo)): Path<(String, String)>,
) -> Result<Json<GitHubRunnerTokenDto>, ApiError> {
    let slug = validate_github_repo_slug(&format!("{owner}/{repo}"))?;
    let token = state
        .run_core(|core| core.get_github_token_internal())
        .await?
        .ok_or_else(|| ApiError::validation("GitHub account is not connected in Settings"))?;
    let res = state
        .github_client
        .create_runner_registration_token(&token, &slug)
        .await?;
    Ok(Json(res))
}

pub async fn list_actions_runs(
    State(state): State<AppState>,
    Path((owner, repo)): Path<(String, String)>,
    AppQuery(q): AppQuery<ActionsRunsQuery>,
) -> Result<Json<Vec<GitHubActionsRunItemDto>>, ApiError> {
    let slug = validate_github_repo_slug(&format!("{owner}/{repo}"))?;
    let token = state
        .run_core(|core| core.get_github_token_internal())
        .await?
        .ok_or_else(|| ApiError::validation("GitHub account is not connected in Settings"))?;
    let runs = state
        .github_client
        .list_actions_runs(&token, &slug, q.branch.as_deref(), q.limit.unwrap_or(8))
        .await?;
    Ok(Json(runs))
}

pub async fn dispatch_actions_workflow(
    State(state): State<AppState>,
    Path((owner, repo)): Path<(String, String)>,
    AppJson(req): AppJson<DispatchWorkflowRequest>,
) -> Result<Json<GitHubWorkflowDispatchDto>, ApiError> {
    let slug = validate_github_repo_slug(&format!("{owner}/{repo}"))?;
    let token = state
        .run_core(|core| core.get_github_token_internal())
        .await?
        .ok_or_else(|| ApiError::validation("GitHub account is not connected in Settings"))?;
    let wf = req
        .workflow_file
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("release-build.yml");
    let git_ref = req
        .git_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("main");
    let inputs = if wf == "release-build.yml" {
        serde_json::json!({
            "try_xwin": req.try_xwin.unwrap_or(true),
            "build_relay": req.build_relay.unwrap_or(true),
        })
    } else {
        serde_json::json!({})
    };
    let out = state
        .github_client
        .dispatch_workflow(&token, &slug, wf, git_ref, inputs)
        .await?;
    Ok(Json(out))
}

pub fn github_snapshot_ttl_secs() -> u64 {
    std::env::var("WP_GITHUB_CACHE_TTL_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_GITHUB_SNAPSHOT_TTL_SECS)
}

fn github_manual_cooldown() -> Duration {
    let secs = std::env::var("WP_GITHUB_MANUAL_COOLDOWN_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_GITHUB_MANUAL_SYNC_COOLDOWN_SECS);
    Duration::from_secs(secs)
}

pub fn is_snapshot_stale(fetched_at: Option<&str>, ttl_secs: u64) -> bool {
    let Some(raw) = fetched_at.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let Ok(parsed) = DateTime::parse_from_rfc3339(raw) else {
        return true;
    };
    let age = Utc::now().signed_duration_since(parsed.with_timezone(&Utc));
    age >= chrono::Duration::seconds(ttl_secs as i64)
}

fn cooldown_active(slot: &std::sync::Mutex<Option<Instant>>, window: Duration) -> bool {
    if window.is_zero() {
        return false;
    }
    slot.lock()
        .ok()
        .and_then(|g| *g)
        .is_some_and(|t| t.elapsed() < window)
}

pub async fn sync_linked_github_snapshots(state: &AppState, force: bool) -> usize {
    let ttl_secs = github_snapshot_ttl_secs();
    if !force && ttl_secs == 0 {
        return 0;
    }
    if !force && cooldown_active(&state.github_last_auto_sync, GITHUB_AUTO_SYNC_COOLDOWN) {
        return 0;
    }
    if force && cooldown_active(&state.github_last_manual_sync, github_manual_cooldown()) {
        return 0;
    }

    let request_started_at = Utc::now();
    let _guard = if force {
        state.github_sync_lock.lock().await
    } else {
        let Ok(g) = state.github_sync_lock.try_lock() else {
            return 0;
        };
        g
    };

    if force && cooldown_active(&state.github_last_manual_sync, github_manual_cooldown()) {
        return 0;
    }

    let Ok(Some(token)) = state
        .run_core(|core| core.get_github_token_internal())
        .await
    else {
        return 0;
    };

    let Ok(targets) = state
        .run_core(|core| core.list_linked_github_project_sync_targets())
        .await
    else {
        return 0;
    };

    let max_repos = if force { 16 } else { 12 };
    let mut seen_repos = HashSet::new();
    let mut repos_to_sync = Vec::new();
    let mut projects_by_repo: HashMap<String, Vec<LinkedGitHubProjectSyncTarget>> = HashMap::new();

    for target in targets {
        let key = target.github_repo.to_ascii_lowercase();
        let should_sync = if force {
            let refreshed_while_waiting = target
                .cached_fetched_at
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s.trim()).ok())
                .is_some_and(|ts| ts.with_timezone(&Utc) >= request_started_at);
            !refreshed_while_waiting
        } else {
            is_snapshot_stale(target.cached_fetched_at.as_deref(), ttl_secs)
        };
        if !should_sync {
            continue;
        }
        projects_by_repo
            .entry(key.clone())
            .or_default()
            .push(target.clone());
        if seen_repos.insert(key) && repos_to_sync.len() < max_repos {
            repos_to_sync.push(target.github_repo);
        }
    }

    if repos_to_sync.is_empty() {
        return 0;
    }

    if force {
        if let Ok(mut slot) = state.github_last_manual_sync.lock() {
            *slot = Some(Instant::now());
        }
    } else if let Ok(mut slot) = state.github_last_auto_sync.lock() {
        *slot = Some(Instant::now());
    }

    let sem = Arc::new(Semaphore::new(4));
    let mut handles = Vec::with_capacity(repos_to_sync.len());
    for repo_slug in repos_to_sync {
        let cli = state.github_client.clone();
        let st = state.clone();
        let tok = token.clone();
        let permit_sem = Arc::clone(&sem);
        handles.push(tokio::spawn(async move {
            let Ok(_permit) = permit_sem.acquire().await else {
                return None;
            };
            match cli.fetch_repo_snapshot(&tok, &repo_slug).await {
                Ok(snap) => {
                    let key = repo_slug.to_ascii_lowercase();
                    if let Err(err) = st
                        .run_core(move |core| core.save_github_repo_snapshot(&snap))
                        .await
                    {
                        eprintln!(
                            "wp-hub warning: failed to save GitHub snapshot for {repo_slug}: {err}"
                        );
                        return None;
                    }
                    Some(key)
                }
                Err(err) => {
                    eprintln!(
                        "wp-hub warning: failed to fetch GitHub snapshot for {repo_slug}: {err}"
                    );
                    None
                }
            }
        }));
    }

    let mut refreshed_count = 0usize;
    for handle in handles {
        if let Ok(Some(repo_key)) = handle.await {
            refreshed_count += 1;
            if let Some(linked) = projects_by_repo.get(&repo_key) {
                for proj in linked {
                    state.emit_event(HubEvent::ProjectUpdated {
                        project_id: proj.project_id.clone(),
                        slug: proj.slug.clone(),
                        status: proj.status,
                    });
                }
            }
        }
    }

    refreshed_count
}

pub fn maybe_spawn_stale_github_snapshot_sync(state: AppState) {
    if github_snapshot_ttl_secs() == 0 {
        return;
    }
    if cooldown_active(&state.github_last_auto_sync, GITHUB_AUTO_SYNC_COOLDOWN) {
        return;
    }
    if state.github_sync_lock.try_lock().is_err() {
        return;
    }
    tokio::spawn(async move {
        let _ = tokio::time::timeout(
            Duration::from_secs(25),
            sync_linked_github_snapshots(&state, false),
        )
        .await;
    });
}

#[cfg(test)]
mod tests {
    use super::{extract_device_code, extract_verification_uri, mask_client_id, parse_gh_username};

    #[test]
    fn parse_gh_username_supports_modern_and_legacy_formats() {
        let modern = "github.com\n  ✓ Logged in to github.com account daodeqing (keyring)\n";
        assert_eq!(parse_gh_username(modern).as_deref(), Some("daodeqing"));

        let legacy = "  ✓ Logged in to github.com as octo-cat (/home/u/.config/gh/hosts.yml)\n";
        assert_eq!(parse_gh_username(legacy).as_deref(), Some("octo-cat"));

        assert_eq!(
            parse_gh_username("You are not logged into any GitHub hosts."),
            None
        );
    }

    #[test]
    fn extract_device_code_parses_gh_and_plain_lines() {
        assert_eq!(
            extract_device_code("! First copy your one-time code: AB12-CD34").as_deref(),
            Some("AB12-CD34")
        );
        assert_eq!(
            extract_device_code("Code is (9F8E-7D6C).").as_deref(),
            Some("9F8E-7D6C")
        );
        assert_eq!(extract_device_code("no code in this line 12345-6789"), None);
    }

    #[test]
    fn extract_verification_uri_finds_device_url() {
        assert_eq!(
            extract_verification_uri(
                "Press Enter to open https://github.com/login/device in your browser."
            )
            .as_deref(),
            Some("https://github.com/login/device")
        );
        assert_eq!(extract_verification_uri("no url here"), None);
    }

    #[test]
    fn mask_client_id_hides_middle_chars() {
        assert_eq!(mask_client_id("Ov23liABCDEF1234"), "Ov23••••1234");
        assert_eq!(mask_client_id("short"), "••••••••");
    }
}
