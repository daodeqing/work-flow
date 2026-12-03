use std::collections::BTreeMap;
use std::process::Stdio;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::{BodyExt, Full, Limited};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use native_tls::TlsConnector as NativeTlsConnector;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::Command;
use tokio_native_tls::TlsConnector;
use wp_core::dto::intelligence::{McpProbeResultDto, McpToolInfoDto};
use wp_core::mcp_inventory::McpProbeTarget;

const PROBE_TIMEOUT: Duration = Duration::from_secs(6);
const MAX_HTTP_BYTES: usize = 2 * 1024 * 1024;

fn redact_secrets(mut text: String, secrets: &[String]) -> String {
    for secret in secrets {
        let s = secret.trim();
        if s.len() >= 4 {
            text = text.replace(s, "[REDACTED]");
        }
    }
    text
}

fn secret_values(
    env: &BTreeMap<String, String>,
    headers: &BTreeMap<String, String>,
) -> Vec<String> {
    env.values()
        .chain(headers.values())
        .filter(|v| v.trim().len() >= 4)
        .cloned()
        .collect()
}

fn terminate_pid_tree(pid: Option<u32>) {
    let Some(pid) = pid else {
        return;
    };
    #[cfg(windows)]
    {
        let mut cmd = std::process::Command::new("taskkill");
        crate::sys::configure_background_command(&mut cmd);
        cmd.args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = cmd.status();
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
    }
}

pub async fn execute_mcp_probe(
    target: &McpProbeTarget,
    confirm_workspace_exec: bool,
) -> McpProbeResultDto {
    let started = Instant::now();
    let secrets = secret_values(&target.env, &target.headers);

    if target.item.scope == "workspace"
        && target.item.transport == "stdio"
        && !confirm_workspace_exec
    {
        return McpProbeResultDto {
            ok: false,
            latency_ms: 0,
            server_name: Some(target.item.name.clone()),
            server_version: None,
            protocol_version: None,
            tools: Vec::new(),
            error: Some("工作区 .mcp.json stdio 服务需要显式确认后再执行本地进程".to_string()),
            requires_confirmation: true,
        };
    }

    let res = match target.item.transport.as_str() {
        "stdio" => tokio::time::timeout(PROBE_TIMEOUT, probe_stdio(target)).await,
        "http" | "sse" => tokio::time::timeout(PROBE_TIMEOUT, probe_http(target)).await,
        other => Ok(Err(format!("unsupported MCP transport '{other}'"))),
    };

    let latency_ms = started.elapsed().as_millis().max(1) as u64;
    match res {
        Ok(Ok(mut ok_res)) => {
            ok_res.latency_ms = latency_ms;
            ok_res
        }
        Ok(Err(err)) => McpProbeResultDto {
            ok: false,
            latency_ms,
            server_name: None,
            server_version: None,
            protocol_version: None,
            tools: Vec::new(),
            error: Some(redact_secrets(err, &secrets)),
            requires_confirmation: false,
        },
        Err(_) => McpProbeResultDto {
            ok: false,
            latency_ms,
            server_name: None,
            server_version: None,
            protocol_version: None,
            tools: Vec::new(),
            error: Some(format!("MCP 连接探测超时（>{}s）", PROBE_TIMEOUT.as_secs())),
            requires_confirmation: false,
        },
    }
}

async fn probe_stdio(target: &McpProbeTarget) -> Result<McpProbeResultDto, String> {
    let program = target
        .item
        .command
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "stdio server has no command configured".to_string())?;

    let mut cmd = Command::new(program);
    crate::sys::configure_background_tokio_command(&mut cmd);
    cmd.args(&target.item.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(ref cwd) = target.working_dir {
        let p = std::path::Path::new(cwd);
        if p.is_dir() {
            cmd.current_dir(p);
        }
    }
    for (k, v) in &target.env {
        cmd.env(k, v);
    }

    let mut child = cmd
        .spawn()
        .map_err(|err| format!("failed to launch '{program}': {err}"))?;
    let pid = child.id();

    let result = async {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "child stdin unavailable".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "child stdout unavailable".to_string())?;

        let init_msg = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "work-platform-probe", "version": env!("CARGO_PKG_VERSION") }
            }
        });
        let initialized_notif = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        });
        let list_msg = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        });

        let payload = format!("{init_msg}\n{initialized_notif}\n{list_msg}\n");
        stdin
            .write_all(payload.as_bytes())
            .await
            .map_err(|err| format!("failed writing initialize frame: {err}"))?;
        let _ = stdin.flush().await;

        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let mut server_name = None;
        let mut server_version = None;
        let mut protocol_version = None;
        let mut tools = Vec::new();
        let mut got_tools = false;

        for _ in 0..48 {
            line.clear();
            let n = reader
                .read_line(&mut line)
                .await
                .map_err(|err| format!("failed reading MCP stdout: {err}"))?;
            if n == 0 {
                break;
            }
            let clean = line.trim().strip_prefix("data:").unwrap_or(line.trim()).trim();
            if clean.is_empty() || !clean.starts_with('{') {
                continue;
            }
            let Ok(val) = serde_json::from_str::<Value>(clean) else {
                continue;
            };
            let id = val.get("id").and_then(Value::as_i64);
            if let Some(err_obj) = val.get("error") {
                let msg = err_obj
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("MCP server error");
                return Err(msg.to_string());
            }
            if id == Some(1) {
                if let Some(res) = val.get("result") {
                    protocol_version = res
                        .get("protocolVersion")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    if let Some(info) = res.get("serverInfo") {
                        server_name = info
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        server_version = info
                            .get("version")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                    }
                }
            } else if id == Some(2) {
                tools = parse_tools_result(&val);
                got_tools = true;
                break;
            }
        }

        drop(stdin);
        if !got_tools && server_name.is_none() && protocol_version.is_none() {
            return Err("MCP server closed stdout without returning JSON-RPC initialize or tools/list response".to_string());
        }

        Ok(McpProbeResultDto {
            ok: true,
            latency_ms: 0,
            server_name,
            server_version,
            protocol_version,
            tools,
            error: None,
            requires_confirmation: false,
        })
    }
    .await;

    let _ = child.kill().await;
    terminate_pid_tree(pid);
    result
}

async fn probe_http(target: &McpProbeTarget) -> Result<McpProbeResultDto, String> {
    let raw_url = target
        .item
        .url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "HTTP/SSE MCP server has no URL configured".to_string())?;

    let ep = parse_http_url(raw_url)?;

    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "work-platform-probe", "version": env!("CARGO_PKG_VERSION") }
        }
    });
    let (status1, hdrs1, body1) = send_json_rpc(&ep, &target.headers, None, &init_req).await?;
    if !status1.is_success() {
        return Err(format!("HTTP {} on MCP initialize", status1.as_u16()));
    }

    let session_id = hdrs1
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut server_name = None;
    let mut server_version = None;
    let mut protocol_version = None;
    for val in parse_json_or_sse_values(&body1) {
        if let Some(res) = val.get("result") {
            protocol_version = res
                .get("protocolVersion")
                .and_then(Value::as_str)
                .map(str::to_string);
            if let Some(info) = res.get("serverInfo") {
                server_name = info.get("name").and_then(Value::as_str).map(str::to_string);
                server_version = info
                    .get("version")
                    .and_then(Value::as_str)
                    .map(str::to_string);
            }
        }
    }

    let list_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/list",
        "params": {}
    });
    let (status2, _hdrs2, body2) =
        send_json_rpc(&ep, &target.headers, session_id.as_deref(), &list_req).await?;
    if !status2.is_success() {
        return Err(format!("HTTP {} on MCP tools/list", status2.as_u16()));
    }

    let mut tools = Vec::new();
    for val in parse_json_or_sse_values(&body2) {
        if let Some(err_obj) = val.get("error") {
            let msg = err_obj
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("MCP tools/list error");
            return Err(msg.to_string());
        }
        let parsed = parse_tools_result(&val);
        if !parsed.is_empty() {
            tools = parsed;
            break;
        }
    }

    Ok(McpProbeResultDto {
        ok: true,
        latency_ms: 0,
        server_name,
        server_version,
        protocol_version,
        tools,
        error: None,
        requires_confirmation: false,
    })
}

fn parse_tools_result(val: &Value) -> Vec<McpToolInfoDto> {
    val.get("result")
        .and_then(|r| r.get("tools"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let name = item.get("name").and_then(Value::as_str)?.trim().to_string();
                    if name.is_empty() {
                        return None;
                    }
                    let description = item
                        .get("description")
                        .and_then(Value::as_str)
                        .map(|s| s.trim().chars().take(160).collect());
                    Some(McpToolInfoDto { name, description })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_json_or_sse_values(body: &[u8]) -> Vec<Value> {
    let text = String::from_utf8_lossy(body);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return vec![val];
    }
    let mut out = Vec::new();
    for line in trimmed.lines() {
        let clean = line
            .trim()
            .strip_prefix("data:")
            .unwrap_or(line.trim())
            .trim();
        if clean.starts_with('{') {
            if let Ok(val) = serde_json::from_str::<Value>(clean) {
                out.push(val);
            }
        }
    }
    out
}

struct HttpEndpoint {
    use_tls: bool,
    host: String,
    port: u16,
    host_header: String,
    path_and_query: String,
}

fn parse_http_url(raw: &str) -> Result<HttpEndpoint, String> {
    let trimmed = raw.trim();
    let (use_tls, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("MCP URL must start with http:// or https://".to_string());
    };
    let default_port = if use_tls { 443 } else { 80 };
    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let (host, port) = if let Some(after) = authority.strip_prefix('[') {
        let (ip6, port_part) = after
            .split_once(']')
            .ok_or_else(|| "invalid IPv6 host".to_string())?;
        let port = if let Some(p) = port_part.strip_prefix(':') {
            p.parse::<u16>().map_err(|_| "invalid port".to_string())?
        } else {
            default_port
        };
        (ip6.to_string(), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        let port = p.parse::<u16>().map_err(|_| "invalid port".to_string())?;
        (h.to_string(), port)
    } else {
        (authority.to_string(), default_port)
    };
    Ok(HttpEndpoint {
        use_tls,
        host,
        port,
        host_header: authority.to_string(),
        path_and_query: path_and_query.to_string(),
    })
}

async fn send_json_rpc(
    ep: &HttpEndpoint,
    headers_map: &BTreeMap<String, String>,
    session_id: Option<&str>,
    body: &Value,
) -> Result<(StatusCode, axum::http::HeaderMap, Bytes), String> {
    let tcp = TcpStream::connect((ep.host.as_str(), ep.port))
        .await
        .map_err(|err| format!("TCP connect failed: {err}"))?;
    let payload = serde_json::to_vec(body).map_err(|e| e.to_string())?;
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(&ep.path_and_query)
        .header(header::HOST, &ep.host_header)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header(header::CONNECTION, "close");
    if let Some(sid) = session_id {
        builder = builder.header("mcp-session-id", sid);
    }
    for (k, v) in headers_map {
        builder = builder.header(k.as_str(), v.as_str());
    }
    let req = builder
        .body(Full::new(Bytes::from(payload)))
        .map_err(|err| format!("failed building HTTP request: {err}"))?;

    if ep.use_tls {
        let native = NativeTlsConnector::new().map_err(|err| format!("TLS error: {err}"))?;
        let connector = TlsConnector::from(native);
        let tls = connector
            .connect(&ep.host, tcp)
            .await
            .map_err(|err| format!("TLS handshake failed: {err}"))?;
        exec_http(tls, req).await
    } else {
        exec_http(tcp, req).await
    }
}

async fn exec_http<S>(
    stream: S,
    req: Request<Full<Bytes>>,
) -> Result<(StatusCode, axum::http::HeaderMap, Bytes), String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let io = TokioIo::new(stream);
    let (mut sender, conn) = http1::handshake(io)
        .await
        .map_err(|err| format!("HTTP handshake failed: {err}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let resp = sender
        .send_request(req)
        .await
        .map_err(|err| format!("HTTP request failed: {err}"))?;
    let status = resp.status();
    let hdrs = resp.headers().clone();
    let body = Limited::new(resp.into_body(), MAX_HTTP_BYTES)
        .collect()
        .await
        .map_err(|err| format!("failed reading HTTP response: {err}"))?;
    Ok((status, hdrs, body.to_bytes()))
}
