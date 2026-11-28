use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, Method, Request, StatusCode};
use axum::Json;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use native_tls::TlsConnector as NativeTlsConnector;
use serde::Deserialize;
use tokio::net::TcpStream;
use tokio_native_tls::TlsConnector;
use wp_core::dto::usage::UsageSummaryDto;

use crate::error::{ApiError, AppQuery};
use crate::state::AppState;

const PROBE_TIMEOUT: Duration = Duration::from_millis(650);
const MAX_PROBE_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Default, Deserialize)]
pub struct UsageSummaryQuery {
    pub days: Option<String>,
}

pub async fn get_usage_summary(
    State(state): State<AppState>,
    AppQuery(query): AppQuery<UsageSummaryQuery>,
) -> Result<Json<UsageSummaryDto>, ApiError> {
    let window_days = parse_window_days(query.days.as_deref())?;

    let (mut summary, (probe_url, mgmt_key)) = state
        .run_core(move |core| {
            let static_summary = core.get_usage_summary_static(window_days)?;
            let target = core.resolve_cpa_probe_target()?;
            Ok((static_summary, target))
        })
        .await?;

    if let Some(base_url) = probe_url {
        if let Some(live) = probe_cpa_live_with_timeout(&base_url, mgmt_key.as_deref()).await {
            summary.sources.easy_cli_proxy.live_8317_online = true;
            summary.sources.easy_cli_proxy.live_queue_len = Some(live.queue_len);
            summary.sources.easy_cli_proxy.live_auth_count = Some(live.auth_count);
            summary.sources.easy_cli_proxy.available = true;
        }
    }

    Ok(Json(summary))
}

fn parse_window_days(raw: Option<&str>) -> Result<Option<u32>, ApiError> {
    let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(Some(30));
    };
    if val.eq_ignore_ascii_case("all") {
        return Ok(None);
    }
    let parsed: i64 = val
        .parse()
        .map_err(|_| ApiError::validation("days must be a positive integer or 'all'"))?;
    if parsed < 1 {
        return Err(ApiError::validation("days must be >= 1"));
    }
    let clamped = (parsed as u64).min(3650) as u32;
    Ok(Some(clamped))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LiveProbeStats {
    queue_len: u64,
    auth_count: u64,
}

#[derive(Debug, Clone)]
struct ParsedBaseUrl {
    use_tls: bool,
    host: String,
    port: u16,
    host_header: String,
    base_path: String,
}

async fn probe_cpa_live_with_timeout(
    base_url: &str,
    mgmt_key: Option<&str>,
) -> Option<LiveProbeStats> {
    tokio::time::timeout(PROBE_TIMEOUT, probe_cpa_live(base_url, mgmt_key))
        .await
        .ok()
        .flatten()
}

async fn probe_cpa_live(base_url: &str, mgmt_key: Option<&str>) -> Option<LiveProbeStats> {
    let parsed = parse_base_url(base_url)?;

    let (health_status, health_body) = fetch_get_bytes(&parsed, "/healthz", None).await?;
    if health_status != StatusCode::OK {
        return None;
    }
    let health_json: serde_json::Value = serde_json::from_slice(&health_body).ok()?;
    if !health_json.is_object() {
        return None;
    }

    let (queue_status, queue_body) =
        fetch_get_bytes(&parsed, "/v0/management/usage-queue", mgmt_key).await?;
    if queue_status != StatusCode::OK {
        return None;
    }
    let queue_json: serde_json::Value = serde_json::from_slice(&queue_body).ok()?;
    let queue_len = queue_json.as_array()?.len() as u64;

    let (auth_status, auth_body) =
        fetch_get_bytes(&parsed, "/v0/management/auth-files", mgmt_key).await?;
    if auth_status != StatusCode::OK {
        return None;
    }
    let auth_json: serde_json::Value = serde_json::from_slice(&auth_body).ok()?;
    // Only extract the count of files; never retain or log filenames, emails, or credentials.
    let auth_count = auth_json.get("files")?.as_array()?.len() as u64;

    Some(LiveProbeStats {
        queue_len,
        auth_count,
    })
}

async fn fetch_get_bytes(
    base: &ParsedBaseUrl,
    suffix: &str,
    mgmt_key: Option<&str>,
) -> Option<(StatusCode, Bytes)> {
    let tcp = TcpStream::connect((base.host.as_str(), base.port))
        .await
        .ok()?;
    let req_path = if base.base_path.is_empty() {
        suffix.to_string()
    } else {
        format!("{}{suffix}", base.base_path)
    };

    let mut builder = Request::builder()
        .method(Method::GET)
        .uri(&req_path)
        .header(header::HOST, &base.host_header)
        .header(header::ACCEPT, "application/json")
        .header(header::CONNECTION, "close");

    if let Some(key) = mgmt_key.map(str::trim).filter(|s| !s.is_empty()) {
        builder = builder.header("X-Management-Key", key);
    }

    let req = builder.body(Empty::<Bytes>::new()).ok()?;

    if base.use_tls {
        let native = NativeTlsConnector::new().ok()?;
        let connector = TlsConnector::from(native);
        let tls_stream = connector.connect(&base.host, tcp).await.ok()?;
        execute_get_http1(tls_stream, req).await
    } else {
        execute_get_http1(tcp, req).await
    }
}

async fn execute_get_http1<S>(stream: S, req: Request<Empty<Bytes>>) -> Option<(StatusCode, Bytes)>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let io = TokioIo::new(stream);
    let (mut sender, conn) = http1::handshake(io).await.ok()?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let resp = sender.send_request(req).await.ok()?;
    let status = resp.status();
    let collected = Limited::new(resp.into_body(), MAX_PROBE_RESPONSE_BYTES)
        .collect()
        .await
        .ok()?;
    Some((status, collected.to_bytes()))
}

fn parse_base_url(raw: &str) -> Option<ParsedBaseUrl> {
    let trimmed = raw.trim().trim_end_matches('/');
    let lower = trimmed.to_ascii_lowercase();
    let (use_tls, rest) = if lower.starts_with("https://") {
        (true, &trimmed["https://".len()..])
    } else if lower.starts_with("http://") {
        (false, &trimmed["http://".len()..])
    } else {
        return None;
    };

    let default_port = if use_tls { 443 } else { 80 };
    let (authority, base_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].trim_end_matches('/').to_string()),
        None => (rest, String::new()),
    };
    if authority.is_empty() || authority.contains('@') {
        return None;
    }

    let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
        let (ipv6, port_part) = after_bracket.split_once(']')?;
        let port = if let Some(p) = port_part.strip_prefix(':') {
            p.parse::<u16>().ok()?
        } else {
            default_port
        };
        (ipv6.to_string(), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        (h.to_string(), p.parse::<u16>().ok()?)
    } else {
        (authority.to_string(), default_port)
    };

    if host.is_empty() || port == 0 {
        return None;
    }

    Some(ParsedBaseUrl {
        use_tls,
        host,
        port,
        host_header: authority.to_string(),
        base_path,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, OnceLock};

    use axum::body::Body;
    use axum::extract::State as AxumState;
    use axum::http::{HeaderMap, Request as AxumRequest, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::get;
    use axum::Router;
    use http_body_util::BodyExt;
    use rusqlite::Connection;
    use tempfile::TempDir;
    use tokio::net::TcpListener;
    use tower::ServiceExt;
    use wp_core::config::ClientRootsConfig;
    use wp_core::dto::usage::UsageSummaryDto;
    use wp_core::WpCore;

    use crate::build_router;
    use crate::state::AppState;

    fn env_lock() -> &'static tokio::sync::Mutex<()> {
        static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum MockMode {
        Online,
        Unauthorized,
        NotFound,
        Error500,
        Malformed,
        Slow,
    }

    struct MockState {
        mode: Mutex<MockMode>,
        expected_key: String,
    }

    async fn start_mock_cpa(
        initial_mode: MockMode,
        expected_key: &str,
    ) -> (String, Arc<MockState>, tokio::task::JoinHandle<()>) {
        let state = Arc::new(MockState {
            mode: Mutex::new(initial_mode),
            expected_key: expected_key.to_string(),
        });

        let app = Router::new()
            .route(
                "/healthz",
                get(|AxumState(st): AxumState<Arc<MockState>>| async move {
                    let mode = *st.mode.lock().unwrap();
                    match mode {
                        MockMode::Slow => {
                            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                            (StatusCode::OK, r#"{"status":"ok"}"#).into_response()
                        }
                        MockMode::NotFound => StatusCode::NOT_FOUND.into_response(),
                        MockMode::Error500 => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
                        MockMode::Malformed => (StatusCode::OK, "{bad-json").into_response(),
                        MockMode::Online | MockMode::Unauthorized => {
                            (StatusCode::OK, r#"{"status":"ok"}"#).into_response()
                        }
                    }
                }),
            )
            .route(
                "/v0/management/usage-queue",
                get(
                    |AxumState(st): AxumState<Arc<MockState>>, headers: HeaderMap| async move {
                        let mode = *st.mode.lock().unwrap();
                        if mode == MockMode::Unauthorized {
                            return StatusCode::UNAUTHORIZED.into_response();
                        }
                        let got = headers
                            .get("x-management-key")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("");
                        if !st.expected_key.is_empty() && got != st.expected_key {
                            return StatusCode::UNAUTHORIZED.into_response();
                        }
                        (
                            StatusCode::OK,
                            r#"[{"id":"q1","model":"gpt-5.4"},{"id":"q2","model":"claude-sonnet-4-6"}]"#,
                        )
                            .into_response()
                    },
                ),
            )
            .route(
                "/v0/management/auth-files",
                get(|AxumState(st): AxumState<Arc<MockState>>| async move {
                    let mode = *st.mode.lock().unwrap();
                    if mode == MockMode::Unauthorized {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    (
                        StatusCode::OK,
                        r#"{"files":[{"name":"synthetic-bait-acct@example.invalid.json","provider":"codex"},{"name":"synthetic-claude@example.invalid.json","provider":"claude"}]}"#,
                    )
                        .into_response()
                }),
            )
            .with_state(Arc::clone(&state));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://127.0.0.1:{}", addr.port()), state, handle)
    }

    fn seed_test_usage_store(cpa_dir: &std::path::Path) {
        let db_path = cpa_dir.join("usage-records").join("usage.db");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let conn = Connection::open(&db_path).unwrap();
        let now_ms = chrono::Utc::now().timestamp_millis() - 3_600_000;
        conn.execute_batch(
            "CREATE TABLE usage_events (
                id INTEGER PRIMARY KEY,
                timestamp_ms INTEGER,
                local_hour TEXT,
                failed INTEGER,
                canceled INTEGER,
                source TEXT,
                api_key_display TEXT,
                client_ip TEXT,
                provider TEXT,
                model TEXT,
                input_tokens INTEGER,
                output_tokens INTEGER,
                reasoning_tokens INTEGER,
                cached_tokens INTEGER,
                cache_read_tokens INTEGER,
                cache_creation_tokens INTEGER,
                total_tokens INTEGER
            );
            CREATE TABLE model_prices (
                model TEXT PRIMARY KEY,
                prompt_per_1m REAL,
                completion_per_1m REAL,
                cache_per_1m REAL,
                cache_read_per_1m REAL,
                cache_creation_per_1m REAL,
                cache_read_configured INTEGER
            );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO model_prices VALUES ('gpt-5.4', 2.5, 10.0, 0.25, 0.25, 0.5, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO usage_events VALUES (1, ?1, '2026-11-26 10', 0, 0, 'synthetic-alice@example.invalid', 'wp-e2e-synthetic-display', '203.0.113.10', 'openai', 'gpt-5.4', 2000, 500, 0, 0, 0, 0, 2500)",
            [now_ms],
        )
        .unwrap();
        std::fs::write(
            cpa_dir.join("config.toml"),
            "management-secret-key = \"wp-e2e-synthetic-mgmt\"\n",
        )
        .unwrap();
    }

    struct EnvRestore(Vec<(&'static str, Option<std::ffi::OsString>)>);
    impl Drop for EnvRestore {
        fn drop(&mut self) {
            for (k, v) in self.0.drain(..) {
                match v {
                    Some(val) => std::env::set_var(k, val),
                    None => std::env::remove_var(k),
                }
            }
        }
    }

    #[tokio::test]
    async fn usage_summary_route_handles_live_probe_modes_and_validation() {
        let _guard = env_lock().lock().await;
        let _restore = EnvRestore(vec![
            (
                "WP_ISOLATED_CLIENTS",
                std::env::var_os("WP_ISOLATED_CLIENTS"),
            ),
            ("WP_CPA_DATA_DIR", std::env::var_os("WP_CPA_DATA_DIR")),
            (
                "WP_COCKPIT_TOOLS_DIR",
                std::env::var_os("WP_COCKPIT_TOOLS_DIR"),
            ),
            ("WP_CPA_USAGE_URL", std::env::var_os("WP_CPA_USAGE_URL")),
        ]);

        let tmp = TempDir::new().unwrap();
        let data_dir = tmp.path().join("data");
        let cpa_dir = tmp.path().join("cpa");
        let ct_dir = tmp.path().join("ct");
        std::fs::create_dir_all(&ct_dir).unwrap();
        seed_test_usage_store(&cpa_dir);

        let (mock_url, mock_state, mock_handle) =
            start_mock_cpa(MockMode::Online, "wp-e2e-synthetic-mgmt").await;

        std::env::set_var("WP_ISOLATED_CLIENTS", "1");
        std::env::set_var("WP_CPA_DATA_DIR", &cpa_dir);
        std::env::set_var("WP_COCKPIT_TOOLS_DIR", &ct_dir);
        std::env::set_var("WP_CPA_USAGE_URL", &mock_url);

        let core = WpCore::open_with_roots(&data_dir, ClientRootsConfig::isolated_empty()).unwrap();
        let router = build_router(AppState::new(core, None, true));

        // 1) Online mode populates queue & auth counts and strips PII/secrets
        let resp = router
            .clone()
            .oneshot(
                AxumRequest::builder()
                    .uri("/api/v1/usage/summary?days=30")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = resp.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8(body.to_vec()).unwrap();
        for forbidden in [
            "example.invalid",
            "wp-e2e-synthetic",
            "203.0.113.",
            "management-secret-key",
        ] {
            assert!(!text.contains(forbidden), "leaked {forbidden}");
        }
        let dto: UsageSummaryDto = serde_json::from_slice(&body).unwrap();
        assert!(dto.sources.easy_cli_proxy.available);
        assert!(dto.sources.easy_cli_proxy.live_8317_online);
        assert_eq!(dto.sources.easy_cli_proxy.live_queue_len, Some(2));
        assert_eq!(dto.sources.easy_cli_proxy.live_auth_count, Some(2));
        assert_eq!(dto.totals.total_tokens, 2500);

        // 2) Unauthorized, NotFound, Error500, Malformed, Slow -> 200 OK with live_8317_online=false
        for mode in [
            MockMode::Unauthorized,
            MockMode::NotFound,
            MockMode::Error500,
            MockMode::Malformed,
            MockMode::Slow,
        ] {
            *mock_state.mode.lock().unwrap() = mode;
            let t0 = std::time::Instant::now();
            let resp = router
                .clone()
                .oneshot(
                    AxumRequest::builder()
                        .uri("/api/v1/usage/summary?days=7")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            assert!(t0.elapsed() < std::time::Duration::from_millis(1500));
            let body = resp.into_body().collect().await.unwrap().to_bytes();
            let dto: UsageSummaryDto = serde_json::from_slice(&body).unwrap();
            assert!(!dto.sources.easy_cli_proxy.live_8317_online);
            assert_eq!(dto.sources.easy_cli_proxy.live_queue_len, None);
            assert_eq!(dto.sources.easy_cli_proxy.live_auth_count, None);
            assert_eq!(dto.totals.total_tokens, 2500);
        }

        // 3) Closed port -> 200 OK with live_8317_online=false
        mock_handle.abort();
        let resp_closed = router
            .clone()
            .oneshot(
                AxumRequest::builder()
                    .uri("/api/v1/usage/summary?days=all")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_closed.status(), StatusCode::OK);

        // 4) Validation errors on days=0 and days=abc
        for bad_days in ["0", "abc", "-5"] {
            let bad_resp = router
                .clone()
                .oneshot(
                    AxumRequest::builder()
                        .uri(format!("/api/v1/usage/summary?days={bad_days}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(bad_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
        }
    }
}
