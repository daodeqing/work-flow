use serde_json::{json, Map, Value};
use wp_core::dto::mcp::{
    CaptureIdeaInput, GetProjectContextInput, GetWorkflowBriefInput, HandoffUpdateInput,
    PipelineGetContractInput, PipelineGetRoutingInput, PipelineRecordDecisionInput,
    PipelineSubmitEvidenceInput, PipelineSubmitReviewInput, SearchMemoryInput,
};

use crate::bridge::{format_tool_outcome, McpBridge};

const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";

pub struct McpServer {
    bridge: McpBridge,
    negotiated_version: Option<String>,
}

impl McpServer {
    pub fn new(bridge: McpBridge) -> Self {
        Self {
            bridge,
            negotiated_version: None,
        }
    }

    pub fn handle_line(&mut self, line: &str) -> Option<Value> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return None;
        }
        let parsed: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                return Some(jsonrpc_error(
                    Value::Null,
                    -32700,
                    format!("parse error: {err}"),
                ));
            }
        };
        self.handle_value(parsed)
    }

    pub fn handle_value(&mut self, payload: Value) -> Option<Value> {
        match payload {
            Value::Array(items) => {
                if items.is_empty() {
                    return Some(jsonrpc_error(
                        Value::Null,
                        -32600,
                        "invalid request: empty batch",
                    ));
                }
                let mut responses = Vec::new();
                for item in items {
                    if let Some(resp) = self.handle_single(item) {
                        responses.push(resp);
                    }
                }
                if responses.is_empty() {
                    None
                } else {
                    Some(Value::Array(responses))
                }
            }
            other => self.handle_single(other),
        }
    }

    fn handle_single(&mut self, item: Value) -> Option<Value> {
        let Some(obj) = item.as_object() else {
            return Some(jsonrpc_error(
                Value::Null,
                -32600,
                "invalid request: expected JSON object",
            ));
        };

        let id_opt = obj.get("id").cloned();
        let jsonrpc_ok = obj.get("jsonrpc").and_then(Value::as_str) == Some("2.0");
        let method_opt = obj
            .get("method")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if !jsonrpc_ok || method_opt.is_none() {
            return Some(jsonrpc_error(
                id_opt.unwrap_or(Value::Null),
                -32600,
                "invalid request: requires jsonrpc \"2.0\" and non-empty string method",
            ));
        }

        let method = method_opt.unwrap();
        let params = obj.get("params").cloned();

        // Notification (no "id" key present): never emit a response
        let req_id = id_opt?;

        match method {
            "initialize" => {
                let requested = params
                    .as_ref()
                    .and_then(|p| p.get("protocolVersion"))
                    .and_then(Value::as_str);
                let negotiated = negotiate_protocol_version(requested);
                self.negotiated_version = Some(negotiated.to_string());
                Some(jsonrpc_result(
                    req_id,
                    json!({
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
                    }),
                ))
            }
            "ping" => Some(jsonrpc_result(req_id, Value::Object(Map::new()))),
            "tools/list" => Some(jsonrpc_result(
                req_id,
                json!({ "tools": mcp_tools_schema() }),
            )),
            "tools/call" => Some(self.handle_tools_call(req_id, params)),
            _ => Some(jsonrpc_error(
                req_id,
                -32601,
                format!("method not found: {method}"),
            )),
        }
    }

    fn handle_tools_call(&mut self, req_id: Value, params: Option<Value>) -> Value {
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

        let include_structured = self
            .negotiated_version
            .as_deref()
            .is_none_or(|v| v >= "2025-03-26");

        let outcome = match tool_name {
            "capture_idea" => match serde_json::from_value::<CaptureIdeaInput>(args) {
                Ok(input) => self.bridge.execute_capture_idea(input),
                Err(err) => {
                    return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                }
            },
            "get_project_context" => match serde_json::from_value::<GetProjectContextInput>(args) {
                Ok(input) => self.bridge.execute_get_project_context(input),
                Err(err) => {
                    return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                }
            },
            "handoff_update" => match serde_json::from_value::<HandoffUpdateInput>(args) {
                Ok(input) => self.bridge.execute_handoff_update(input),
                Err(err) => {
                    return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                }
            },
            "search_memory" => match serde_json::from_value::<SearchMemoryInput>(args) {
                Ok(input) => self.bridge.execute_search_memory(input),
                Err(err) => {
                    return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                }
            },
            "get_workflow_brief" => match serde_json::from_value::<GetWorkflowBriefInput>(args) {
                Ok(input) => self.bridge.execute_get_workflow_brief(input),
                Err(err) => {
                    return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                }
            },
            "pipeline_get_routing" => match serde_json::from_value::<PipelineGetRoutingInput>(args)
            {
                Ok(input) => self.bridge.execute_pipeline_get_routing(input),
                Err(err) => {
                    return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                }
            },
            "pipeline_get_contract" => {
                match serde_json::from_value::<PipelineGetContractInput>(args) {
                    Ok(input) => self.bridge.execute_pipeline_get_contract(input),
                    Err(err) => {
                        return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                    }
                }
            }
            "pipeline_submit_evidence" => {
                match serde_json::from_value::<PipelineSubmitEvidenceInput>(args) {
                    Ok(input) => self.bridge.execute_pipeline_submit_evidence(input),
                    Err(err) => {
                        return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                    }
                }
            }
            "pipeline_submit_review" => {
                match serde_json::from_value::<PipelineSubmitReviewInput>(args) {
                    Ok(input) => self.bridge.execute_pipeline_submit_review(input),
                    Err(err) => {
                        return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                    }
                }
            }
            "pipeline_record_decision" => {
                match serde_json::from_value::<PipelineRecordDecisionInput>(args) {
                    Ok(input) => self.bridge.execute_pipeline_record_decision(input),
                    Err(err) => {
                        return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                    }
                }
            }
            unknown => {
                return jsonrpc_error(req_id, -32602, format!("unknown tool: {unknown}"));
            }
        };

        jsonrpc_result(req_id, format_tool_outcome(outcome, include_structured))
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

pub fn mcp_tools_schema() -> Vec<Value> {
    vec![
        json!({
            "name": "capture_idea",
            "description": "Capture a new idea into the Work Platform Idea Inbox.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["title"],
                "properties": {
                    "title": { "type": "string", "minLength": 1, "maxLength": 200 },
                    "body": { "type": "string" },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "project_hint": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "get_project_context",
            "description": "Fetch active STATUS.md, recent handoffs, uncommitted git warning, and context budget for a project.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["project_slug_or_path"],
                "properties": {
                    "project_slug_or_path": { "type": "string", "minLength": 1 }
                }
            }
        }),
        json!({
            "name": "handoff_update",
            "description": "Record a 3-5 line cross-client handoff summary, update STATUS.md, and sync managed blocks.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["project_slug_or_path", "summary_lines", "client_source"],
                "properties": {
                    "project_slug_or_path": { "type": "string", "minLength": 1 },
                    "summary_lines": {
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 3,
                        "maxItems": 5
                    },
                    "next_action": { "type": "string" },
                    "client_source": {
                        "type": "string",
                        "enum": ["antigravity", "codex", "cindy", "t3", "claude", "manual"]
                    },
                    "decision": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "search_memory",
            "description": "Search across project MEMORY.md, DECISIONS.md, indexed sessions, and ideas.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["query"],
                "properties": {
                    "query": { "type": "string", "minLength": 1 },
                    "scope": {
                        "type": "string",
                        "enum": ["all", "memory", "decisions", "sessions", "ideas"],
                        "default": "all"
                    },
                    "project_id": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 }
                }
            }
        }),
        json!({
            "name": "get_workflow_brief",
            "description": "Read-only advisor brief: workflow health score, next steps, pinned experiences, dominant model, and skill hints.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "project_slug_or_path": { "type": "string" },
                    "include_experiences": { "type": "boolean", "default": true },
                    "include_skill_hints": { "type": "boolean", "default": true }
                }
            }
        }),
        json!({
            "name": "pipeline_get_routing",
            "description": "Read model-agnostic pipeline role routing matrix and active pipeline runs.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "project_id": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "pipeline_get_contract",
            "description": "Fetch self-contained slice contract, allowed file globs, design approval, rework checklist, and role profiles.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["slice_id"],
                "properties": {
                    "slice_id": { "type": "string", "minLength": 1 }
                }
            }
        }),
        json!({
            "name": "pipeline_submit_evidence",
            "description": "Submit real execution verification command output (exit_code=0 required) and trigger Layer 1 zero-token preflight gate.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["slice_id", "command", "exit_code", "output_excerpt"],
                "properties": {
                    "slice_id": { "type": "string", "minLength": 1 },
                    "command": { "type": "string", "minLength": 1 },
                    "exit_code": { "type": "integer" },
                    "output_excerpt": { "type": "string" },
                    "implementer_client": { "type": "string" },
                    "implementer_model": { "type": "string" },
                    "implementer_session_id": { "type": "string" },
                    "waive_preflight_reason": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "pipeline_submit_review",
            "description": "Submit structured read-only independent review (anti-self-review + grounding enforced; supports shadow A/B mode).",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["slice_id", "review_kind", "reviewer_client", "reviewer_model", "verdict"],
                "properties": {
                    "slice_id": { "type": "string", "minLength": 1 },
                    "review_kind": { "type": "string", "minLength": 1 },
                    "reviewer_role": { "type": "string" },
                    "reviewer_client": { "type": "string", "minLength": 1 },
                    "reviewer_model": { "type": "string", "minLength": 1 },
                    "reviewer_reasoning": { "type": "string" },
                    "reviewer_session_id": { "type": "string" },
                    "reviewed_commit_sha": { "type": "string" },
                    "is_shadow": { "type": "boolean" },
                    "verdict": { "type": "string", "enum": ["approved", "changes_requested", "audit_recorded"] },
                    "summary": { "type": "string" },
                    "findings": { "type": "array", "items": { "type": "object" } },
                    "raw_report_markdown": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "pipeline_record_decision",
            "description": "Record design_mockup selection, verifier triage verdicts, or final main_verify evidence.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["decision_kind"],
                "properties": {
                    "decision_kind": { "type": "string", "enum": ["design_mockup", "triage", "main_verify"] },
                    "slice_id": { "type": "string" },
                    "review_id": { "type": "string" },
                    "selected_option": { "type": "string" },
                    "decision_note": { "type": "string" },
                    "triage_updates": { "type": "array", "items": { "type": "object" } },
                    "main_verify_command": { "type": "string" },
                    "main_verify_exit_code": { "type": "integer" },
                    "main_verify_excerpt": { "type": "string" },
                    "ui_verified": { "type": "boolean" }
                }
            }
        }),
    ]
}
