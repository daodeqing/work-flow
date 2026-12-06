use std::collections::HashMap;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::{BodyExt, Full, Limited};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use native_tls::TlsConnector as NativeTlsConnector;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::net::TcpStream;
use tokio_native_tls::TlsConnector;
use wp_core::config::validate_relay_url;
use wp_core::dto::relay::TestDecisionsResponse;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(4);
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

    pub async fn test_connection(
        &self,
        api_url: &str,
        model: &str,
        api_key: &str,
    ) -> TestDecisionsResponse {
        let started = Instant::now();
        let mut questions = Map::new();
        questions.insert(
            "ping".to_string(),
            serde_json::json!({
                "type": "noul",
                "instructions": "Is the statement '1 + 1 = 2' mathematically true?"
            }),
        );
        match self
            .post_decisions(api_url, model, api_key, "1 + 1 = 2", questions)
            .await
        {
            Ok(resp) => {
                let score = resp.answers.get("ping").and_then(|a| a.noul);
                TestDecisionsResponse {
                    ok: true,
                    endpoint: api_url.to_string(),
                    model: model.to_string(),
                    latency_ms: started.elapsed().as_millis() as u64,
                    noul_score: score,
                    error: None,
                }
            }
            Err(err) => TestDecisionsResponse {
                ok: false,
                endpoint: api_url.to_string(),
                model: model.to_string(),
                latency_ms: started.elapsed().as_millis() as u64,
                noul_score: None,
                error: Some(err),
            },
        }
    }

    /// Evaluates candidate skills via a single batched `noul` request.
    /// `candidates` entries: `(slug, name, description)`.
    /// Returns `(slug, probability, confidence)` sorted descending by probability.
    pub async fn rank_skills(
        &self,
        api_url: &str,
        model: &str,
        api_key: &str,
        sanitized_task: &str,
        candidates: &[(String, String, String)],
    ) -> Result<Vec<(String, f64, f64)>, String> {
        if candidates.is_empty() || sanitized_task.trim().is_empty() {
            return Ok(Vec::new());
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

        let resp = self
            .post_decisions(api_url, model, api_key, sanitized_task, questions)
            .await?;

        let mut out = Vec::new();
        for (qkey, slug) in key_to_slug {
            if let Some(ans) = resp.answers.get(&qkey) {
                let prob = ans.noul.unwrap_or(0.0).clamp(0.0, 1.0);
                let conf = ans.confidence.unwrap_or(prob).clamp(0.0, 1.0);
                out.push((slug, prob, conf));
            }
        }
        out.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        Ok(out)
    }

    /// Selects the most relevant project for an idea via `choice`.
    /// `projects` entries: `(id, name, summary)`.
    /// Returns `Some((project_id, score))` when a real project wins with confidence >= 0.65.
    pub async fn choose_project_for_idea(
        &self,
        api_url: &str,
        model: &str,
        api_key: &str,
        sanitized_idea: &str,
        projects: &[(String, String, String)],
    ) -> Result<Option<(String, f64)>, String> {
        if projects.is_empty() || sanitized_idea.trim().is_empty() {
            return Ok(None);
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

        let resp = self
            .post_decisions(api_url, model, api_key, sanitized_idea, questions)
            .await?;

        let Some(ans) = resp.answers.get("project") else {
            return Ok(None);
        };
        let Some(ref winner) = ans.choice else {
            return Ok(None);
        };
        if winner == "__none__" {
            return Ok(None);
        }
        let prob = ans
            .probabilities
            .get(winner)
            .copied()
            .or(ans.confidence)
            .unwrap_or(0.0);
        if prob >= 0.50 {
            Ok(Some((winner.clone(), prob)))
        } else {
            Ok(None)
        }
    }

    /// Recommends a workflow template and lead AI client for a given task via `choice`.
    /// `workflows` entries: `(id, name, description, planner_client)`.
    pub async fn route_workflow(
        &self,
        api_url: &str,
        model: &str,
        api_key: &str,
        sanitized_task: &str,
        workflows: &[(String, String, String, String)],
        clients: &[String],
    ) -> Result<(Option<String>, Option<String>, f64), String> {
        if sanitized_task.trim().is_empty() || (workflows.is_empty() && clients.len() < 2) {
            return Ok((None, clients.first().cloned(), 0.0));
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

        let resp = self
            .post_decisions(api_url, model, api_key, sanitized_task, questions)
            .await?;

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
        Ok((wf_id, rec_client, confidence))
    }

    async fn post_decisions(
        &self,
        api_url: &str,
        model: &str,
        api_key: &str,
        input: &str,
        questions: Map<String, Value>,
    ) -> Result<DecisionsApiResponse, String> {
        let trimmed_key = api_key.trim();
        if trimmed_key.is_empty() {
            return Err("decisions API key is empty".to_string());
        }
        let endpoint = parse_decisions_endpoint(api_url)?;
        let req_body = DecisionsApiRequest {
            model: if model.trim().is_empty() {
                "gemini-decision-1"
            } else {
                model.trim()
            },
            input,
            questions,
        };
        let payload = serde_json::to_vec(&req_body)
            .map_err(|err| format!("failed to serialize decisions request: {err}"))?;

        let (status, body) = tokio::time::timeout(
            REQUEST_TIMEOUT,
            send_post_json(&endpoint, trimmed_key, Bytes::from(payload)),
        )
        .await
        .map_err(|_| "decisions API request timed out".to_string())??;

        if !status.is_success() {
            let excerpt = String::from_utf8_lossy(&body)
                .trim()
                .chars()
                .take(240)
                .collect::<String>();
            return Err(format!(
                "decisions API returned HTTP {}: {}",
                status.as_u16(),
                excerpt
            ));
        }

        serde_json::from_slice::<DecisionsApiResponse>(&body)
            .map_err(|err| format!("invalid decisions API JSON response: {err}"))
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
) -> Result<(StatusCode, Bytes), String> {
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
) -> Result<(StatusCode, Bytes), String>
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
    let collected = Limited::new(resp.into_body(), MAX_RESPONSE_BYTES)
        .collect()
        .await
        .map_err(|err| format!("failed to read decisions response body: {err}"))?;

    Ok((status, collected.to_bytes()))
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
