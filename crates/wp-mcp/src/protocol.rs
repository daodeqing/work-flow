use serde_json::{json, Map, Value};
use wp_core::dto::mcp::{
    mcp_tools_schema, CaptureIdeaInput, GetProjectContextInput, GetWorkflowBriefInput,
    HandoffUpdateInput, RecordVerificationInput, SearchMemoryInput, WorkflowDispatchSubagentInput,
    WorkflowGetForProjectInput, WorkflowGetInput, WorkflowListInput, WorkflowVerifyInput,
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

        let Some(method) = method_opt.filter(|_| jsonrpc_ok) else {
            return Some(jsonrpc_error(
                id_opt.unwrap_or(Value::Null),
                -32600,
                "invalid request: requires jsonrpc \"2.0\" and non-empty string method",
            ));
        };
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
            "workflow_list" => match serde_json::from_value::<WorkflowListInput>(args) {
                Ok(input) => self.bridge.execute_workflow_list(input),
                Err(err) => {
                    return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                }
            },
            "workflow_get" => match serde_json::from_value::<WorkflowGetInput>(args) {
                Ok(input) => self.bridge.execute_workflow_get(input),
                Err(err) => {
                    return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                }
            },
            "workflow_get_for_project" => {
                match serde_json::from_value::<WorkflowGetForProjectInput>(args) {
                    Ok(input) => self.bridge.execute_workflow_get_for_project(input),
                    Err(err) => {
                        return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                    }
                }
            }
            "workflow_discover_clients" => self.bridge.execute_workflow_discover_clients(),
            "workflow_verify" => match serde_json::from_value::<WorkflowVerifyInput>(args) {
                Ok(input) => self.bridge.execute_workflow_verify(input),
                Err(err) => {
                    return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                }
            },
            "workflow_dispatch_subagent" => {
                match serde_json::from_value::<WorkflowDispatchSubagentInput>(args) {
                    Ok(input) => self.bridge.execute_workflow_dispatch_subagent(input),
                    Err(err) => {
                        return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                    }
                }
            }
            "wf_skill" => match serde_json::from_value::<wp_core::dto::mcp::WfSkillInput>(args) {
                Ok(input) => self.bridge.execute_wf_skill(input),
                Err(err) => {
                    return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                }
            },
            "wf_context" => {
                match serde_json::from_value::<wp_core::dto::mcp::WfContextInput>(args) {
                    Ok(input) => self.bridge.execute_wf_context(input),
                    Err(err) => {
                        return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                    }
                }
            }
            "wf_record" => match serde_json::from_value::<wp_core::dto::mcp::WfRecordInput>(args) {
                Ok(input) => self.bridge.execute_wf_record(input),
                Err(err) => {
                    return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                }
            },
            "wf_workflow" => {
                match serde_json::from_value::<wp_core::dto::mcp::WfWorkflowInput>(args) {
                    Ok(input) => self.bridge.execute_wf_workflow(input),
                    Err(err) => {
                        return jsonrpc_error(req_id, -32602, format!("invalid params: {err}"));
                    }
                }
            }
            "project_record_verification" => {
                match serde_json::from_value::<RecordVerificationInput>(args) {
                    Ok(input) => self.bridge.execute_record_verification(input),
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
