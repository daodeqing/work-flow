use std::time::Duration;

use axum::body::Bytes;
use axum::http::{header, Method, Request, StatusCode};
use chrono::Utc;
use http_body_util::{BodyExt, Empty, Full, Limited};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use native_tls::TlsConnector as NativeTlsConnector;
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_native_tls::TlsConnector;
use wp_core::dto::github::{
    GitHubActionsRunItemDto, GitHubArtifactItemDto, GitHubCiRunDto, GitHubIssueSummaryDto,
    GitHubLabelDto, GitHubMilestoneDto, GitHubPrDetailDto, GitHubPrFileDto, GitHubPrSummaryDto,
    GitHubReleaseDto, GitHubRepoItemDto, GitHubRepoSnapshotDto, GitHubRunnerTokenDto,
    GitHubWorkflowDispatchDto,
};
use wp_core::dto::intelligence::{
    CommunityIssueDigestDto, SimilarSkillRepoDto, SkillReputationDto,
};

use crate::error::ApiError;
use crate::sys;

const DEFAULT_GITHUB_API_BASE: &str = "https://api.github.com";
const DEFAULT_GITHUB_OAUTH_BASE: &str = "https://github.com";
const USER_AGENT_VALUE: &str = "Work-Flow/0.1";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(25);
const MAX_RESPONSE_BYTES: usize = 6 * 1024 * 1024;
const TRANSPORT_RETRY_ATTEMPTS: usize = 2;

#[derive(Debug, Clone)]
pub struct GitHubDeviceCodeResponse {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Debug, Clone)]
pub enum DeviceTokenPollOutcome {
    Authorized(String),
    Pending,
    SlowDown(Option<u64>),
    Expired,
    Denied,
    Error(String),
}

#[derive(Debug, Clone, Default)]
pub struct GitHubHttpClient;

#[derive(Debug, Clone)]
struct ParsedApiEndpoint {
    use_tls: bool,
    host: String,
    port: u16,
    host_header: String,
    base_path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProxyScheme {
    Http,
    Socks5,
}

#[derive(Debug, Clone)]
struct ParsedProxy {
    scheme: ProxyScheme,
    host: String,
    port: u16,
    auth: Option<(String, String)>,
}

fn env_truthy(name: &str) -> bool {
    std::env::var(name)
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
}

fn resolve_api_base() -> Result<String, ApiError> {
    if let Ok(raw) = std::env::var("WP_GITHUB_API_BASE") {
        let trimmed = raw.trim().trim_end_matches('/').to_string();
        if !trimmed.is_empty() {
            return Ok(trimmed);
        }
    }
    if env_truthy("WP_ISOLATED_CLIENTS") || env_truthy("WP_TEST_ISOLATE_ENV") {
        return Err(ApiError::validation(
            "GitHub outbound API disabled in isolated environment",
        ));
    }
    Ok(DEFAULT_GITHUB_API_BASE.to_string())
}

fn resolve_oauth_base() -> Result<String, ApiError> {
    if let Ok(raw) = std::env::var("WP_GITHUB_OAUTH_BASE") {
        let trimmed = raw.trim().trim_end_matches('/').to_string();
        if !trimmed.is_empty() {
            return Ok(trimmed);
        }
    }
    if env_truthy("WP_ISOLATED_CLIENTS") || env_truthy("WP_TEST_ISOLATE_ENV") {
        return Err(ApiError::validation(
            "GitHub outbound OAuth disabled in isolated environment",
        ));
    }
    Ok(DEFAULT_GITHUB_OAUTH_BASE.to_string())
}

fn parse_api_endpoint(base_url: &str) -> Result<ParsedApiEndpoint, ApiError> {
    let trimmed = base_url.trim().trim_end_matches('/');
    let (use_tls, rest, default_port) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r, 443u16)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r, 80u16)
    } else {
        return Err(ApiError::internal(format!(
            "Unsupported GitHub API base URL: {trimmed}"
        )));
    };

    let (authority, base_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
        None => (rest, String::new()),
    };

    let (host, port) = if let Some(colon) = authority.rfind(':') {
        let h = &authority[..colon];
        let p_str = &authority[colon + 1..];
        let p = p_str
            .parse::<u16>()
            .map_err(|_| ApiError::internal("Invalid GitHub API port"))?;
        (h.to_string(), p)
    } else {
        (authority.to_string(), default_port)
    };

    if host.is_empty() {
        return Err(ApiError::internal("GitHub API host cannot be empty"));
    }

    Ok(ParsedApiEndpoint {
        use_tls,
        host,
        port,
        host_header: authority.to_string(),
        base_path,
    })
}

fn parse_proxy_url(raw: &str) -> Option<ParsedProxy> {
    let trimmed = raw.trim().trim_end_matches('/');
    let (scheme, rest, default_port) = if let Some(r) = trimmed.strip_prefix("http://") {
        (ProxyScheme::Http, r, 80u16)
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        (ProxyScheme::Http, r, 443u16)
    } else {
        let r = trimmed
            .strip_prefix("socks5h://")
            .or_else(|| trimmed.strip_prefix("socks5://"))
            .or_else(|| trimmed.strip_prefix("socks://"))?;
        (ProxyScheme::Socks5, r, 1080u16)
    };

    let authority = rest.split('/').next().unwrap_or("");
    let (auth, host_port) = match authority.rsplit_once('@') {
        Some((creds, hp)) => {
            let pair = match creds.split_once(':') {
                Some((u, p)) => (u.to_string(), p.to_string()),
                None => (creds.to_string(), String::new()),
            };
            (Some(pair), hp)
        }
        None => (None, authority),
    };

    let (host, port) = if let Some(bracket_rest) = host_port.strip_prefix('[') {
        let (h, tail) = bracket_rest.split_once(']')?;
        let p = match tail.strip_prefix(':') {
            Some(ps) => ps.parse::<u16>().ok()?,
            None => default_port,
        };
        (h.to_string(), p)
    } else if let Some((h, ps)) = host_port.rsplit_once(':') {
        let p = ps.parse::<u16>().ok()?;
        (h.to_string(), p)
    } else {
        (host_port.to_string(), default_port)
    };

    if host.is_empty() {
        return None;
    }

    Some(ParsedProxy {
        scheme,
        host,
        port,
        auth,
    })
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

async fn establish_http_connect_tunnel(
    mut stream: TcpStream,
    target_host: &str,
    target_port: u16,
    auth: Option<&(String, String)>,
) -> Result<TcpStream, ApiError> {
    let authority = if target_host.contains(':') && !target_host.starts_with('[') {
        format!("[{target_host}]:{target_port}")
    } else {
        format!("{target_host}:{target_port}")
    };
    let mut req = format!(
        "CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\nProxy-Connection: Keep-Alive\r\n"
    );
    if let Some((user, pass)) = auth {
        let encoded = encode_base64(format!("{user}:{pass}").as_bytes());
        req.push_str(&format!("Proxy-Authorization: Basic {encoded}\r\n"));
    }
    req.push_str("\r\n");

    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|err| ApiError::internal(format!("GitHub proxy CONNECT write failed: {err}")))?;
    stream
        .flush()
        .await
        .map_err(|err| ApiError::internal(format!("GitHub proxy CONNECT flush failed: {err}")))?;

    let mut header_buf = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    while header_buf.len() < 8192 {
        let n = stream.read(&mut byte).await.map_err(|err| {
            ApiError::internal(format!("GitHub proxy CONNECT read failed: {err}"))
        })?;
        if n == 0 {
            return Err(ApiError::internal("GitHub proxy closed during CONNECT"));
        }
        header_buf.push(byte[0]);
        if header_buf.ends_with(b"\r\n\r\n") {
            break;
        }
    }

    let head = String::from_utf8_lossy(&header_buf);
    let status_line = head.lines().next().unwrap_or("");
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    if !(200..300).contains(&status_code) {
        return Err(ApiError::internal(format!(
            "GitHub proxy CONNECT rejected target ({status_line})"
        )));
    }

    Ok(stream)
}

async fn establish_socks5_tunnel(
    mut stream: TcpStream,
    target_host: &str,
    target_port: u16,
    auth: Option<&(String, String)>,
) -> Result<TcpStream, ApiError> {
    let methods: &[u8] = if auth.is_some() {
        &[0x05, 0x02, 0x00, 0x02]
    } else {
        &[0x05, 0x01, 0x00]
    };
    stream
        .write_all(methods)
        .await
        .map_err(|err| ApiError::internal(format!("SOCKS5 greeting write failed: {err}")))?;

    let mut choice = [0u8; 2];
    stream
        .read_exact(&mut choice)
        .await
        .map_err(|err| ApiError::internal(format!("SOCKS5 greeting read failed: {err}")))?;
    if choice[0] != 0x05 {
        return Err(ApiError::internal("Invalid SOCKS5 proxy greeting version"));
    }
    match choice[1] {
        0x00 => {}
        0x02 => {
            let (user, pass) =
                auth.ok_or_else(|| ApiError::internal("SOCKS5 proxy requested authentication"))?;
            let ub = user.as_bytes();
            let pb = pass.as_bytes();
            if ub.len() > 255 || pb.len() > 255 {
                return Err(ApiError::internal("SOCKS5 credentials exceed 255 bytes"));
            }
            let mut auth_req = Vec::with_capacity(3 + ub.len() + pb.len());
            auth_req.push(0x01);
            auth_req.push(ub.len() as u8);
            auth_req.extend_from_slice(ub);
            auth_req.push(pb.len() as u8);
            auth_req.extend_from_slice(pb);
            stream
                .write_all(&auth_req)
                .await
                .map_err(|err| ApiError::internal(format!("SOCKS5 auth write failed: {err}")))?;
            let mut auth_resp = [0u8; 2];
            stream
                .read_exact(&mut auth_resp)
                .await
                .map_err(|err| ApiError::internal(format!("SOCKS5 auth read failed: {err}")))?;
            if auth_resp[1] != 0x00 {
                return Err(ApiError::internal("SOCKS5 proxy authentication rejected"));
            }
        }
        other => {
            return Err(ApiError::internal(format!(
                "SOCKS5 proxy rejected auth method (0x{other:02X})"
            )));
        }
    }

    let host_bytes = target_host.as_bytes();
    if host_bytes.len() > 255 {
        return Err(ApiError::internal("Target hostname exceeds 255 bytes"));
    }
    let mut req = Vec::with_capacity(7 + host_bytes.len());
    req.extend_from_slice(&[0x05, 0x01, 0x00, 0x03, host_bytes.len() as u8]);
    req.extend_from_slice(host_bytes);
    req.extend_from_slice(&target_port.to_be_bytes());
    stream
        .write_all(&req)
        .await
        .map_err(|err| ApiError::internal(format!("SOCKS5 CONNECT write failed: {err}")))?;

    let mut hdr = [0u8; 4];
    stream
        .read_exact(&mut hdr)
        .await
        .map_err(|err| ApiError::internal(format!("SOCKS5 CONNECT read failed: {err}")))?;
    if hdr[0] != 0x05 || hdr[1] != 0x00 {
        return Err(ApiError::internal(format!(
            "SOCKS5 CONNECT failed with code 0x{:02X}",
            hdr[1]
        )));
    }
    let addr_len = match hdr[3] {
        0x01 => 4usize,
        0x04 => 16usize,
        0x03 => {
            let mut lb = [0u8; 1];
            stream
                .read_exact(&mut lb)
                .await
                .map_err(|err| ApiError::internal(format!("SOCKS5 atyp len read failed: {err}")))?;
            lb[0] as usize
        }
        _ => return Err(ApiError::internal("Invalid SOCKS5 reply address type")),
    };
    let mut discard = vec![0u8; addr_len + 2];
    stream
        .read_exact(&mut discard)
        .await
        .map_err(|err| ApiError::internal(format!("SOCKS5 reply drain failed: {err}")))?;

    Ok(stream)
}

async fn connect_tcp_for_endpoint(endpoint: &ParsedApiEndpoint) -> Result<TcpStream, ApiError> {
    if let Some(proxy_raw) = sys::detect_outbound_proxy(&endpoint.host) {
        if let Some(proxy) = parse_proxy_url(&proxy_raw) {
            let stream = tokio::time::timeout(
                CONNECT_TIMEOUT,
                TcpStream::connect((proxy.host.as_str(), proxy.port)),
            )
            .await
            .map_err(|_| ApiError::internal("GitHub proxy TCP connect timed out"))?
            .map_err(|err| ApiError::internal(format!("GitHub proxy connection failed: {err}")))?;

            let tunnel = match proxy.scheme {
                ProxyScheme::Http => tokio::time::timeout(
                    CONNECT_TIMEOUT,
                    establish_http_connect_tunnel(
                        stream,
                        &endpoint.host,
                        endpoint.port,
                        proxy.auth.as_ref(),
                    ),
                )
                .await
                .map_err(|_| ApiError::internal("GitHub proxy CONNECT timed out"))??,
                ProxyScheme::Socks5 => tokio::time::timeout(
                    CONNECT_TIMEOUT,
                    establish_socks5_tunnel(
                        stream,
                        &endpoint.host,
                        endpoint.port,
                        proxy.auth.as_ref(),
                    ),
                )
                .await
                .map_err(|_| ApiError::internal("GitHub SOCKS5 tunnel timed out"))??,
            };
            return Ok(tunnel);
        }
    }

    tokio::time::timeout(
        CONNECT_TIMEOUT,
        TcpStream::connect((endpoint.host.as_str(), endpoint.port)),
    )
    .await
    .map_err(|_| ApiError::internal("GitHub TCP connect timed out"))?
    .map_err(|err| ApiError::internal(format!("GitHub connection failed: {err}")))
}

async fn execute_http1_bounded<S, B>(
    stream: S,
    req: Request<B>,
    max_bytes: usize,
) -> Result<(StatusCode, Option<String>, Bytes), ApiError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    B: hyper::body::Body<Data = Bytes> + Send + 'static,
    B::Error: std::error::Error + Send + Sync + 'static,
{
    let io = TokioIo::new(stream);
    let (mut sender, conn) = http1::handshake(io)
        .await
        .map_err(|err| ApiError::internal(format!("GitHub HTTP handshake failed: {err}")))?;

    tokio::spawn(async move {
        let _ = conn.await;
    });

    let resp = sender
        .send_request(req)
        .await
        .map_err(|err| ApiError::internal(format!("GitHub HTTP request failed: {err}")))?;

    let status = resp.status();
    let location = resp
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let collected = Limited::new(resp.into_body(), max_bytes)
        .collect()
        .await
        .map_err(|err| ApiError::internal(format!("Failed reading HTTP response: {err}")))?;

    Ok((status, location, collected.to_bytes()))
}

async fn execute_http1<S, B>(stream: S, req: Request<B>) -> Result<(StatusCode, Bytes), ApiError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    B: hyper::body::Body<Data = Bytes> + Send + 'static,
    B::Error: std::error::Error + Send + Sync + 'static,
{
    let (status, _, body) = execute_http1_bounded(stream, req, MAX_RESPONSE_BYTES).await?;
    Ok((status, body))
}

fn form_encode_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

impl GitHubHttpClient {
    pub fn new() -> Self {
        Self
    }

    async fn send_request<B>(
        &self,
        endpoint: &ParsedApiEndpoint,
        req: Request<B>,
    ) -> Result<(StatusCode, Bytes), ApiError>
    where
        B: hyper::body::Body<Data = Bytes> + Send + 'static,
        B::Error: std::error::Error + Send + Sync + 'static,
    {
        let tcp = connect_tcp_for_endpoint(endpoint).await?;

        let fut = async {
            if endpoint.use_tls {
                let native = NativeTlsConnector::new()
                    .map_err(|err| ApiError::internal(format!("GitHub TLS init failed: {err}")))?;
                let connector = TlsConnector::from(native);
                let tls_stream = connector
                    .connect(&endpoint.host, tcp)
                    .await
                    .map_err(|err| ApiError::internal(format!("GitHub TLS failed: {err}")))?;
                execute_http1(tls_stream, req).await
            } else {
                execute_http1(tcp, req).await
            }
        };

        tokio::time::timeout(REQUEST_TIMEOUT, fut)
            .await
            .map_err(|_| ApiError::internal("GitHub API request timed out"))?
    }

    async fn send_with_retry<B, F>(
        &self,
        endpoint: &ParsedApiEndpoint,
        build_req: F,
    ) -> Result<(StatusCode, Bytes), ApiError>
    where
        B: hyper::body::Body<Data = Bytes> + Send + 'static,
        B::Error: std::error::Error + Send + Sync + 'static,
        F: Fn() -> Result<Request<B>, ApiError>,
    {
        let mut last_err: Option<ApiError> = None;
        for attempt in 0..TRANSPORT_RETRY_ATTEMPTS {
            let req = build_req()?;
            match self.send_request(endpoint, req).await {
                Ok(resp) => return Ok(resp),
                Err(err) => {
                    last_err = Some(err);
                    if attempt + 1 < TRANSPORT_RETRY_ATTEMPTS {
                        tokio::time::sleep(Duration::from_millis(350)).await;
                    }
                }
            }
        }
        Err(last_err.unwrap_or_else(|| ApiError::internal("GitHub request failed")))
    }

    async fn get_bytes(
        &self,
        token: &str,
        path_and_query: &str,
    ) -> Result<(StatusCode, Bytes), ApiError> {
        let clean_token = token.trim();
        if clean_token.is_empty() {
            return Err(ApiError::validation("GitHub token is not configured"));
        }
        self.get_bytes_with_optional_token(Some(clean_token), path_and_query)
            .await
    }

    async fn get_bytes_with_optional_token(
        &self,
        token: Option<&str>,
        path_and_query: &str,
    ) -> Result<(StatusCode, Bytes), ApiError> {
        let base = resolve_api_base()?;
        let endpoint = parse_api_endpoint(&base)?;
        let uri = format!("{}{}", endpoint.base_path, path_and_query);
        let auth_header = token
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|t| format!("Bearer {t}"));

        self.send_with_retry(&endpoint, || {
            let mut builder = Request::builder()
                .method(Method::GET)
                .uri(&uri)
                .header(header::HOST, &endpoint.host_header)
                .header(header::ACCEPT, "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .header(header::USER_AGENT, USER_AGENT_VALUE)
                .header(header::CONNECTION, "close");
            if let Some(ref auth) = auth_header {
                builder = builder.header(header::AUTHORIZATION, auth);
            }
            builder
                .body(Empty::new())
                .map_err(|err| ApiError::internal(format!("Failed to build GitHub request: {err}")))
        })
        .await
    }

    async fn post_api_json_bytes(
        &self,
        token: &str,
        path_and_query: &str,
        payload_json: Option<&serde_json::Value>,
    ) -> Result<(StatusCode, Bytes), ApiError> {
        let clean_token = token.trim();
        if clean_token.is_empty() {
            return Err(ApiError::validation("GitHub token is not configured"));
        }
        let base = resolve_api_base()?;
        let endpoint = parse_api_endpoint(&base)?;
        let uri = format!("{}{}", endpoint.base_path, path_and_query);
        let auth_header = format!("Bearer {clean_token}");
        let body_bytes = match payload_json {
            Some(v) => Bytes::from(serde_json::to_vec(v).map_err(|err| {
                ApiError::internal(format!("Failed to serialize GitHub JSON: {err}"))
            })?),
            None => Bytes::new(),
        };

        self.send_with_retry(&endpoint, || {
            Request::builder()
                .method(Method::POST)
                .uri(&uri)
                .header(header::HOST, &endpoint.host_header)
                .header(header::ACCEPT, "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .header(header::AUTHORIZATION, &auth_header)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::CONTENT_LENGTH, body_bytes.len())
                .header(header::USER_AGENT, USER_AGENT_VALUE)
                .header(header::CONNECTION, "close")
                .body(Full::new(body_bytes.clone()))
                .map_err(|err| {
                    ApiError::internal(format!("Failed to build GitHub POST request: {err}"))
                })
        })
        .await
    }

    async fn post_oauth_form(
        &self,
        path: &str,
        pairs: &[(&str, &str)],
    ) -> Result<(StatusCode, Bytes), ApiError> {
        let base = resolve_oauth_base()?;
        let endpoint = parse_api_endpoint(&base)?;
        let uri = format!("{}{}", endpoint.base_path, path);

        let form_body = pairs
            .iter()
            .map(|(k, v)| format!("{}={}", form_encode_component(k), form_encode_component(v)))
            .collect::<Vec<_>>()
            .join("&");
        let body_bytes = Bytes::from(form_body);

        self.send_with_retry(&endpoint, || {
            Request::builder()
                .method(Method::POST)
                .uri(&uri)
                .header(header::HOST, &endpoint.host_header)
                .header(header::ACCEPT, "application/json")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(header::CONTENT_LENGTH, body_bytes.len())
                .header(header::USER_AGENT, USER_AGENT_VALUE)
                .header(header::CONNECTION, "close")
                .body(Full::new(body_bytes.clone()))
                .map_err(|err| {
                    ApiError::internal(format!("Failed to build GitHub OAuth request: {err}"))
                })
        })
        .await
    }

    pub async fn request_device_code(
        &self,
        client_id: &str,
        scope: &str,
    ) -> Result<GitHubDeviceCodeResponse, ApiError> {
        #[derive(Deserialize)]
        struct RawDeviceCode {
            device_code: Option<String>,
            user_code: Option<String>,
            verification_uri: Option<String>,
            expires_in: Option<u64>,
            interval: Option<u64>,
            error: Option<String>,
            error_description: Option<String>,
        }

        let clean_id = client_id.trim();
        if clean_id.is_empty() {
            return Err(ApiError::validation(
                "GitHub OAuth client_id cannot be empty",
            ));
        }

        let (status, body) = self
            .post_oauth_form(
                "/login/device/code",
                &[("client_id", clean_id), ("scope", scope)],
            )
            .await?;

        let parsed: RawDeviceCode = serde_json::from_slice(&body).map_err(|err| {
            ApiError::internal(format!(
                "Invalid GitHub Device Flow response (HTTP {}): {err}",
                status.as_u16()
            ))
        })?;

        if let Some(err_code) = parsed.error {
            let desc = parsed.error_description.unwrap_or(err_code);
            return Err(ApiError::validation(format!(
                "GitHub Device Flow rejected request: {desc}"
            )));
        }

        if !status.is_success() {
            return Err(ApiError::internal(format!(
                "GitHub Device Flow returned HTTP {}",
                status.as_u16()
            )));
        }

        let device_code = parsed
            .device_code
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ApiError::internal("GitHub Device Flow missing device_code"))?;
        let user_code = parsed
            .user_code
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ApiError::internal("GitHub Device Flow missing user_code"))?;
        let verification_uri = parsed
            .verification_uri
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "https://github.com/login/device".to_string());

        Ok(GitHubDeviceCodeResponse {
            device_code,
            user_code,
            verification_uri,
            expires_in: parsed.expires_in.unwrap_or(900),
            interval: parsed.interval.unwrap_or(5).max(1),
        })
    }

    pub async fn poll_device_access_token(
        &self,
        client_id: &str,
        device_code: &str,
    ) -> Result<DeviceTokenPollOutcome, ApiError> {
        #[derive(Deserialize)]
        struct RawTokenResp {
            access_token: Option<String>,
            error: Option<String>,
            error_description: Option<String>,
            interval: Option<u64>,
        }

        let (status, body) = self
            .post_oauth_form(
                "/login/oauth/access_token",
                &[
                    ("client_id", client_id.trim()),
                    ("device_code", device_code.trim()),
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ],
            )
            .await?;

        if !status.is_success() {
            return Ok(DeviceTokenPollOutcome::Error(format!(
                "GitHub token endpoint returned HTTP {}",
                status.as_u16()
            )));
        }

        let parsed: RawTokenResp = serde_json::from_slice(&body)
            .map_err(|err| ApiError::internal(format!("Invalid GitHub OAuth token JSON: {err}")))?;

        if let Some(tok) = parsed.access_token.filter(|s| !s.trim().is_empty()) {
            return Ok(DeviceTokenPollOutcome::Authorized(tok));
        }

        match parsed.error.as_deref() {
            Some("authorization_pending") => Ok(DeviceTokenPollOutcome::Pending),
            Some("slow_down") => Ok(DeviceTokenPollOutcome::SlowDown(parsed.interval)),
            Some("expired_token") => Ok(DeviceTokenPollOutcome::Expired),
            Some("access_denied") => Ok(DeviceTokenPollOutcome::Denied),
            Some(other) => Ok(DeviceTokenPollOutcome::Error(
                parsed
                    .error_description
                    .unwrap_or_else(|| other.to_string()),
            )),
            None => Ok(DeviceTokenPollOutcome::Pending),
        }
    }

    pub(crate) async fn search_api_json(
        &self,
        token: Option<&str>,
        path_and_query: &str,
    ) -> Result<(StatusCode, Bytes), ApiError> {
        self.get_bytes_with_optional_token(token, path_and_query)
            .await
    }

    pub(crate) async fn fetch_url_bytes(
        &self,
        initial_url: &str,
        token: Option<&str>,
        accept: &str,
        max_bytes: usize,
    ) -> Result<(StatusCode, Bytes), ApiError> {
        let mut current = initial_url.trim().to_string();
        for _hop in 0..6 {
            let endpoint = parse_api_endpoint(&current)?;
            let uri = if endpoint.base_path.is_empty() {
                "/".to_string()
            } else {
                endpoint.base_path.clone()
            };
            let tcp = connect_tcp_for_endpoint(&endpoint).await?;
            let mut builder = Request::builder()
                .method(Method::GET)
                .uri(&uri)
                .header(header::HOST, &endpoint.host_header)
                .header(header::ACCEPT, accept)
                .header(header::USER_AGENT, USER_AGENT_VALUE)
                .header(header::CONNECTION, "close");
            if let Some(tok) = token.map(str::trim).filter(|s| !s.is_empty()) {
                // Only send GitHub auth token back to github.com / api.github.com hosts
                let lower_host = endpoint.host.to_ascii_lowercase();
                if lower_host == "api.github.com" || lower_host == "github.com" {
                    builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
                }
            }
            let req = builder
                .body(Empty::new())
                .map_err(|err| ApiError::internal(format!("Failed to build GET request: {err}")))?;

            let fut = async {
                if endpoint.use_tls {
                    let native = NativeTlsConnector::new()
                        .map_err(|err| ApiError::internal(format!("TLS init failed: {err}")))?;
                    let connector = TlsConnector::from(native);
                    let tls_stream = connector
                        .connect(&endpoint.host, tcp)
                        .await
                        .map_err(|err| ApiError::internal(format!("TLS failed: {err}")))?;
                    execute_http1_bounded(tls_stream, req, max_bytes).await
                } else {
                    execute_http1_bounded(tcp, req, max_bytes).await
                }
            };
            let (status, location, body) = tokio::time::timeout(REQUEST_TIMEOUT, fut)
                .await
                .map_err(|_| ApiError::internal("HTTP download timed out"))??;

            if matches!(
                status,
                StatusCode::MOVED_PERMANENTLY
                    | StatusCode::FOUND
                    | StatusCode::TEMPORARY_REDIRECT
                    | StatusCode::PERMANENT_REDIRECT
            ) {
                if let Some(next_loc) = location {
                    if next_loc.starts_with("https://") || next_loc.starts_with("http://") {
                        current = next_loc;
                        continue;
                    }
                    if next_loc.starts_with('/') {
                        let scheme = if endpoint.use_tls { "https" } else { "http" };
                        current = format!("{scheme}://{}{next_loc}", endpoint.host_header);
                        continue;
                    }
                }
            }
            return Ok((status, body));
        }
        Err(ApiError::validation(
            "too many HTTP redirects while fetching skill source",
        ))
    }

    async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        token: &str,
        path_and_query: &str,
    ) -> Result<T, ApiError> {
        let (status, body) = self.get_bytes(token, path_and_query).await?;
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(ApiError::validation(format!(
                "GitHub rejected token or rate limit reached (HTTP {})",
                status.as_u16()
            )));
        }
        if status == StatusCode::NOT_FOUND {
            return Err(ApiError::not_found(format!(
                "GitHub resource not found: {path_and_query}"
            )));
        }
        if !status.is_success() {
            return Err(ApiError::internal(format!(
                "GitHub API returned HTTP {}",
                status.as_u16()
            )));
        }
        serde_json::from_slice::<T>(&body)
            .map_err(|err| ApiError::internal(format!("Invalid GitHub JSON response: {err}")))
    }

    async fn get_json_optional<T: serde::de::DeserializeOwned>(
        &self,
        token: &str,
        path_and_query: &str,
    ) -> Option<T> {
        let Ok((status, body)) = self.get_bytes(token, path_and_query).await else {
            return None;
        };
        if !status.is_success() {
            return None;
        }
        serde_json::from_slice::<T>(&body).ok()
    }

    pub async fn verify_user(&self, token: &str) -> Result<String, ApiError> {
        #[derive(Deserialize)]
        struct GhUser {
            login: String,
        }
        let u: GhUser = self.get_json(token, "/user").await?;
        Ok(u.login)
    }

    pub async fn list_user_repos(&self, token: &str) -> Result<Vec<GitHubRepoItemDto>, ApiError> {
        let mut all = Vec::new();
        for page in 1..=2 {
            let path = format!(
                "/user/repos?per_page=100&page={page}&sort=updated&affiliation=owner,collaborator,organization_member"
            );
            let batch: Vec<GhRepoRaw> = self.get_json(token, &path).await?;
            let count = batch.len();
            all.extend(batch.into_iter().map(GhRepoRaw::into_dto));
            if count < 100 {
                break;
            }
        }
        Ok(all)
    }

    pub async fn fetch_repo_snapshot(
        &self,
        token: &str,
        owner_repo: &str,
    ) -> Result<GitHubRepoSnapshotDto, ApiError> {
        let base = format!("/repos/{owner_repo}");
        let p_pulls = format!("{base}/pulls?state=all&sort=updated&direction=desc&per_page=15");
        let p_issues = format!("{base}/issues?state=all&sort=updated&direction=desc&per_page=40");
        let p_milestones = format!("{base}/milestones?state=all&per_page=20");
        let p_runs = format!("{base}/actions/runs?per_page=6");
        let p_releases = format!("{base}/releases?per_page=6");
        let p_branches = format!("{base}/branches?per_page=30");
        let (repo_res, prs_opt, issues_opt, milestones_opt, runs_opt, releases_opt, branches_opt) = tokio::join!(
            self.get_json::<GhRepoRaw>(token, &base),
            self.get_json_optional::<Vec<GhPrRaw>>(token, &p_pulls),
            self.get_json_optional::<Vec<GhIssueRaw>>(token, &p_issues),
            self.get_json_optional::<Vec<GhMilestoneRaw>>(token, &p_milestones),
            self.get_json_optional::<GhRunsResp>(token, &p_runs),
            self.get_json_optional::<Vec<GhReleaseRaw>>(token, &p_releases),
            self.get_json_optional::<Vec<serde_json::Value>>(token, &p_branches),
        );

        let repo_dto = repo_res?.into_dto();
        let prs: Vec<GitHubPrSummaryDto> = prs_opt
            .unwrap_or_default()
            .into_iter()
            .map(GhPrRaw::into_dto)
            .collect();
        let open_prs_count = prs
            .iter()
            .filter(|p| p.state == "open" && !p.merged)
            .count();
        let merged_prs_count = prs.iter().filter(|p| p.merged).count();

        let all_issues: Vec<GhIssueRaw> = issues_opt
            .unwrap_or_default()
            .into_iter()
            .filter(|i| i.pull_request.is_none())
            .collect();
        let open_issues_count = all_issues.iter().filter(|i| i.state == "open").count();
        let closed_issues_count = all_issues.iter().filter(|i| i.state == "closed").count();
        let issues: Vec<GitHubIssueSummaryDto> = all_issues
            .into_iter()
            .filter(|i| i.state == "open")
            .take(15)
            .map(GhIssueRaw::into_dto)
            .collect();

        let milestones = milestones_opt
            .unwrap_or_default()
            .into_iter()
            .map(GhMilestoneRaw::into_dto)
            .collect();

        let ci_runs = runs_opt
            .map(|r| {
                r.workflow_runs
                    .into_iter()
                    .map(GhRunRaw::into_dto)
                    .collect()
            })
            .unwrap_or_default();

        let releases = releases_opt
            .unwrap_or_default()
            .into_iter()
            .map(GhReleaseRaw::into_dto)
            .collect();

        let branches_count = branches_opt.map_or(1, |b| b.len().max(1) as u32);

        Ok(GitHubRepoSnapshotDto {
            repo: repo_dto,
            branches_count,
            prs,
            open_prs_count,
            merged_prs_count,
            issues,
            open_issues_count,
            closed_issues_count,
            milestones,
            ci_runs,
            releases,
            fetched_at: Utc::now().to_rfc3339(),
        })
    }

    pub async fn fetch_pr_detail(
        &self,
        token: &str,
        owner_repo: &str,
        number: u64,
    ) -> Result<GitHubPrDetailDto, ApiError> {
        let base = format!("/repos/{owner_repo}/pulls/{number}");
        let p_files = format!("{base}/files?per_page=25");
        let p_reviews = format!("{base}/reviews?per_page=15");
        let (pr_res, files_opt, reviews_opt) = tokio::join!(
            self.get_json::<GhPrDetailRaw>(token, &base),
            self.get_json_optional::<Vec<GhPrFileRaw>>(token, &p_files),
            self.get_json_optional::<Vec<GhReviewRaw>>(token, &p_reviews),
        );

        let pr = pr_res?;
        let reviews = reviews_opt.unwrap_or_default();
        let review_state = derive_review_state(&reviews, pr.merged);
        let files = files_opt
            .unwrap_or_default()
            .into_iter()
            .map(|f| GitHubPrFileDto {
                filename: f.filename,
                status: f.status,
                additions: f.additions,
                deletions: f.deletions,
            })
            .collect();

        Ok(GitHubPrDetailDto {
            number: pr.number,
            title: pr.title,
            state: pr.state,
            draft: pr.draft.unwrap_or(false),
            merged: pr.merged.unwrap_or_else(|| pr.merged_at.is_some()),
            merged_at: pr.merged_at,
            html_url: pr.html_url,
            user_login: pr.user.map(|u| u.login),
            head_ref: pr.head.map(|h| h.r#ref),
            base_ref: pr.base.map(|b| b.r#ref),
            body: pr
                .body
                .map(|b| b.trim().chars().take(600).collect())
                .filter(|s: &String| !s.is_empty()),
            additions: pr.additions.unwrap_or(0),
            deletions: pr.deletions.unwrap_or(0),
            changed_files: pr.changed_files.unwrap_or(0),
            commits: pr.commits.unwrap_or(0),
            mergeable_state: pr.mergeable_state,
            review_state,
            labels: pr.labels.into_iter().map(GhLabelRaw::into_dto).collect(),
            files,
            created_at: pr.created_at,
            updated_at: pr.updated_at,
        })
    }

    pub async fn fetch_skill_reputation(
        &self,
        token: Option<&str>,
        owner_repo: Option<&str>,
        search_query: &str,
    ) -> Result<SkillReputationDto, ApiError> {
        #[derive(Deserialize)]
        struct SkillRepoMetaRaw {
            stargazers_count: Option<u64>,
            forks_count: Option<u64>,
            subscribers_count: Option<u64>,
            watchers_count: Option<u64>,
            open_issues_count: Option<u64>,
            archived: Option<bool>,
            license: Option<LicenseRaw>,
            pushed_at: Option<String>,
            description: Option<String>,
            #[serde(default)]
            topics: Vec<String>,
        }
        #[derive(Deserialize)]
        struct LicenseRaw {
            spdx_id: Option<String>,
            name: Option<String>,
        }
        #[derive(Deserialize)]
        struct ReactionsRaw {
            #[serde(rename = "+1")]
            plus_one: Option<u64>,
            #[serde(rename = "-1")]
            minus_one: Option<u64>,
        }
        #[derive(Deserialize)]
        struct SkillIssueRaw {
            number: u64,
            title: String,
            state: String,
            comments: Option<u64>,
            reactions: Option<ReactionsRaw>,
            html_url: String,
            updated_at: String,
            pull_request: Option<serde_json::Value>,
        }
        #[derive(Deserialize)]
        struct RepoSearchResp {
            #[serde(default)]
            items: Vec<RepoSearchItemRaw>,
        }
        #[derive(Deserialize)]
        struct RepoSearchItemRaw {
            full_name: String,
            description: Option<String>,
            stargazers_count: Option<u64>,
            html_url: String,
            pushed_at: Option<String>,
        }

        let mut repo_meta: Option<SkillRepoMetaRaw> = None;
        let mut issues = Vec::new();
        let clean_repo = owner_repo.map(str::trim).filter(|s| !s.is_empty());

        if let Some(slug) = clean_repo {
            let repo_path = format!("/repos/{slug}");
            let (st, body) = self
                .get_bytes_with_optional_token(token, &repo_path)
                .await?;
            if st.is_success() {
                repo_meta = serde_json::from_slice::<SkillRepoMetaRaw>(&body).ok();
            } else if st == StatusCode::FORBIDDEN || st == StatusCode::UNAUTHORIZED {
                return Err(ApiError::validation(format!(
                    "GitHub rate limit or auth rejected (HTTP {})",
                    st.as_u16()
                )));
            }

            let issues_path = format!("{repo_path}/issues?state=all&sort=comments&per_page=8");
            if let Ok((ist, ibody)) = self
                .get_bytes_with_optional_token(token, &issues_path)
                .await
            {
                if ist.is_success() {
                    if let Ok(raw_issues) = serde_json::from_slice::<Vec<SkillIssueRaw>>(&ibody) {
                        issues = raw_issues
                            .into_iter()
                            .filter(|i| i.pull_request.is_none())
                            .take(5)
                            .map(|i| CommunityIssueDigestDto {
                                number: i.number,
                                title: i.title,
                                state: i.state,
                                comments: i.comments.unwrap_or(0),
                                thumbs_up: i
                                    .reactions
                                    .as_ref()
                                    .and_then(|r| r.plus_one)
                                    .unwrap_or(0),
                                thumbs_down: i
                                    .reactions
                                    .as_ref()
                                    .and_then(|r| r.minus_one)
                                    .unwrap_or(0),
                                url: i.html_url,
                                updated_at: i.updated_at,
                            })
                            .collect();
                    }
                }
            }
        }

        let encoded_q = form_encode_component(&format!("{search_query} skill"));
        let search_path = format!("/search/repositories?q={encoded_q}&sort=stars&per_page=5");
        let mut similar_repos = Vec::new();
        if let Ok((sst, sbody)) = self
            .get_bytes_with_optional_token(token, &search_path)
            .await
        {
            if sst.is_success() {
                if let Ok(parsed) = serde_json::from_slice::<RepoSearchResp>(&sbody) {
                    for item in parsed.items {
                        if clean_repo.is_some_and(|r| r.eq_ignore_ascii_case(&item.full_name)) {
                            continue;
                        }
                        similar_repos.push(SimilarSkillRepoDto {
                            full_name: item.full_name,
                            description: item.description.unwrap_or_default(),
                            stars: item.stargazers_count.unwrap_or(0),
                            html_url: item.html_url,
                            pushed_at: item.pushed_at,
                        });
                    }
                }
            }
        }

        if repo_meta.is_none() && similar_repos.is_empty() {
            return Err(ApiError::not_found(
                "No GitHub repository metadata or similar skill repos found",
            ));
        }

        Ok(SkillReputationDto {
            source_repo: clean_repo.map(ToOwned::to_owned),
            github_stars: repo_meta.as_ref().and_then(|m| m.stargazers_count),
            github_forks: repo_meta.as_ref().and_then(|m| m.forks_count),
            github_watchers: repo_meta
                .as_ref()
                .and_then(|m| m.subscribers_count.or(m.watchers_count)),
            github_open_issues: repo_meta.as_ref().and_then(|m| m.open_issues_count),
            github_archived: repo_meta.as_ref().and_then(|m| m.archived).unwrap_or(false),
            github_license: repo_meta.as_ref().and_then(|m| {
                m.license
                    .as_ref()
                    .and_then(|l| l.spdx_id.clone().or_else(|| l.name.clone()))
            }),
            github_pushed_at: repo_meta.as_ref().and_then(|m| m.pushed_at.clone()),
            github_description: repo_meta.as_ref().and_then(|m| m.description.clone()),
            github_topics: repo_meta.map(|m| m.topics).unwrap_or_default(),
            community_issues: issues,
            similar_repos,
            external_reviews: Vec::new(),
            fetch_status: "ok".to_string(),
            fetch_error: None,
            fetched_at: Some(Utc::now().to_rfc3339()),
        })
    }

    pub async fn create_runner_registration_token(
        &self,
        token: &str,
        owner_repo: &str,
    ) -> Result<GitHubRunnerTokenDto, ApiError> {
        #[derive(Deserialize)]
        struct RawRunnerToken {
            token: String,
            expires_at: String,
        }
        let path = format!("/repos/{owner_repo}/actions/runners/registration-token");
        let (status, body) = self.post_api_json_bytes(token, &path, None).await?;
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(ApiError::validation(
                "GitHub token lacks repository admin permission for self-hosted runner registration; paste a manual token from GitHub Settings -> Actions -> Runners.",
            ));
        }
        if status == StatusCode::NOT_FOUND {
            return Err(ApiError::not_found(format!(
                "Repository '{owner_repo}' not found or admin access unavailable"
            )));
        }
        if !status.is_success() {
            return Err(ApiError::internal(format!(
                "GitHub runner token request failed (HTTP {})",
                status.as_u16()
            )));
        }
        let parsed: RawRunnerToken = serde_json::from_slice(&body).map_err(|err| {
            ApiError::internal(format!("Invalid GitHub runner token JSON: {err}"))
        })?;
        Ok(GitHubRunnerTokenDto {
            token: parsed.token,
            expires_at: parsed.expires_at,
        })
    }

    pub async fn list_actions_runs(
        &self,
        token: &str,
        owner_repo: &str,
        branch: Option<&str>,
        limit: usize,
    ) -> Result<Vec<GitHubActionsRunItemDto>, ApiError> {
        #[derive(Deserialize)]
        struct RawActionsRunsResp {
            #[serde(default)]
            workflow_runs: Vec<RawActionsRun>,
        }
        #[derive(Deserialize)]
        struct RawActionsRun {
            id: u64,
            name: Option<String>,
            display_title: Option<String>,
            status: String,
            conclusion: Option<String>,
            head_branch: Option<String>,
            head_sha: Option<String>,
            html_url: String,
            created_at: String,
            updated_at: Option<String>,
        }
        #[derive(Deserialize)]
        struct RawArtifactsResp {
            #[serde(default)]
            artifacts: Vec<RawArtifact>,
        }
        #[derive(Deserialize)]
        struct RawArtifact {
            id: u64,
            name: String,
            size_in_bytes: Option<u64>,
            expired: Option<bool>,
            archive_download_url: String,
            created_at: Option<String>,
        }

        let per_page = limit.clamp(1, 20);
        let mut path = format!("/repos/{owner_repo}/actions/runs?per_page={per_page}");
        if let Some(b) = branch.map(str::trim).filter(|s| !s.is_empty()) {
            path.push_str(&format!("&branch={}", form_encode_component(b)));
        }
        let resp: RawActionsRunsResp = self.get_json(token, &path).await?;
        let mut items: Vec<GitHubActionsRunItemDto> = resp
            .workflow_runs
            .into_iter()
            .map(|r| {
                let updated = r.updated_at.unwrap_or_else(|| r.created_at.clone());
                GitHubActionsRunItemDto {
                    id: r.id,
                    name: r.name.unwrap_or_else(|| "Workflow".to_string()),
                    display_title: r.display_title,
                    status: r.status,
                    conclusion: r.conclusion,
                    head_branch: r.head_branch,
                    head_sha: r.head_sha,
                    html_url: r.html_url,
                    created_at: r.created_at,
                    updated_at: updated,
                    artifacts: Vec::new(),
                }
            })
            .collect();

        // Populate artifact metadata for the top 3 recent runs (0 background polling).
        for run in items.iter_mut().take(3) {
            let art_path = format!(
                "/repos/{owner_repo}/actions/runs/{}/artifacts?per_page=10",
                run.id
            );
            if let Some(arts) = self
                .get_json_optional::<RawArtifactsResp>(token, &art_path)
                .await
            {
                run.artifacts = arts
                    .artifacts
                    .into_iter()
                    .map(|a| GitHubArtifactItemDto {
                        id: a.id,
                        name: a.name,
                        size_in_bytes: a.size_in_bytes.unwrap_or(0),
                        expired: a.expired.unwrap_or(false),
                        archive_download_url: a.archive_download_url,
                        created_at: a.created_at,
                    })
                    .collect();
            }
        }
        Ok(items)
    }

    pub async fn dispatch_workflow(
        &self,
        token: &str,
        owner_repo: &str,
        workflow_file: &str,
        git_ref: &str,
        inputs: serde_json::Value,
    ) -> Result<GitHubWorkflowDispatchDto, ApiError> {
        let clean_wf = workflow_file.trim();
        let clean_ref = git_ref.trim();
        if clean_wf.is_empty()
            || clean_wf.contains("..")
            || !clean_wf
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            return Err(ApiError::validation("Invalid workflow file name"));
        }
        if clean_ref.is_empty()
            || clean_ref.len() > 200
            || clean_ref.chars().any(char::is_whitespace)
        {
            return Err(ApiError::validation(
                "Invalid git ref for workflow dispatch",
            ));
        }
        let path = format!("/repos/{owner_repo}/actions/workflows/{clean_wf}/dispatches");
        let payload = serde_json::json!({
            "ref": clean_ref,
            "inputs": inputs,
        });
        let (status, body) = self
            .post_api_json_bytes(token, &path, Some(&payload))
            .await?;
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(ApiError::validation(
                "GitHub token lacks Actions write permission to dispatch workflows",
            ));
        }
        if !status.is_success() {
            let detail = String::from_utf8_lossy(&body);
            return Err(ApiError::internal(format!(
                "GitHub workflow dispatch failed (HTTP {}): {}",
                status.as_u16(),
                detail.trim()
            )));
        }
        Ok(GitHubWorkflowDispatchDto {
            dispatched: true,
            workflow_file: clean_wf.to_string(),
            git_ref: clean_ref.to_string(),
            message: format!("Dispatched {clean_wf} on {clean_ref}"),
        })
    }
}

fn derive_review_state(reviews: &[GhReviewRaw], merged: Option<bool>) -> String {
    if merged == Some(true) {
        return "merged".to_string();
    }
    let mut latest_by_user: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    for r in reviews {
        let user = r
            .user
            .as_ref()
            .map(|u| u.login.clone())
            .unwrap_or_else(|| "reviewer".to_string());
        let st = r.state.to_ascii_uppercase();
        if st == "APPROVED" || st == "CHANGES_REQUESTED" || st == "COMMENTED" {
            latest_by_user.insert(user, st);
        }
    }
    if latest_by_user.values().any(|s| s == "CHANGES_REQUESTED") {
        "changes_requested".to_string()
    } else if latest_by_user.values().any(|s| s == "APPROVED") {
        "approved".to_string()
    } else if !latest_by_user.is_empty() {
        "commented".to_string()
    } else {
        "pending".to_string()
    }
}

#[derive(Deserialize)]
struct GhUserRef {
    login: String,
}

#[derive(Deserialize)]
struct GhBranchRef {
    #[serde(rename = "ref")]
    r#ref: String,
}

#[derive(Deserialize)]
struct GhLabelRaw {
    name: String,
    color: Option<String>,
}

impl GhLabelRaw {
    fn into_dto(self) -> GitHubLabelDto {
        GitHubLabelDto {
            name: self.name,
            color: self.color,
        }
    }
}

#[derive(Deserialize)]
struct GhRepoRaw {
    full_name: String,
    name: String,
    owner: GhUserRef,
    html_url: String,
    description: Option<String>,
    default_branch: Option<String>,
    private: Option<bool>,
    stargazers_count: Option<u32>,
    forks_count: Option<u32>,
    open_issues_count: Option<u32>,
    language: Option<String>,
    pushed_at: Option<String>,
}

impl GhRepoRaw {
    fn into_dto(self) -> GitHubRepoItemDto {
        GitHubRepoItemDto {
            full_name: self.full_name,
            name: self.name,
            owner: self.owner.login,
            html_url: self.html_url,
            description: self.description,
            default_branch: self.default_branch.unwrap_or_else(|| "main".to_string()),
            private: self.private.unwrap_or(false),
            stargazers_count: self.stargazers_count.unwrap_or(0),
            forks_count: self.forks_count.unwrap_or(0),
            open_issues_count: self.open_issues_count.unwrap_or(0),
            language: self.language,
            pushed_at: self.pushed_at,
        }
    }
}

#[derive(Deserialize)]
struct GhPrRaw {
    number: u64,
    title: String,
    state: String,
    draft: Option<bool>,
    merged_at: Option<String>,
    html_url: String,
    user: Option<GhUserRef>,
    head: Option<GhBranchRef>,
    base: Option<GhBranchRef>,
    #[serde(default)]
    labels: Vec<GhLabelRaw>,
    created_at: String,
    updated_at: String,
}

impl GhPrRaw {
    fn into_dto(self) -> GitHubPrSummaryDto {
        GitHubPrSummaryDto {
            number: self.number,
            title: self.title,
            state: self.state,
            draft: self.draft.unwrap_or(false),
            merged: self.merged_at.is_some(),
            merged_at: self.merged_at,
            html_url: self.html_url,
            user_login: self.user.map(|u| u.login),
            head_ref: self.head.map(|h| h.r#ref),
            base_ref: self.base.map(|b| b.r#ref),
            labels: self.labels.into_iter().map(GhLabelRaw::into_dto).collect(),
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

#[derive(Deserialize)]
struct GhPrDetailRaw {
    number: u64,
    title: String,
    state: String,
    draft: Option<bool>,
    merged: Option<bool>,
    merged_at: Option<String>,
    html_url: String,
    user: Option<GhUserRef>,
    head: Option<GhBranchRef>,
    base: Option<GhBranchRef>,
    body: Option<String>,
    additions: Option<u32>,
    deletions: Option<u32>,
    changed_files: Option<u32>,
    commits: Option<u32>,
    mergeable_state: Option<String>,
    #[serde(default)]
    labels: Vec<GhLabelRaw>,
    created_at: String,
    updated_at: String,
}

#[derive(Deserialize)]
struct GhPrFileRaw {
    filename: String,
    status: String,
    additions: u32,
    deletions: u32,
}

#[derive(Deserialize)]
struct GhReviewRaw {
    user: Option<GhUserRef>,
    state: String,
}

#[derive(Deserialize)]
struct GhIssueRaw {
    number: u64,
    title: String,
    state: String,
    html_url: String,
    user: Option<GhUserRef>,
    #[serde(default)]
    labels: Vec<GhLabelRaw>,
    pull_request: Option<serde_json::Value>,
    created_at: String,
    updated_at: String,
}

impl GhIssueRaw {
    fn into_dto(self) -> GitHubIssueSummaryDto {
        GitHubIssueSummaryDto {
            number: self.number,
            title: self.title,
            state: self.state,
            html_url: self.html_url,
            user_login: self.user.map(|u| u.login),
            labels: self.labels.into_iter().map(GhLabelRaw::into_dto).collect(),
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

#[derive(Deserialize)]
struct GhMilestoneRaw {
    number: u64,
    title: String,
    state: String,
    open_issues: u32,
    closed_issues: u32,
    due_on: Option<String>,
    html_url: Option<String>,
}

impl GhMilestoneRaw {
    fn into_dto(self) -> GitHubMilestoneDto {
        GitHubMilestoneDto {
            number: self.number,
            title: self.title,
            state: self.state,
            open_issues: self.open_issues,
            closed_issues: self.closed_issues,
            due_on: self.due_on,
            html_url: self.html_url,
        }
    }
}

#[derive(Deserialize)]
struct GhRunsResp {
    #[serde(default)]
    workflow_runs: Vec<GhRunRaw>,
}

#[derive(Deserialize)]
struct GhRunRaw {
    id: u64,
    name: Option<String>,
    status: String,
    conclusion: Option<String>,
    head_branch: Option<String>,
    #[serde(default)]
    head_sha: Option<String>,
    html_url: String,
    created_at: String,
}

impl GhRunRaw {
    fn into_dto(self) -> GitHubCiRunDto {
        GitHubCiRunDto {
            id: self.id,
            name: self.name.unwrap_or_else(|| "Workflow".to_string()),
            status: self.status,
            conclusion: self.conclusion,
            head_branch: self.head_branch,
            head_sha: self.head_sha,
            html_url: self.html_url,
            created_at: self.created_at,
        }
    }
}

#[derive(Deserialize)]
struct GhReleaseRaw {
    tag_name: String,
    name: Option<String>,
    html_url: String,
    published_at: Option<String>,
    prerelease: Option<bool>,
}

impl GhReleaseRaw {
    fn into_dto(self) -> GitHubReleaseDto {
        GitHubReleaseDto {
            tag_name: self.tag_name,
            name: self.name,
            html_url: self.html_url,
            published_at: self.published_at,
            prerelease: self.prerelease.unwrap_or(false),
        }
    }
}
