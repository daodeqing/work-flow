use std::path::PathBuf;

use serde::Serialize;
use serde_json::{json, Value};
use wp_core::dto::mcp::{
    CaptureIdeaInput, GetProjectContextInput, GetWorkflowBriefInput, HandoffUpdateInput,
    RecordVerificationInput, SearchMemoryInput, WorkflowDispatchSubagentInput,
    WorkflowGetForProjectInput, WorkflowGetInput, WorkflowListInput, WorkflowVerifyInput,
};
use wp_core::WpCore;

use crate::http_client;

pub struct McpBridge {
    data_dir: PathBuf,
    hub_url: String,
    lazy_core: Option<WpCore>,
}

pub enum ToolCallOutcome {
    Success(Value),
    ToolError(String),
}

impl McpBridge {
    pub fn new(data_dir: PathBuf, hub_url: String) -> Self {
        Self {
            data_dir,
            hub_url,
            lazy_core: None,
        }
    }

    pub fn data_dir(&self) -> &PathBuf {
        &self.data_dir
    }

    pub fn hub_url(&self) -> &str {
        &self.hub_url
    }

    pub fn execute_capture_idea(&mut self, input: CaptureIdeaInput) -> ToolCallOutcome {
        self.dispatch_tool("capture_idea", input, |core, req| core.capture_idea(req))
    }

    pub fn execute_get_project_context(
        &mut self,
        input: GetProjectContextInput,
    ) -> ToolCallOutcome {
        self.dispatch_tool("get_project_context", input, |core, req| {
            core.get_project_context(req)
        })
    }

    pub fn execute_handoff_update(&mut self, input: HandoffUpdateInput) -> ToolCallOutcome {
        self.dispatch_tool("handoff_update", input, |core, req| {
            core.handoff_update(req)
        })
    }

    pub fn execute_search_memory(&mut self, input: SearchMemoryInput) -> ToolCallOutcome {
        self.dispatch_tool("search_memory", input, |core, req| core.search_memory(req))
    }

    pub fn execute_get_workflow_brief(&mut self, input: GetWorkflowBriefInput) -> ToolCallOutcome {
        self.dispatch_tool("get_workflow_brief", input, |core, req| {
            core.get_workflow_brief(req)
        })
    }

    pub fn execute_workflow_list(&mut self, input: WorkflowListInput) -> ToolCallOutcome {
        self.dispatch_tool("workflow_list", input, |core, req| {
            core.mcp_workflow_list(req)
        })
    }

    pub fn execute_workflow_get(&mut self, input: WorkflowGetInput) -> ToolCallOutcome {
        self.dispatch_tool("workflow_get", input, |core, req| {
            core.mcp_workflow_get(req)
        })
    }

    pub fn execute_workflow_get_for_project(
        &mut self,
        input: WorkflowGetForProjectInput,
    ) -> ToolCallOutcome {
        self.dispatch_tool("workflow_get_for_project", input, |core, req| {
            core.mcp_workflow_get_for_project(req)
        })
    }

    pub fn execute_record_verification(
        &mut self,
        input: RecordVerificationInput,
    ) -> ToolCallOutcome {
        self.dispatch_tool("project_record_verification", input, |core, req| {
            core.mcp_record_verification(req)
        })
    }

    pub fn execute_workflow_discover_clients(&mut self) -> ToolCallOutcome {
        self.dispatch_hub_only(
            "workflow_discover_clients",
            &json!({}),
            std::time::Duration::from_secs(10),
        )
    }

    pub fn execute_workflow_verify(&mut self, input: WorkflowVerifyInput) -> ToolCallOutcome {
        self.dispatch_hub_only(
            "workflow_verify",
            &input,
            std::time::Duration::from_secs(10),
        )
    }

    pub fn execute_workflow_dispatch_subagent(
        &mut self,
        input: WorkflowDispatchSubagentInput,
    ) -> ToolCallOutcome {
        let timeout_secs = input.timeout_sec.unwrap_or(90).clamp(5, 300) + 15;
        self.dispatch_hub_only(
            "workflow_dispatch_subagent",
            &input,
            std::time::Duration::from_secs(timeout_secs),
        )
    }

    pub fn execute_wf_skill(&mut self, input: wp_core::dto::mcp::WfSkillInput) -> ToolCallOutcome {
        self.dispatch_tool_with_timeout(
            "wf_skill",
            input,
            std::time::Duration::from_secs(15),
            |core, req| core.mcp_wf_skill_local(req),
        )
    }

    pub fn execute_wf_context(
        &mut self,
        input: wp_core::dto::mcp::WfContextInput,
    ) -> ToolCallOutcome {
        self.dispatch_tool("wf_context", input, |core, req| core.mcp_wf_context(req))
    }

    pub fn execute_wf_record(
        &mut self,
        input: wp_core::dto::mcp::WfRecordInput,
    ) -> ToolCallOutcome {
        self.dispatch_tool("wf_record", input, |core, req| {
            core.mcp_wf_record(req, None)
        })
    }

    pub fn execute_wf_workflow(
        &mut self,
        input: wp_core::dto::mcp::WfWorkflowInput,
    ) -> ToolCallOutcome {
        let action = input.action.trim().to_ascii_lowercase();
        match action.as_str() {
            "verify" => {
                self.dispatch_hub_only("wf_workflow", &input, std::time::Duration::from_secs(25))
            }
            "dispatch" => {
                let timeout_secs = input.timeout_sec.unwrap_or(90).clamp(5, 300) + 15;
                self.dispatch_hub_only(
                    "wf_workflow",
                    &input,
                    std::time::Duration::from_secs(timeout_secs),
                )
            }
            "route" => self.dispatch_tool_with_timeout(
                "wf_workflow",
                input,
                std::time::Duration::from_secs(15),
                |core, req| core.mcp_wf_workflow_sync(req),
            ),
            _ => self.dispatch_tool("wf_workflow", input, |core, req| {
                core.mcp_wf_workflow_sync(req)
            }),
        }
    }

    fn dispatch_hub_only<Req: Serialize>(
        &self,
        tool_name: &str,
        req: &Req,
        timeout: std::time::Duration,
    ) -> ToolCallOutcome {
        let payload = match serde_json::to_vec(req) {
            Ok(bytes) => bytes,
            Err(err) => {
                return ToolCallOutcome::ToolError(format!("failed to serialize input: {err}"));
            }
        };
        let endpoint = format!("/api/v1/internal/mcp/{tool_name}");
        match http_client::post_json_with_timeout(&self.hub_url, &endpoint, &payload, timeout) {
            Ok(resp) if (200..300).contains(&resp.status) => {
                match serde_json::from_slice::<Value>(&resp.body) {
                    Ok(val) => ToolCallOutcome::Success(val),
                    Err(err) => ToolCallOutcome::ToolError(format!(
                        "invalid JSON response from wp-hub: {err}"
                    )),
                }
            }
            Ok(resp) => {
                ToolCallOutcome::ToolError(extract_hub_error_message(resp.status, &resp.body))
            }
            Err(err) => ToolCallOutcome::ToolError(format!(
                "{tool_name} requires wp-hub daemon running ({err})"
            )),
        }
    }

    fn dispatch_tool<Req, Resp, F>(
        &mut self,
        tool_name: &str,
        req: Req,
        fallback_fn: F,
    ) -> ToolCallOutcome
    where
        Req: Serialize,
        Resp: Serialize,
        F: FnOnce(&WpCore, Req) -> wp_core::WpResult<Resp>,
    {
        self.dispatch_tool_with_timeout(
            tool_name,
            req,
            std::time::Duration::from_secs(10),
            fallback_fn,
        )
    }

    fn dispatch_tool_with_timeout<Req, Resp, F>(
        &mut self,
        tool_name: &str,
        req: Req,
        timeout: std::time::Duration,
        fallback_fn: F,
    ) -> ToolCallOutcome
    where
        Req: Serialize,
        Resp: Serialize,
        F: FnOnce(&WpCore, Req) -> wp_core::WpResult<Resp>,
    {
        let payload = match serde_json::to_vec(&req) {
            Ok(bytes) => bytes,
            Err(err) => {
                return ToolCallOutcome::ToolError(format!("failed to serialize input: {err}"));
            }
        };

        let endpoint = format!("/api/v1/internal/mcp/{tool_name}");
        match http_client::post_json_with_timeout(&self.hub_url, &endpoint, &payload, timeout) {
            Ok(resp) if (200..300).contains(&resp.status) => {
                match serde_json::from_slice::<Value>(&resp.body) {
                    Ok(val) => ToolCallOutcome::Success(val),
                    Err(err) => ToolCallOutcome::ToolError(format!(
                        "invalid JSON response from wp-hub: {err}"
                    )),
                }
            }
            Ok(resp) => {
                // Hub is online and returned an application error (4xx/5xx): NEVER fall back.
                let msg = extract_hub_error_message(resp.status, &resp.body);
                ToolCallOutcome::ToolError(msg)
            }
            Err(transport_err) => {
                eprintln!(
                    "wp-mcp: wp-hub unreachable ({transport_err}); falling back to direct SQLite WAL"
                );
                let core = match self.ensure_core() {
                    Ok(c) => c,
                    Err(err) => return ToolCallOutcome::ToolError(err),
                };
                match fallback_fn(core, req) {
                    Ok(out) => match serde_json::to_value(&out) {
                        Ok(val) => ToolCallOutcome::Success(val),
                        Err(err) => ToolCallOutcome::ToolError(format!(
                            "failed to serialize tool output: {err}"
                        )),
                    },
                    Err(err) => ToolCallOutcome::ToolError(err.to_string()),
                }
            }
        }
    }

    fn ensure_core(&mut self) -> Result<&WpCore, String> {
        if self.lazy_core.is_none() {
            let core = WpCore::open_from_env(&self.data_dir)
                .map_err(|err| format!("failed to open local control plane: {err}"))?;
            self.lazy_core = Some(core);
        }
        Ok(self.lazy_core.as_ref().expect("lazy_core initialized"))
    }
}

fn extract_hub_error_message(status: u16, body: &[u8]) -> String {
    if let Ok(val) = serde_json::from_slice::<Value>(body) {
        if let Some(msg) = val
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(Value::as_str)
        {
            return msg.to_string();
        }
        if let Some(msg) = val.get("message").and_then(Value::as_str) {
            return msg.to_string();
        }
    }
    let text = String::from_utf8_lossy(body).trim().to_string();
    if text.is_empty() {
        format!("wp-hub returned HTTP {status}")
    } else {
        text
    }
}

pub fn format_tool_outcome(outcome: ToolCallOutcome, include_structured: bool) -> Value {
    match outcome {
        ToolCallOutcome::Success(val) => {
            let text = serde_json::to_string(&val).unwrap_or_else(|_| "{}".to_string());
            if include_structured {
                json!({
                    "content": [{ "type": "text", "text": text }],
                    "structuredContent": val,
                    "isError": false
                })
            } else {
                json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": false
                })
            }
        }
        ToolCallOutcome::ToolError(msg) => json!({
            "content": [{ "type": "text", "text": msg }],
            "isError": true
        }),
    }
}
