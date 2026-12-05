use std::collections::HashMap;
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tokio::sync::mpsc;
use tokio_stream::Stream;
use uuid::Uuid;
use wp_core::dto::common::HubEvent;
use wp_core::dto::mcp::{
    mcp_tools_schema, CaptureIdeaInput, CaptureIdeaOutput, GetProjectContextInput,
    GetProjectContextOutput, GetWorkflowBriefInput, GetWorkflowBriefOutput, HandoffUpdateInput,
    HandoffUpdateOutput, RecordVerificationInput, SearchMemoryInput, SearchMemoryOutput,
    WorkflowDispatchSubagentInput, WorkflowGetForProjectInput, WorkflowGetForProjectOutput,
    WorkflowGetInput, WorkflowGetOutput, WorkflowListInput, WorkflowListOutput,
    WorkflowVerifyInput,
};
use wp_core::dto::progress::CommitVerificationDto;
use wp_core::dto::workflows::{
    DispatchWorkflowSubagentRequest, DispatchWorkflowSubagentResponse, WorkflowDiscoveredClientDto,
    WorkflowVerifyResponse,
};

use crate::client_discovery;
use crate::error::{ApiError, AppJson};
use crate::state::AppState;
use crate::workflow_runtime;

const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";

// --- Shared MCP Tool Executors (used by /api/v1/internal/mcp/*, /mcp, /sse, /api/v1/handoffs) ---

pub async fn exec_capture_idea(
    state: &AppState,
    input: CaptureIdeaInput,
) -> Result<CaptureIdeaOutput, ApiError> {
    let title = input.title.clone();
    let out = state.run_core(move |core| core.capture_idea(input)).await?;
    state.emit_event(HubEvent::IdeaCreated {
        idea_id: out.idea_id.clone(),
        title,
        source: "mcp".to_string(),
    });
    Ok(out)
}

pub async fn exec_get_project_context(
    state: &AppState,
    input: GetProjectContextInput,
) -> Result<GetProjectContextOutput, ApiError> {
    state
        .run_core(move |core| core.get_project_context(input))
        .await
}

pub async fn exec_handoff_update(
    state: &AppState,
    input: HandoffUpdateInput,
) -> Result<HandoffUpdateOutput, ApiError> {
    let (project_id, client_source, client_label, out) = state
        .run_core(move |core| {
            let project = core.resolve_project(&input.project_slug_or_path)?;
            let (client_source, parsed_label) =
                wp_core::handoffs::parse_handoff_client_source(&input.client_source)?;
            let client_label = if parsed_label == client_source.as_str() {
                None
            } else {
                Some(parsed_label)
            };
            let out = core.handoff_update(input)?;
            Ok((project.id, client_source, client_label, out))
        })
        .await?;

    state.emit_event(HubEvent::HandoffCreated {
        handoff_id: out.handoff_id.clone(),
        project_id,
        client_source,
        client_label,
    });
    if !out.synced_targets.is_empty() {
        state.emit_event(HubEvent::SyncCompleted {
            synced_targets: out.synced_targets.clone(),
            drift_count: 0,
        });
    }
    Ok(out)
}

pub async fn exec_search_memory(
    state: &AppState,
    input: SearchMemoryInput,
) -> Result<SearchMemoryOutput, ApiError> {
    state.run_core(move |core| core.search_memory(input)).await
}

pub async fn exec_get_workflow_brief(
    state: &AppState,
    input: GetWorkflowBriefInput,
) -> Result<GetWorkflowBriefOutput, ApiError> {
    state
        .run_core(move |core| core.get_workflow_brief(input))
        .await
}

pub async fn exec_workflow_list(
    state: &AppState,
    input: WorkflowListInput,
) -> Result<WorkflowListOutput, ApiError> {
    state
        .run_core(move |core| core.mcp_workflow_list(input))
        .await
}

pub async fn exec_workflow_get(
    state: &AppState,
    input: WorkflowGetInput,
) -> Result<WorkflowGetOutput, ApiError> {
    state
        .run_core(move |core| core.mcp_workflow_get(input))
        .await
}

pub async fn exec_workflow_get_for_project(
    state: &AppState,
    input: WorkflowGetForProjectInput,
) -> Result<WorkflowGetForProjectOutput, ApiError> {
    state
        .run_core(move |core| core.mcp_workflow_get_for_project(input))
        .await
}

pub async fn exec_workflow_discover_clients(
    state: &AppState,
) -> Result<Vec<WorkflowDiscoveredClientDto>, ApiError> {
    client_discovery::discover_workflow_clients(state).await
}

pub async fn exec_workflow_verify(
    state: &AppState,
    input: WorkflowVerifyInput,
) -> Result<WorkflowVerifyResponse, ApiError> {
    workflow_runtime::verify_workflow(state, &input.workflow_id).await
}

pub async fn exec_workflow_dispatch_subagent(
    state: &AppState,
    input: WorkflowDispatchSubagentInput,
) -> Result<DispatchWorkflowSubagentResponse, ApiError> {
    let wf_id = input.workflow_id.clone();
    workflow_runtime::dispatch_workflow_subagent(
        state,
        &wf_id,
        DispatchWorkflowSubagentRequest {
            subagent_id: input.subagent_id,
            subagent_name: input.subagent_name,
            task_prompt: input.task_prompt,
            working_dir: input.working_dir,
            mode: input.mode,
            timeout_sec: input.timeout_sec,
        },
    )
    .await
}

pub async fn exec_record_verification(
    state: &AppState,
    input: RecordVerificationInput,
) -> Result<CommitVerificationDto, ApiError> {
    let (item, proj) = state
        .run_core(move |core| {
            let item = core.mcp_record_verification(input)?;
            let proj = core.resolve_project(&item.project_id)?;
            Ok((item, proj))
        })
        .await?;
    state.emit_event(HubEvent::ProjectUpdated {
        project_id: proj.id,
        slug: proj.slug,
        status: proj.status,
    });
    Ok(item)
}

// --- Internal Bridge Endpoints for wp-mcp ---

pub async fn internal_capture_idea(
    State(state): State<AppState>,
    AppJson(input): AppJson<CaptureIdeaInput>,
) -> Result<Json<CaptureIdeaOutput>, ApiError> {
    Ok(Json(exec_capture_idea(&state, input).await?))
}

pub async fn internal_get_project_context(
    State(state): State<AppState>,
    AppJson(input): AppJson<GetProjectContextInput>,
) -> Result<Json<GetProjectContextOutput>, ApiError> {
    Ok(Json(exec_get_project_context(&state, input).await?))
}

pub async fn internal_handoff_update(
    State(state): State<AppState>,
    AppJson(input): AppJson<HandoffUpdateInput>,
) -> Result<Json<HandoffUpdateOutput>, ApiError> {
    Ok(Json(exec_handoff_update(&state, input).await?))
}

pub async fn internal_search_memory(
    State(state): State<AppState>,
    AppJson(input): AppJson<SearchMemoryInput>,
) -> Result<Json<SearchMemoryOutput>, ApiError> {
    Ok(Json(exec_search_memory(&state, input).await?))
}

pub async fn internal_get_workflow_brief(
    State(state): State<AppState>,
    AppJson(input): AppJson<GetWorkflowBriefInput>,
) -> Result<Json<GetWorkflowBriefOutput>, ApiError> {
    Ok(Json(exec_get_workflow_brief(&state, input).await?))
}

pub async fn internal_workflow_list(
    State(state): State<AppState>,
    AppJson(input): AppJson<WorkflowListInput>,
) -> Result<Json<WorkflowListOutput>, ApiError> {
    Ok(Json(exec_workflow_list(&state, input).await?))
}

pub async fn internal_workflow_get(
    State(state): State<AppState>,
    AppJson(input): AppJson<WorkflowGetInput>,
) -> Result<Json<WorkflowGetOutput>, ApiError> {
    Ok(Json(exec_workflow_get(&state, input).await?))
}

pub async fn internal_workflow_get_for_project(
    State(state): State<AppState>,
    AppJson(input): AppJson<WorkflowGetForProjectInput>,
) -> Result<Json<WorkflowGetForProjectOutput>, ApiError> {
    Ok(Json(exec_workflow_get_for_project(&state, input).await?))
}

pub async fn internal_workflow_discover_clients(
    State(state): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    let clients = exec_workflow_discover_clients(&state).await?;
    Ok(Json(json!({ "clients": clients, "total": clients.len() })))
}

pub async fn internal_workflow_verify(
    State(state): State<AppState>,
    AppJson(input): AppJson<WorkflowVerifyInput>,
) -> Result<Json<WorkflowVerifyResponse>, ApiError> {
    Ok(Json(exec_workflow_verify(&state, input).await?))
}

pub async fn internal_workflow_dispatch_subagent(
    State(state): State<AppState>,
    AppJson(input): AppJson<WorkflowDispatchSubagentInput>,
) -> Result<Json<DispatchWorkflowSubagentResponse>, ApiError> {
    Ok(Json(exec_workflow_dispatch_subagent(&state, input).await?))
}

pub async fn internal_record_verification(
    State(state): State<AppState>,
    AppJson(input): AppJson<RecordVerificationInput>,
) -> Result<Json<CommitVerificationDto>, ApiError> {
    Ok(Json(exec_record_verification(&state, input).await?))
}

// --- Streamable HTTP (/mcp) & Legacy SSE (/sse + /mcp/message) ---

pub async fn mcp_post(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let incoming_session = headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let header_version = headers
        .get("mcp-protocol-version")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let parsed: Value = match serde_json::from_slice(&body) {
        Ok(val) => val,
        Err(err) => {
            let err_resp = jsonrpc_error(Value::Null, -32700, format!("parse error: {err}"));
            return (StatusCode::OK, Json(err_resp)).into_response();
        }
    };

    let mut session_version = header_version.or_else(|| {
        let sid = incoming_session.as_deref()?;
        state
            .mcp_session_versions
            .lock()
            .ok()
            .and_then(|g| g.get(sid).cloned())
    });

    let (response_opt, initialized_version) =
        dispatch_jsonrpc_value(&state, parsed, &mut session_version).await;

    let mut resp = match response_opt {
        Some(val) => (StatusCode::OK, Json(val)).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    };

    if let Some(sid) = incoming_session {
        if let Some(ref ver) = initialized_version {
            store_session_version(&state, &sid, ver);
        }
        if let Ok(hv) = HeaderValue::from_str(&sid) {
            resp.headers_mut().insert("mcp-session-id", hv);
        }
    } else if let Some(ref ver) = initialized_version {
        let sid = Uuid::new_v4().to_string();
        store_session_version(&state, &sid, ver);
        if let Ok(hv) = HeaderValue::from_str(&sid) {
            resp.headers_mut().insert("mcp-session-id", hv);
        }
    }

    resp
}

pub async fn mcp_delete(State(state): State<AppState>, headers: HeaderMap) -> StatusCode {
    if let Some(sid) = headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Ok(mut guard) = state.mcp_session_versions.lock() {
            guard.remove(sid);
        }
    }
    StatusCode::NO_CONTENT
}

fn store_session_version(state: &AppState, session_id: &str, version: &str) {
    if let Ok(mut guard) = state.mcp_session_versions.lock() {
        if guard.len() > 1024 {
            guard.clear();
        }
        guard.insert(session_id.to_string(), version.to_string());
    }
}

pub async fn mcp_get_not_allowed() -> Response {
    let mut resp = StatusCode::METHOD_NOT_ALLOWED.into_response();
    resp.headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static("POST, DELETE"));
    resp
}

#[derive(Debug, Deserialize)]
pub struct SessionIdQuery {
    #[serde(rename = "sessionId")]
    pub session_id: String,
}

struct McpSseStream {
    session_id: String,
    sessions: Arc<Mutex<HashMap<String, mpsc::Sender<String>>>>,
    endpoint_sent: bool,
    rx: mpsc::Receiver<String>,
}

impl Stream for McpSseStream {
    type Item = Result<Event, Infallible>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if !this.endpoint_sent {
            this.endpoint_sent = true;
            let endpoint_url = format!("/mcp/message?sessionId={}", this.session_id);
            return Poll::Ready(Some(Ok(Event::default()
                .event("endpoint")
                .data(endpoint_url))));
        }

        match Pin::new(&mut this.rx).poll_recv(cx) {
            Poll::Ready(Some(msg)) => {
                Poll::Ready(Some(Ok(Event::default().event("message").data(msg))))
            }
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for McpSseStream {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.sessions.lock() {
            guard.remove(&self.session_id);
        }
    }
}

pub async fn mcp_sse(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let session_id = Uuid::new_v4().to_string();
    let (tx, rx) = mpsc::channel(64);
    if let Ok(mut guard) = state.mcp_sse_sessions.lock() {
        guard.insert(session_id.clone(), tx);
    }

    let stream = McpSseStream {
        session_id,
        sessions: Arc::clone(&state.mcp_sse_sessions),
        endpoint_sent: false,
        rx,
    };

    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keep-alive"),
    )
}

pub async fn mcp_sse_message(
    State(state): State<AppState>,
    Query(query): Query<SessionIdQuery>,
    body: Bytes,
) -> Response {
    let sender = {
        let Ok(guard) = state.mcp_sse_sessions.lock() else {
            return ApiError::internal("mcp session lock poisoned").into_response();
        };
        guard.get(&query.session_id).cloned()
    };

    let Some(tx) = sender else {
        return ApiError::not_found(format!("unknown SSE sessionId '{}'", query.session_id))
            .into_response();
    };

    let parsed: Value = match serde_json::from_slice(&body) {
        Ok(val) => val,
        Err(err) => {
            let err_resp = jsonrpc_error(Value::Null, -32700, format!("parse error: {err}"));
            if let Ok(payload) = serde_json::to_string(&err_resp) {
                let _ = tx.send(payload).await;
            }
            return StatusCode::ACCEPTED.into_response();
        }
    };

    let mut session_version = state
        .mcp_session_versions
        .lock()
        .ok()
        .and_then(|g| g.get(&query.session_id).cloned());
    let (response_opt, initialized_version) =
        dispatch_jsonrpc_value(&state, parsed, &mut session_version).await;
    if let Some(ref ver) = initialized_version {
        store_session_version(&state, &query.session_id, ver);
    }
    if let Some(resp_val) = response_opt {
        if let Ok(payload) = serde_json::to_string(&resp_val) {
            if tx.send(payload).await.is_err() {
                if let Ok(mut guard) = state.mcp_sse_sessions.lock() {
                    guard.remove(&query.session_id);
                }
                return ApiError::not_found("SSE session closed").into_response();
            }
        }
    }

    StatusCode::ACCEPTED.into_response()
}

// --- JSON-RPC 2.0 Dispatcher ---

async fn dispatch_jsonrpc_value(
    state: &AppState,
    payload: Value,
    session_version: &mut Option<String>,
) -> (Option<Value>, Option<String>) {
    match payload {
        Value::Array(items) => {
            if items.is_empty() {
                return (
                    Some(jsonrpc_error(
                        Value::Null,
                        -32600,
                        "invalid request: empty batch",
                    )),
                    None,
                );
            }
            let mut responses = Vec::new();
            let mut init_ver = None;
            for item in items {
                let (resp, ver) = dispatch_single_object(state, item, session_version).await;
                if ver.is_some() {
                    init_ver = ver;
                }
                if let Some(r) = resp {
                    responses.push(r);
                }
            }
            if responses.is_empty() {
                (None, init_ver)
            } else {
                (Some(Value::Array(responses)), init_ver)
            }
        }
        other => dispatch_single_object(state, other, session_version).await,
    }
}

async fn dispatch_single_object(
    state: &AppState,
    item: Value,
    session_version: &mut Option<String>,
) -> (Option<Value>, Option<String>) {
    let Some(obj) = item.as_object() else {
        return (
            Some(jsonrpc_error(
                Value::Null,
                -32600,
                "invalid request: expected JSON object",
            )),
            None,
        );
    };

    let id_opt = obj.get("id").cloned();
    let jsonrpc_ok = obj.get("jsonrpc").and_then(Value::as_str) == Some("2.0");
    let method_opt = obj
        .get("method")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let Some(method) = method_opt.filter(|_| jsonrpc_ok) else {
        return (
            Some(jsonrpc_error(
                id_opt.unwrap_or(Value::Null),
                -32600,
                "invalid request: requires jsonrpc \"2.0\" and non-empty string method",
            )),
            None,
        );
    };
    let params = obj.get("params").cloned();

    // Notification (no "id" key present): never emit a response
    let Some(req_id) = id_opt else {
        return (None, None);
    };

    match method {
        "initialize" => {
            let requested = params
                .as_ref()
                .and_then(|p| p.get("protocolVersion"))
                .and_then(Value::as_str);
            let negotiated = negotiate_protocol_version(requested);
            *session_version = Some(negotiated.to_string());
            let result = json!({
                "protocolVersion": negotiated,
                "capabilities": {
                    "tools": {
                        "listChanged": false
                    }
                },
                "serverInfo": {
                    "name": "work-platform",
                    "version": env!("CARGO_PKG_VERSION")
                }
            });
            (
                Some(jsonrpc_result(req_id, result)),
                Some(negotiated.to_string()),
            )
        }
        "ping" => (
            Some(jsonrpc_result(req_id, Value::Object(Map::new()))),
            None,
        ),
        "tools/list" => (
            Some(jsonrpc_result(
                req_id,
                json!({ "tools": mcp_tools_schema() }),
            )),
            None,
        ),
        "tools/call" => {
            let include_structured = session_version.as_deref().is_none_or(|v| v >= "2025-03-26");
            let resp = handle_tools_call(state, req_id, params, include_structured).await;
            (Some(resp), None)
        }
        _ => (
            Some(jsonrpc_error(
                req_id,
                -32601,
                format!("method not found: {method}"),
            )),
            None,
        ),
    }
}

async fn handle_tools_call(
    state: &AppState,
    req_id: Value,
    params: Option<Value>,
    include_structured: bool,
) -> Value {
    let Some(params_obj) = params.as_ref().and_then(Value::as_object) else {
        return jsonrpc_error(req_id, -32602, "invalid params: expected object");
    };
    let Some(tool_name) = params_obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return jsonrpc_error(req_id, -32602, "invalid params: missing tool name");
    };

    let args = match params_obj.get("arguments") {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(v) if v.is_object() => v.clone(),
        Some(_) => {
            return jsonrpc_error(
                req_id,
                -32602,
                "invalid params: arguments must be an object",
            );
        }
    };

    match tool_name {
        "capture_idea" => {
            let input: CaptureIdeaInput = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(err) => return jsonrpc_error(req_id, -32602, format!("invalid params: {err}")),
            };
            match exec_capture_idea(state, input).await {
                Ok(out) => jsonrpc_result(req_id, tool_ok_result(&out, include_structured)),
                Err(err) => jsonrpc_result(req_id, tool_err_result(&err.message)),
            }
        }
        "get_project_context" => {
            let input: GetProjectContextInput = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(err) => return jsonrpc_error(req_id, -32602, format!("invalid params: {err}")),
            };
            match exec_get_project_context(state, input).await {
                Ok(out) => jsonrpc_result(req_id, tool_ok_result(&out, include_structured)),
                Err(err) => jsonrpc_result(req_id, tool_err_result(&err.message)),
            }
        }
        "handoff_update" => {
            let input: HandoffUpdateInput = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(err) => return jsonrpc_error(req_id, -32602, format!("invalid params: {err}")),
            };
            match exec_handoff_update(state, input).await {
                Ok(out) => jsonrpc_result(req_id, tool_ok_result(&out, include_structured)),
                Err(err) => jsonrpc_result(req_id, tool_err_result(&err.message)),
            }
        }
        "search_memory" => {
            let input: SearchMemoryInput = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(err) => return jsonrpc_error(req_id, -32602, format!("invalid params: {err}")),
            };
            match exec_search_memory(state, input).await {
                Ok(out) => jsonrpc_result(req_id, tool_ok_result(&out, include_structured)),
                Err(err) => jsonrpc_result(req_id, tool_err_result(&err.message)),
            }
        }
        "get_workflow_brief" => {
            let input: GetWorkflowBriefInput = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(err) => return jsonrpc_error(req_id, -32602, format!("invalid params: {err}")),
            };
            match exec_get_workflow_brief(state, input).await {
                Ok(out) => jsonrpc_result(req_id, tool_ok_result(&out, include_structured)),
                Err(err) => jsonrpc_result(req_id, tool_err_result(&err.message)),
            }
        }
        "workflow_list" => {
            let input: WorkflowListInput = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(err) => return jsonrpc_error(req_id, -32602, format!("invalid params: {err}")),
            };
            match exec_workflow_list(state, input).await {
                Ok(out) => jsonrpc_result(req_id, tool_ok_result(&out, include_structured)),
                Err(err) => jsonrpc_result(req_id, tool_err_result(&err.message)),
            }
        }
        "workflow_get" => {
            let input: WorkflowGetInput = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(err) => return jsonrpc_error(req_id, -32602, format!("invalid params: {err}")),
            };
            match exec_workflow_get(state, input).await {
                Ok(out) => jsonrpc_result(req_id, tool_ok_result(&out, include_structured)),
                Err(err) => jsonrpc_result(req_id, tool_err_result(&err.message)),
            }
        }
        "workflow_get_for_project" => {
            let input: WorkflowGetForProjectInput = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(err) => return jsonrpc_error(req_id, -32602, format!("invalid params: {err}")),
            };
            match exec_workflow_get_for_project(state, input).await {
                Ok(out) => jsonrpc_result(req_id, tool_ok_result(&out, include_structured)),
                Err(err) => jsonrpc_result(req_id, tool_err_result(&err.message)),
            }
        }
        "workflow_discover_clients" => {
            match exec_workflow_discover_clients(state).await {
                Ok(clients) => {
                    let out = json!({ "clients": clients, "total": clients.len() });
                    jsonrpc_result(req_id, tool_ok_result(&out, include_structured))
                }
                Err(err) => jsonrpc_result(req_id, tool_err_result(&err.message)),
            }
        }
        "workflow_verify" => {
            let input: WorkflowVerifyInput = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(err) => return jsonrpc_error(req_id, -32602, format!("invalid params: {err}")),
            };
            match exec_workflow_verify(state, input).await {
                Ok(out) => jsonrpc_result(req_id, tool_ok_result(&out, include_structured)),
                Err(err) => jsonrpc_result(req_id, tool_err_result(&err.message)),
            }
        }
        "workflow_dispatch_subagent" => {
            let input: WorkflowDispatchSubagentInput = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(err) => return jsonrpc_error(req_id, -32602, format!("invalid params: {err}")),
            };
            match exec_workflow_dispatch_subagent(state, input).await {
                Ok(out) => jsonrpc_result(req_id, tool_ok_result(&out, include_structured)),
                Err(err) => jsonrpc_result(req_id, tool_err_result(&err.message)),
            }
        }
        "project_record_verification" => {
            let input: RecordVerificationInput = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(err) => return jsonrpc_error(req_id, -32602, format!("invalid params: {err}")),
            };
            match exec_record_verification(state, input).await {
                Ok(out) => jsonrpc_result(req_id, tool_ok_result(&out, include_structured)),
                Err(err) => jsonrpc_result(req_id, tool_err_result(&err.message)),
            }
        }
        unknown => jsonrpc_error(req_id, -32602, format!("unknown tool: {unknown}")),
    }
}

fn negotiate_protocol_version(requested: Option<&str>) -> &'static str {
    if let Some(req) = requested {
        for &ver in SUPPORTED_PROTOCOL_VERSIONS {
            if req == ver {
                return ver;
            }
        }
    }
    DEFAULT_PROTOCOL_VERSION
}

fn tool_ok_result<T: Serialize>(output: &T, include_structured: bool) -> Value {
    let text = serde_json::to_string(output).unwrap_or_else(|_| "{}".to_string());
    if include_structured {
        let structured = serde_json::to_value(output).unwrap_or(Value::Null);
        json!({
            "content": [{ "type": "text", "text": text }],
            "structuredContent": structured,
            "isError": false
        })
    } else {
        json!({
            "content": [{ "type": "text", "text": text }],
            "isError": false
        })
    }
}

fn tool_err_result(message: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true
    })
}

fn jsonrpc_result(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn jsonrpc_error(id: Value, code: i32, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into()
        }
    })
}
