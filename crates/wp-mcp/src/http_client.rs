use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_millis(400);
const IO_READ_TIMEOUT: Duration = Duration::from_secs(10);
const IO_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportError(pub String);

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedHttpUrl {
    host: String,
    port: u16,
    base_path: String,
    host_header: String,
}

fn parse_http_url(raw: &str) -> Result<ParsedHttpUrl, TransportError> {
    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix("http://").ok_or_else(|| {
        TransportError(format!(
            "unsupported hub URL '{trimmed}': only plain http:// is supported"
        ))
    })?;

    let (authority, path_part) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return Err(TransportError(format!(
            "invalid hub URL '{trimmed}': missing host"
        )));
    }

    let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
        let end_bracket = after_bracket.find(']').ok_or_else(|| {
            TransportError(format!(
                "invalid hub URL '{trimmed}': unclosed IPv6 bracket"
            ))
        })?;
        let ipv6_host = &after_bracket[..end_bracket];
        let remainder = &after_bracket[end_bracket + 1..];
        let port = if remainder.is_empty() {
            80
        } else if let Some(port_str) = remainder.strip_prefix(':') {
            port_str
                .parse::<u16>()
                .map_err(|_| TransportError(format!("invalid hub URL '{trimmed}': invalid port")))?
        } else {
            return Err(TransportError(format!(
                "invalid hub URL '{trimmed}': invalid authority"
            )));
        };
        (format!("[{ipv6_host}]"), port)
    } else if let Some(colon) = authority.rfind(':') {
        let h = &authority[..colon];
        let p_str = &authority[colon + 1..];
        if h.is_empty() || p_str.is_empty() {
            return Err(TransportError(format!(
                "invalid hub URL '{trimmed}': invalid host:port"
            )));
        }
        let port = p_str
            .parse::<u16>()
            .map_err(|_| TransportError(format!("invalid hub URL '{trimmed}': invalid port")))?;
        (h.to_string(), port)
    } else {
        (authority.to_string(), 80)
    };

    let host_bare = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(&host)
        .to_string();

    let host_header = if port == 80 {
        host.clone()
    } else {
        format!("{host}:{port}")
    };

    let base_path = path_part.trim_end_matches('/').to_string();

    Ok(ParsedHttpUrl {
        host: host_bare,
        port,
        base_path,
        host_header,
    })
}

pub fn post_json(
    hub_url: &str,
    endpoint_path: &str,
    body: &[u8],
) -> Result<HttpResponse, TransportError> {
    post_json_with_timeout(hub_url, endpoint_path, body, IO_READ_TIMEOUT)
}

pub fn post_json_with_timeout(
    hub_url: &str,
    endpoint_path: &str,
    body: &[u8],
    read_timeout: Duration,
) -> Result<HttpResponse, TransportError> {
    let parsed = parse_http_url(hub_url)?;
    let full_path = if endpoint_path.starts_with('/') {
        format!("{}{}", parsed.base_path, endpoint_path)
    } else {
        format!("{}/{}", parsed.base_path, endpoint_path)
    };

    let addrs: Vec<SocketAddr> = (parsed.host.as_str(), parsed.port)
        .to_socket_addrs()
        .map_err(|err| TransportError(format!("failed to resolve {}: {}", parsed.host, err)))?
        .collect();
    if addrs.is_empty() {
        return Err(TransportError(format!(
            "no addresses resolved for {}:{}",
            parsed.host, parsed.port
        )));
    }

    let mut stream_opt = None;
    let mut last_err = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            Ok(s) => {
                stream_opt = Some(s);
                break;
            }
            Err(err) => {
                last_err = Some(err);
            }
        }
    }

    let mut stream = stream_opt.ok_or_else(|| {
        TransportError(format!(
            "connect failed: {}",
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "unknown error".to_string())
        ))
    })?;

    stream
        .set_read_timeout(Some(read_timeout))
        .map_err(|err| TransportError(format!("failed to set read timeout: {err}")))?;
    stream
        .set_write_timeout(Some(IO_WRITE_TIMEOUT))
        .map_err(|err| TransportError(format!("failed to set write timeout: {err}")))?;

    let header = format!(
        "POST {full_path} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        parsed.host_header,
        body.len()
    );

    stream
        .write_all(header.as_bytes())
        .and_then(|_| stream.write_all(body))
        .and_then(|_| stream.flush())
        .map_err(|err| TransportError(format!("write failed: {err}")))?;

    read_http_response(&mut stream)
}

fn read_http_response(stream: &mut TcpStream) -> Result<HttpResponse, TransportError> {
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];

    let header_end = loop {
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() >= MAX_HEADER_BYTES {
            return Err(TransportError(
                "HTTP response headers too large".to_string(),
            ));
        }
        let n = stream
            .read(&mut chunk)
            .map_err(|err| TransportError(format!("read failed: {err}")))?;
        if n == 0 {
            return Err(TransportError(
                "unexpected EOF before HTTP response headers".to_string(),
            ));
        }
        buf.extend_from_slice(&chunk[..n]);
    };

    let header_bytes = &buf[..header_end];
    let header_str = std::str::from_utf8(header_bytes)
        .map_err(|err| TransportError(format!("invalid UTF-8 in HTTP headers: {err}")))?;
    let mut lines = header_str.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| TransportError("missing HTTP status line".to_string()))?;
    let status = parse_status_code(status_line)?;

    let mut content_length: Option<usize> = None;
    let mut is_chunked = false;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let lname = name.trim().to_ascii_lowercase();
            let lval = value.trim();
            if lname == "content-length" {
                if let Ok(len) = lval.parse::<usize>() {
                    content_length = Some(len);
                }
            } else if lname == "transfer-encoding" && lval.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            }
        }
    }

    let mut remaining = buf[(header_end + 4)..].to_vec();

    if is_chunked {
        while !has_chunked_terminator(&remaining) {
            if remaining.len() >= MAX_BODY_BYTES {
                return Err(TransportError("chunked body exceeded max size".to_string()));
            }
            let n = stream
                .read(&mut chunk)
                .map_err(|err| TransportError(format!("read failed: {err}")))?;
            if n == 0 {
                break;
            }
            remaining.extend_from_slice(&chunk[..n]);
        }
        let decoded = decode_chunked_body(&remaining)?;
        return Ok(HttpResponse {
            status,
            body: decoded,
        });
    }

    if let Some(len) = content_length {
        if len > MAX_BODY_BYTES {
            return Err(TransportError(
                "response Content-Length exceeded max size".to_string(),
            ));
        }
        while remaining.len() < len {
            let n = stream
                .read(&mut chunk)
                .map_err(|err| TransportError(format!("read failed: {err}")))?;
            if n == 0 {
                return Err(TransportError(
                    "unexpected EOF reading Content-Length body".to_string(),
                ));
            }
            remaining.extend_from_slice(&chunk[..n]);
        }
        remaining.truncate(len);
        return Ok(HttpResponse {
            status,
            body: remaining,
        });
    }

    // Fallback: read until EOF
    loop {
        if remaining.len() >= MAX_BODY_BYTES {
            return Err(TransportError(
                "response body exceeded max size".to_string(),
            ));
        }
        let n = stream
            .read(&mut chunk)
            .map_err(|err| TransportError(format!("read failed: {err}")))?;
        if n == 0 {
            break;
        }
        remaining.extend_from_slice(&chunk[..n]);
    }

    Ok(HttpResponse {
        status,
        body: remaining,
    })
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_status_code(status_line: &str) -> Result<u16, TransportError> {
    let mut parts = status_line.split_whitespace();
    let proto = parts
        .next()
        .ok_or_else(|| TransportError("empty HTTP status line".to_string()))?;
    if !proto.starts_with("HTTP/1.") {
        return Err(TransportError(format!(
            "unexpected HTTP protocol '{proto}'"
        )));
    }
    let code_str = parts
        .next()
        .ok_or_else(|| TransportError("missing HTTP status code".to_string()))?;
    code_str
        .parse::<u16>()
        .map_err(|_| TransportError(format!("invalid HTTP status code '{code_str}'")))
}

fn has_chunked_terminator(buf: &[u8]) -> bool {
    buf.windows(5).any(|w| w == b"0\r\n\r\n")
}

fn decode_chunked_body(raw: &[u8]) -> Result<Vec<u8>, TransportError> {
    let mut out = Vec::new();
    let mut pos = 0usize;

    loop {
        let rel_crlf = raw[pos..]
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| TransportError("malformed chunked size line".to_string()))?;
        let line = std::str::from_utf8(&raw[pos..pos + rel_crlf])
            .map_err(|err| TransportError(format!("invalid UTF-8 in chunk size: {err}")))?;
        let hex_len = line.split(';').next().unwrap_or("").trim();
        let chunk_len = usize::from_str_radix(hex_len, 16)
            .map_err(|_| TransportError(format!("invalid chunk size '{hex_len}'")))?;
        pos += rel_crlf + 2;

        if chunk_len == 0 {
            break;
        }
        if pos + chunk_len + 2 > raw.len() {
            return Err(TransportError("truncated chunked body".to_string()));
        }
        out.extend_from_slice(&raw[pos..pos + chunk_len]);
        if &raw[pos + chunk_len..pos + chunk_len + 2] != b"\r\n" {
            return Err(TransportError(
                "missing CRLF after chunk payload".to_string(),
            ));
        }
        pos += chunk_len + 2;
    }

    Ok(out)
}
