use std::path::PathBuf;

use serde::Serialize;
use serde_json::{json, Value};
use wp_core::dto::mcp::{
    CaptureIdeaInput, GetProjectContextInput, GetWorkflowBriefInput, HandoffUpdateInput,
    PipelineGetContractInput, PipelineGetRoutingInput, PipelineRecordDecisionInput,
    PipelineSubmitEvidenceInput, PipelineSubmitReviewInput, SearchMemoryInput,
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

    pub fn execute_pipeline_get_routing(
        &mut self,
        input: PipelineGetRoutingInput,
    ) -> ToolCallOutcome {
        self.dispatch_tool("pipeline_get_routing", input, |core, req| {
            core.pipeline_get_routing(req)
        })
    }

    pub fn execute_pipeline_get_contract(
        &mut self,
        input: PipelineGetContractInput,
    ) -> ToolCallOutcome {
        self.dispatch_tool("pipeline_get_contract", input, |core, req| {
            core.pipeline_get_contract(req)
        })
    }

    pub fn execute_pipeline_submit_evidence(
        &mut self,
        input: PipelineSubmitEvidenceInput,
    ) -> ToolCallOutcome {
        self.dispatch_tool("pipeline_submit_evidence", input, |core, req| {
            core.pipeline_submit_evidence(req)
        })
    }

    pub fn execute_pipeline_submit_review(
        &mut self,
        input: PipelineSubmitReviewInput,
    ) -> ToolCallOutcome {
        self.dispatch_tool("pipeline_submit_review", input, |core, req| {
            core.pipeline_submit_review(req)
        })
    }

    pub fn execute_pipeline_record_decision(
        &mut self,
        input: PipelineRecordDecisionInput,
    ) -> ToolCallOutcome {
        self.dispatch_tool("pipeline_record_decision", input, |core, req| {
            core.pipeline_record_decision(req)
        })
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
        let payload = match serde_json::to_vec(&req) {
            Ok(bytes) => bytes,
            Err(err) => {
                return ToolCallOutcome::ToolError(format!("failed to serialize input: {err}"));
            }
        };

        let endpoint = format!("/api/v1/internal/mcp/{tool_name}");
        match http_client::post_json(&self.hub_url, &endpoint, &payload) {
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
