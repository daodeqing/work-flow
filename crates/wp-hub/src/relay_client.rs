use std::time::Duration;

use axum::body::Bytes;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::{BodyExt, Full, Limited};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use native_tls::TlsConnector as NativeTlsConnector;
use tokio::net::TcpStream;
use tokio_native_tls::TlsConnector;
use wp_core::config::validate_relay_url;
use wp_core::dto::relay::{RelaySyncRequest, RelaySyncResponse};

use crate::error::ApiError;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
pub struct RelayHttpClient;

#[derive(Debug, Clone)]
struct ParsedEndpoint {
    use_tls: bool,
    host: String,
    port: u16,
    host_header: String,
    request_path: String,
}

impl RelayHttpClient {
    pub fn new() -> Self {
        Self
    }

    pub async fn post_sync(
        &self,
        base_url: &str,
        token: &str,
        sync_req: &RelaySyncRequest,
    ) -> Result<RelaySyncResponse, ApiError> {
        let endpoint = parse_relay_endpoint(base_url, "/api/v1/sync")?;
        let payload = serde_json::to_vec(sync_req).map_err(|err| {
            ApiError::internal(format!("failed to serialize sync request: {err}"))
        })?;

        let response = tokio::time::timeout(
            REQUEST_TIMEOUT,
            send_post_json(&endpoint, token, Bytes::from(payload)),
        )
        .await
        .map_err(|_| ApiError::relay_sync_failed("relay sync request timed out"))??;

        let (status, body) = response;
        if !status.is_success() {
            return Err(ApiError::relay_sync_failed(format!(
                "relay rejected sync with HTTP {}",
                status.as_u16()
            )));
        }

        serde_json::from_slice::<RelaySyncResponse>(&body).map_err(|err| {
            ApiError::relay_sync_failed(format!("invalid relay sync JSON response: {err}"))
        })
    }
}

async fn send_post_json(
    endpoint: &ParsedEndpoint,
    token: &str,
    payload: Bytes,
) -> Result<(StatusCode, Bytes), ApiError> {
    let tcp = tokio::time::timeout(
        CONNECT_TIMEOUT,
        TcpStream::connect((endpoint.host.as_str(), endpoint.port)),
    )
    .await
    .map_err(|_| ApiError::relay_sync_failed("relay TCP connect timed out"))?
    .map_err(|err| ApiError::relay_sync_failed(format!("relay connection failed: {err}")))?;

    let req = Request::builder()
        .method(Method::POST)
        .uri(&endpoint.request_path)
        .header(header::HOST, &endpoint.host_header)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json")
        .header(header::CONNECTION, "close")
        .body(Full::new(payload))
        .map_err(|err| ApiError::internal(format!("failed to build relay HTTP request: {err}")))?;

    if endpoint.use_tls {
        let native = NativeTlsConnector::new()
            .map_err(|err| ApiError::relay_sync_failed(format!("TLS init failed: {err}")))?;
        let connector = TlsConnector::from(native);
        let tls_stream = connector
            .connect(&endpoint.host, tcp)
            .await
            .map_err(|err| ApiError::relay_sync_failed(format!("TLS handshake failed: {err}")))?;
        execute_http1(tls_stream, req).await
    } else {
        execute_http1(tcp, req).await
    }
}

async fn execute_http1<S>(
    stream: S,
    req: Request<Full<Bytes>>,
) -> Result<(StatusCode, Bytes), ApiError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let io = TokioIo::new(stream);
    let (mut sender, conn) = http1::handshake(io)
        .await
        .map_err(|err| ApiError::relay_sync_failed(format!("HTTP handshake failed: {err}")))?;

    tokio::spawn(async move {
        let _ = conn.await;
    });

    let resp = sender
        .send_request(req)
        .await
        .map_err(|err| ApiError::relay_sync_failed(format!("HTTP request failed: {err}")))?;

    let status = resp.status();
    let collected = Limited::new(resp.into_body(), MAX_RESPONSE_BYTES)
        .collect()
        .await
        .map_err(|err| {
            ApiError::relay_sync_failed(format!("failed to read relay response body: {err}"))
        })?;

    Ok((status, collected.to_bytes()))
}

fn parse_relay_endpoint(base_url: &str, suffix: &str) -> Result<ParsedEndpoint, ApiError> {
    let normalized = validate_relay_url(base_url).map_err(ApiError::from)?;
    let (use_tls, rest) = if let Some(after) = normalized.strip_prefix("https://") {
        (true, after)
    } else if let Some(after) = normalized.strip_prefix("http://") {
        (false, after)
    } else {
        return Err(ApiError::bad_request(
            "relay_url must use http:// or https://",
        ));
    };

    let default_port = if use_tls { 443 } else { 80 };
    let (authority, base_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };

    let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
        let Some((ipv6, port_part)) = after_bracket.split_once(']') else {
            return Err(ApiError::bad_request("invalid IPv6 host in relay_url"));
        };
        let port = if let Some(p) = port_part.strip_prefix(':') {
            p.parse::<u16>()
                .map_err(|_| ApiError::bad_request("invalid port in relay_url"))?
        } else {
            default_port
        };
        (ipv6.to_string(), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        let port = p
            .parse::<u16>()
            .map_err(|_| ApiError::bad_request("invalid port in relay_url"))?;
        (h.to_string(), port)
    } else {
        (authority.to_string(), default_port)
    };

    let trimmed_base = base_path.trim_end_matches('/');
    let request_path = if trimmed_base.is_empty() {
        suffix.to_string()
    } else {
        format!("{trimmed_base}{suffix}")
    };

    Ok(ParsedEndpoint {
        use_tls,
        host,
        port,
        host_header: authority.to_string(),
        request_path,
    })
}
