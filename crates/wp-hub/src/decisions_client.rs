use std::collections::HashMap;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use http_body_util::{BodyExt, Full, Limited};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use native_tls::TlsConnector as NativeTlsConnector;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::net::TcpStream;
use tokio_native_tls::TlsConnector;
use wp_core::config::validate_relay_url;
use wp_core::decisions_usage::hash_api_key;
use wp_core::dto::relay::{DecisionsCallRecordInput, TestDecisionsResponse};

use crate::state::AppState;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_SKILL_BATCH: usize = 100;
const MAX_CHOICE_OPTIONS: usize = 250;

#[derive(Debug, Clone, Default)]
pub struct DecisionsHttpClient;

#[derive(Debug, Clone)]
struct ParsedEndpoint {
    use_tls: bool,
    host: String,
    port: u16,
    host_header: String,
    request_path: String,
}

#[derive(Debug, Serialize)]
struct DecisionsApiRequest<'a> {
    model: &'a str,
    input: &'a str,
    questions: Map<String, Value>,
}

#[derive(Debug, Deserialize)]
struct DecisionsApiResponse {
    #[serde(default)]
    answers: HashMap<String, DecisionAnswer>,
    #[serde(default, rename = "usageMetadata")]
    usage_metadata: Option<UsageMetadataRaw>,
    #[serde(default)]
    usage: Option<OpenAiUsageRaw>,
}

#[derive(Debug, Deserialize, Default)]
struct UsageMetadataRaw {
    #[serde(default, rename = "promptTokenCount")]
    prompt_token_count: u64,
    #[serde(default, rename = "totalTokenCount")]
    total_token_count: u64,
}

#[derive(Debug, Deserialize, Default)]
struct OpenAiUsageRaw {
    #[serde(default, alias = "total_input_tokens")]
    prompt_tokens: u64,
    #[serde(default)]
    total_tokens: u64,
}

#[derive(Debug, Clone, Default)]
struct UpstreamRateHeaders {
    limit: Option<u64>,
    remaining: Option<u64>,
    reset: Option<String>,
}

pub async fn record_usage(state: &AppState, rec: DecisionsCallRecordInput) {
    let _ = state
        .run_core(move |core| core.record_decisions_usage(rec))
        .await;
}

#[derive(Debug, Deserialize)]
struct DecisionAnswer {
    #[serde(default)]
    noul: Option<f64>,
    #[serde(default)]
    choice: Option<String>,
    #[serde(default)]
    probabilities: HashMap<String, f64>,
    #[serde(default)]
    confidence: Option<f64>,
}

impl DecisionsHttpClient {
    pub fn new() -> Self {
        Self
    }

    pub async fn test_connection_tracked(
        &self,
        api_url: &str,
        model: &str,
        api_key: &str,
    ) -> (TestDecisionsResponse, DecisionsCallRecordInput) {
        let mut questions = Map::new();
        questions.insert(
            "ping".to_string(),
            serde_json::json!({
                "type": "noul",
                "instructions": "Is the statement '1 + 1 = 2' mathematically true?"
            }),
        );
        let (res, rec) = self
            .post_decisions_tracked(
                "test_connection",
                api_url,
                model,
                api_key,
                "1 + 1 = 2",
                questions,
            )
            .await;
        let response = match res {
            Ok(resp) => {
                let score = resp.answers.get("ping").and_then(|a| a.noul);
                TestDecisionsResponse {
                    ok: true,
                    endpoint: api_url.to_string(),
                    model: model.to_string(),
                    latency_ms: rec.latency_ms,
                    noul_score: score,
                    prompt_tokens: (rec.prompt_tokens > 0).then_some(rec.prompt_tokens),
                    total_tokens: (rec.total_tokens > 0).then_some(rec.total_tokens),
                    upstream_limit: rec.upstream_limit,
                    upstream_remaining: rec.upstream_remaining,
                    upstream_reset: rec.upstream_reset.clone(),
                    error: None,
                }
            }
            Err(err) => TestDecisionsResponse {
                ok: false,
                endpoint: api_url.to_string(),
                model: model.to_string(),
                latency_ms: rec.latency_ms,
                noul_score: None,
                prompt_tokens: None,
                total_tokens: None,
                upstream_limit: rec.upstream_limit,
                upstream_remaining: rec.upstream_remaining,
                upstream_reset: rec.upstream_reset.clone(),
                error: Some(err),
            },
        };
        (response, rec)
    }

    pub async fn test_connection(
        &self,
        api_url: &str,
        model: &str,
        api_key: &str,
    ) -> TestDecisionsResponse {
        self.test_connection_tracked(api_url, model, api_key)
            .await
            .0
    }

    /// Evaluates candidate skills via a single batched `noul` request.
    /// `candidates` entries: `(slug, name, description)`.
    /// Returns `(slug, probability, confidence)` sorted descending by probability.
    pub async fn rank_skills_tracked(
        &self,
        api_url: &str,
        model: &str,
        api_key: &str,
        sanitized_task: &str,
        candidates: &[(String, String, String)],
    ) -> (
        Result<Vec<(String, f64, f64)>, String>,
        Option<DecisionsCallRecordInput>,
    ) {
        if candidates.is_empty() || sanitized_task.trim().is_empty() {
            return (Ok(Vec::new()), None);
        }

        let mut questions = Map::new();
        let mut key_to_slug = Vec::new();
        for (idx, (slug, name, desc)) in candidates.iter().take(MAX_SKILL_BATCH).enumerate() {
            let qkey = format!("q_{idx}");
            let clean_desc = truncate_chars(desc.trim(), 300);
            let instructions = format!(
                "Does this developer task specifically require activating the '{name}' ({slug}) skill? Skill purpose: {clean_desc}"
            );
            questions.insert(
                qkey.clone(),
                serde_json::json!({
                    "type": "noul",
                    "instructions": instructions
                }),
            );
            key_to_slug.push((qkey, slug.clone()));
        }

        let (resp_res, rec) = self
            .post_decisions_tracked(
                "skill_match",
                api_url,
                model,
                api_key,
                sanitized_task,
                questions,
            )
            .await;
        let resp = match resp_res {
            Ok(r) => r,
            Err(err) => return (Err(err), Some(rec)),
        };

        let mut out = Vec::new();
        for (qkey, slug) in key_to_slug {
            if let Some(ans) = resp.answers.get(&qkey) {
                let prob = ans.noul.unwrap_or(0.0).clamp(0.0, 1.0);
                let conf = ans.confidence.unwrap_or(prob).clamp(0.0, 1.0);
                out.push((slug, prob, conf));
            }
        }
        out.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        (Ok(out), Some(rec))
    }

    pub async fn rank_skills(
        &self,
        api_url: &str,
        model: &str,
        api_key: &str,
        sanitized_task: &str,
        candidates: &[(String, String, String)],
    ) -> Result<Vec<(String, f64, f64)>, String> {
        self.rank_skills_tracked(api_url, model, api_key, sanitized_task, candidates)
            .await
            .0
    }

    /// Selects the most relevant project for an idea via `choice`.
    /// `projects` entries: `(id, name, summary)`.
    /// Returns `Some((project_id, score))` when a real project wins with confidence >= 0.65.
    pub async fn choose_project_for_idea_tracked(
        &self,
        api_url: &str,
        model: &str,
        api_key: &str,
        sanitized_idea: &str,
        projects: &[(String, String, String)],
    ) -> (
        Result<Option<(String, f64)>, String>,
        Option<DecisionsCallRecordInput>,
    ) {
        if projects.is_empty() || sanitized_idea.trim().is_empty() {
            return (Ok(None), None);
        }

        let mut criteria = Map::new();
        criteria.insert(
            "__none__".to_string(),
            Value::String(
                "General idea or unattached note that does not match any listed project."
                    .to_string(),
            ),
        );
        for (id, name, summary) in projects.iter().take(MAX_CHOICE_OPTIONS) {
            let clean_sum = truncate_chars(summary.trim(), 160);
            let label = if clean_sum.is_empty() {
                name.clone()
            } else {
                format!("{name}: {clean_sum}")
            };
            criteria.insert(id.clone(), Value::String(label));
        }

        let mut questions = Map::new();
        questions.insert(
            "project".to_string(),
            serde_json::json!({
                "type": "choice",
                "instructions": "Which project does this developer idea belong to? Choose __none__ unless there is a clear match.",
                "criteria": criteria
            }),
        );

        let (resp_res, rec) = self
            .post_decisions_tracked(
                "idea_match",
                api_url,
                model,
                api_key,
                sanitized_idea,
                questions,
            )
            .await;
        let resp = match resp_res {
            Ok(r) => r,
            Err(err) => return (Err(err), Some(rec)),
        };

        let Some(ans) = resp.answers.get("project") else {
            return (Ok(None), Some(rec));
        };
        let Some(ref winner) = ans.choice else {
            return (Ok(None), Some(rec));
        };
        if winner == "__none__" {
            return (Ok(None), Some(rec));
        }
        let prob = ans
            .probabilities
            .get(winner)
            .copied()
            .or(ans.confidence)
            .unwrap_or(0.0);
        if prob >= 0.50 {
            (Ok(Some((winner.clone(), prob))), Some(rec))
        } else {
            (Ok(None), Some(rec))
        }
    }

    pub async fn choose_project_for_idea(
        &self,
        api_url: &str,
        model: &str,
        api_key: &str,
        sanitized_idea: &str,
        projects: &[(String, String, String)],
    ) -> Result<Option<(String, f64)>, String> {
        self.choose_project_for_idea_tracked(api_url, model, api_key, sanitized_idea, projects)
            .await
            .0
    }

    /// Recommends a workflow template and lead AI client for a given task via `choice`.
    /// `workflows` entries: `(id, name, description, planner_client)`.
    pub async fn route_workflow_tracked(
        &self,
        api_url: &str,
        model: &str,
        api_key: &str,
        sanitized_task: &str,
        workflows: &[(String, String, String, String)],
        clients: &[String],
    ) -> (
        Result<(Option<String>, Option<String>, f64), String>,
        Option<DecisionsCallRecordInput>,
    ) {
        if sanitized_task.trim().is_empty() || (workflows.is_empty() && clients.len() < 2) {
            return (Ok((None, clients.first().cloned(), 0.0)), None);
        }

        let mut questions = Map::new();
        if !workflows.is_empty() {
            let mut wf_criteria = Map::new();
            wf_criteria.insert(
                "__none__".to_string(),
                Value::String("No specific workflow template matches well.".to_string()),
            );
            for (id, name, desc, planner_client) in workflows.iter().take(MAX_CHOICE_OPTIONS) {
                let clean_desc = truncate_chars(desc.trim(), 160);
                wf_criteria.insert(
                    id.clone(),
                    Value::String(format!("{name} (lead: {planner_client}): {clean_desc}")),
                );
            }
            questions.insert(
                "workflow".to_string(),
                serde_json::json!({
                    "type": "choice",
                    "instructions": "Which workflow template fits this task best?",
                    "criteria": wf_criteria
                }),
            );
        }

        if clients.len() >= 2 {
            let mut client_criteria = Map::new();
            for c in clients.iter().take(MAX_CHOICE_OPTIONS) {
                client_criteria.insert(c.clone(), Value::String(format!("AI coding client '{c}'")));
            }
            questions.insert(
                "client".to_string(),
                serde_json::json!({
                    "type": "choice",
                    "instructions": "Which AI coding client should lead this task?",
                    "criteria": client_criteria
                }),
            );
        }

        let (resp_res, rec) = self
            .post_decisions_tracked(
                "workflow_route",
                api_url,
                model,
                api_key,
                sanitized_task,
                questions,
            )
            .await;
        let resp = match resp_res {
            Ok(r) => r,
            Err(err) => return (Err(err), Some(rec)),
        };

        let mut wf_id = None;
        let mut wf_score = 0.0f64;
        if let Some(ans) = resp.answers.get("workflow") {
            if let Some(ref choice) = ans.choice {
                if choice != "__none__" {
                    wf_id = Some(choice.clone());
                    wf_score = ans
                        .probabilities
                        .get(choice)
                        .copied()
                        .or(ans.confidence)
                        .unwrap_or(0.0);
                }
            }
        }

        let mut rec_client = None;
        let mut client_score = 0.0f64;
        if let Some(ans) = resp.answers.get("client") {
            if let Some(ref choice) = ans.choice {
                rec_client = Some(choice.clone());
                client_score = ans
                    .probabilities
                    .get(choice)
                    .copied()
                    .or(ans.confidence)
                    .unwrap_or(0.0);
            }
        }

        let confidence = wf_score.max(client_score);
        (Ok((wf_id, rec_client, confidence)), Some(rec))
    }

    pub async fn route_workflow(
        &self,
        api_url: &str,
        model: &str,
        api_key: &str,
        sanitized_task: &str,
        workflows: &[(String, String, String, String)],
        clients: &[String],
    ) -> Result<(Option<String>, Option<String>, f64), String> {
        self.route_workflow_tracked(api_url, model, api_key, sanitized_task, workflows, clients)
            .await
            .0
    }

    async fn post_decisions_tracked(
        &self,
        feature: &str,
        api_url: &str,
        model: &str,
        api_key: &str,
        input: &str,
        questions: Map<String, Value>,
    ) -> (
        Result<DecisionsApiResponse, String>,
        DecisionsCallRecordInput,
    ) {
        let started = Instant::now();
        let trimmed_key = api_key.trim();
        let effective_model = if model.trim().is_empty() {
            "gemini-decision-1"
        } else {
            model.trim()
        };
        let base_rec =
            |status_code: u16,
             ok: bool,
             rate_limited: bool,
             prompt_tokens: u64,
             total_tokens: u64,
             headers: UpstreamRateHeaders| DecisionsCallRecordInput {
                key_hash: hash_api_key(trimmed_key),
                feature: feature.to_string(),
                model: effective_model.to_string(),
                endpoint: api_url.trim().to_string(),
                status_code,
                ok,
                rate_limited,
                latency_ms: started.elapsed().as_millis() as u64,
                prompt_tokens,
                total_tokens,
                upstream_limit: headers.limit,
                upstream_remaining: headers.remaining,
                upstream_reset: headers.reset,
            };

        if trimmed_key.is_empty() {
            return (
                Err("decisions API key is empty".to_string()),
                base_rec(0, false, false, 0, 0, UpstreamRateHeaders::default()),
            );
        }
        let endpoint = match parse_decisions_endpoint(api_url) {
            Ok(ep) => ep,
            Err(err) => {
                return (
                    Err(err),
                    base_rec(0, false, false, 0, 0, UpstreamRateHeaders::default()),
                );
            }
        };
        let req_body = DecisionsApiRequest {
            model: effective_model,
            input,
            questions,
        };
        let payload = match serde_json::to_vec(&req_body) {
            Ok(p) => p,
            Err(err) => {
                return (
                    Err(format!("failed to serialize decisions request: {err}")),
                    base_rec(0, false, false, 0, 0, UpstreamRateHeaders::default()),
                );
            }
        };

        let http_res = tokio::time::timeout(
            REQUEST_TIMEOUT,
            send_post_json(&endpoint, trimmed_key, Bytes::from(payload)),
        )
        .await;
        let (status, rate_headers, body) = match http_res {
            Ok(Ok(v)) => v,
            Ok(Err(err)) => {
                return (
                    Err(err),
                    base_rec(0, false, false, 0, 0, UpstreamRateHeaders::default()),
                );
            }
            Err(_) => {
                return (
                    Err("decisions API request timed out".to_string()),
                    base_rec(0, false, false, 0, 0, UpstreamRateHeaders::default()),
                );
            }
        };

        let status_u16 = status.as_u16();
        let rate_limited = status == StatusCode::TOO_MANY_REQUESTS;

        if !status.is_success() {
            let excerpt = String::from_utf8_lossy(&body)
                .trim()
                .chars()
                .take(240)
                .collect::<String>();
            return (
                Err(format!(
                    "decisions API returned HTTP {status_u16}: {excerpt}"
                )),
                base_rec(status_u16, false, rate_limited, 0, 0, rate_headers),
            );
        }

        match serde_json::from_slice::<DecisionsApiResponse>(&body) {
            Ok(parsed) => {
                let (ptok, ttok) = if let Some(ref meta) = parsed.usage_metadata {
                    (
                        meta.prompt_token_count,
                        meta.total_token_count.max(meta.prompt_token_count),
                    )
                } else if let Some(ref u) = parsed.usage {
                    (u.prompt_tokens, u.total_tokens.max(u.prompt_tokens))
                } else {
                    (0, 0)
                };
                (
                    Ok(parsed),
                    base_rec(status_u16, true, rate_limited, ptok, ttok, rate_headers),
                )
            }
            Err(err) => (
                Err(format!("invalid decisions API JSON response: {err}")),
                base_rec(status_u16, false, rate_limited, 0, 0, rate_headers),
            ),
        }
    }
}

fn extract_rate_headers(headers: &HeaderMap) -> UpstreamRateHeaders {
    let parse_u64 = |names: &[&str]| -> Option<u64> {
        for n in names {
            if let Some(val) = headers.get(*n).and_then(|v| v.to_str().ok()) {
                if let Ok(num) = val.trim().parse::<u64>() {
                    return Some(num);
                }
            }
        }
        None
    };
    let parse_str = |names: &[&str]| -> Option<String> {
        for n in names {
            if let Some(val) = headers.get(*n).and_then(|v| v.to_str().ok()) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
        None
    };
    UpstreamRateHeaders {
        limit: parse_u64(&[
            "x-ratelimit-limit-requests",
            "x-ratelimit-limit",
            "ratelimit-limit",
        ]),
        remaining: parse_u64(&[
            "x-ratelimit-remaining-requests",
            "x-ratelimit-remaining",
            "ratelimit-remaining",
        ]),
        reset: parse_str(&[
            "x-ratelimit-reset-requests",
            "x-ratelimit-reset",
            "retry-after",
        ]),
    }
}

fn truncate_chars(raw: &str, max_chars: usize) -> String {
    if raw.chars().count() <= max_chars {
        raw.to_string()
    } else {
        raw.chars().take(max_chars).collect()
    }
}

async fn send_post_json(
    endpoint: &ParsedEndpoint,
    api_key: &str,
    payload: Bytes,
) -> Result<(StatusCode, UpstreamRateHeaders, Bytes), String> {
    let tcp = tokio::time::timeout(
        CONNECT_TIMEOUT,
        TcpStream::connect((endpoint.host.as_str(), endpoint.port)),
    )
    .await
    .map_err(|_| "decisions API TCP connect timed out".to_string())?
    .map_err(|err| format!("decisions API connection failed: {err}"))?;

    let req = Request::builder()
        .method(Method::POST)
        .uri(&endpoint.request_path)
        .header(header::HOST, &endpoint.host_header)
        .header("x-goog-api-key", api_key)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json")
        .header(header::CONNECTION, "close")
        .body(Full::new(payload))
        .map_err(|err| format!("failed to build decisions HTTP request: {err}"))?;

    if endpoint.use_tls {
        let native =
            NativeTlsConnector::new().map_err(|err| format!("decisions TLS init failed: {err}"))?;
        let connector = TlsConnector::from(native);
        let tls_stream = connector
            .connect(&endpoint.host, tcp)
            .await
            .map_err(|err| format!("decisions TLS handshake failed: {err}"))?;
        execute_http1(tls_stream, req).await
    } else {
        execute_http1(tcp, req).await
    }
}

async fn execute_http1<S>(
    stream: S,
    req: Request<Full<Bytes>>,
) -> Result<(StatusCode, UpstreamRateHeaders, Bytes), String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let io = TokioIo::new(stream);
    let (mut sender, conn) = http1::handshake(io)
        .await
        .map_err(|err| format!("decisions HTTP handshake failed: {err}"))?;

    tokio::spawn(async move {
        let _ = conn.await;
    });

    let resp = sender
        .send_request(req)
        .await
        .map_err(|err| format!("decisions HTTP request failed: {err}"))?;

    let status = resp.status();
    let rate_headers = extract_rate_headers(resp.headers());
    let collected = Limited::new(resp.into_body(), MAX_RESPONSE_BYTES)
        .collect()
        .await
        .map_err(|err| format!("failed to read decisions response body: {err}"))?;

    Ok((status, rate_headers, collected.to_bytes()))
}

fn parse_decisions_endpoint(raw_url: &str) -> Result<ParsedEndpoint, String> {
    let normalized = validate_relay_url(raw_url).map_err(|e| e.to_string())?;
    let (use_tls, rest) = if let Some(after) = normalized.strip_prefix("https://") {
        (true, after)
    } else if let Some(after) = normalized.strip_prefix("http://") {
        (false, after)
    } else {
        return Err("decisions_api_url must use http:// or https://".to_string());
    };

    let default_port = if use_tls { 443 } else { 80 };
    let (authority, base_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };

    let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
        let Some((ipv6, port_part)) = after_bracket.split_once(']') else {
            return Err("invalid IPv6 host in decisions_api_url".to_string());
        };
        let port = if let Some(p) = port_part.strip_prefix(':') {
            p.parse::<u16>()
                .map_err(|_| "invalid port in decisions_api_url".to_string())?
        } else {
            default_port
        };
        (ipv6.to_string(), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        let port = p
            .parse::<u16>()
            .map_err(|_| "invalid port in decisions_api_url".to_string())?;
        (h.to_string(), port)
    } else {
        (authority.to_string(), default_port)
    };

    let trimmed_base = base_path.trim_end_matches('/');
    let request_path = if trimmed_base.is_empty() {
        "/v1beta/decisions".to_string()
    } else {
        trimmed_base.to_string()
    };

    Ok(ParsedEndpoint {
        use_tls,
        host,
        port,
        host_header: authority.to_string(),
        request_path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hyper::header::HeaderValue;

    #[test]
    fn extract_rate_headers_reads_standard_and_vendor_headers() {
        let mut hm = HeaderMap::new();
        hm.insert(
            "x-ratelimit-limit-requests",
            HeaderValue::from_static("1000"),
        );
        hm.insert("x-ratelimit-remaining", HeaderValue::from_static("942"));
        hm.insert("retry-after", HeaderValue::from_static("45"));

        let parsed = extract_rate_headers(&hm);
        assert_eq!(parsed.limit, Some(1000));
        assert_eq!(parsed.remaining, Some(942));
        assert_eq!(parsed.reset.as_deref(), Some("45"));
    }

    #[test]
    fn openai_usage_deserializes_total_input_tokens_alias() {
        let raw = r#"{"answers":{},"usage":{"total_input_tokens":123,"total_tokens":123}}"#;
        let parsed: DecisionsApiResponse = serde_json::from_str(raw).unwrap();
        let usage = parsed.usage.unwrap();
        assert_eq!(usage.prompt_tokens, 123);
        assert_eq!(usage.total_tokens, 123);
    }
}
