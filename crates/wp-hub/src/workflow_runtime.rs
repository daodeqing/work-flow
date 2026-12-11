use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::{BodyExt, Full, Limited};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use native_tls::TlsConnector as NativeTlsConnector;
use serde_json::{json, Value};
use tokio::net::TcpStream;
use tokio_native_tls::TlsConnector;
use wp_core::dto::common::HubEvent;
use wp_core::dto::workflows::{
    DispatchWorkflowSubagentRequest, DispatchWorkflowSubagentResponse, SyncWorkflowRequest,
    WorkflowConfig, WorkflowSubagentConfig, WorkflowVerifyCheckDto, WorkflowVerifyResponse,
};

use crate::client_discovery::{
    discover_workflow_clients, resolve_client_api_endpoint, LocalApiEndpoint,
};
use crate::error::ApiError;
use crate::state::AppState;
use crate::sys;

// Note: WorkflowVerifyCheckDto is defined in wp_core::dto::workflows.
// Avoid unused import warning by keeping only what we use.
const MAX_DISPATCH_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const MAX_OUTPUT_CHARS: usize = 24_000;

#[derive(Debug, Clone)]
struct ParsedEndpointUrl {
    use_tls: bool,
    host: String,
    port: u16,
    host_header: String,
    base_path: String,
}

fn parse_endpoint_url(raw: &str) -> Option<ParsedEndpointUrl> {
    let trimmed = raw.trim().trim_end_matches('/');
    let lower = trimmed.to_ascii_lowercase();
    let (use_tls, rest) = if lower.starts_with("https://") {
        (true, &trimmed["https://".len()..])
    } else if lower.starts_with("http://") {
        (false, &trimmed["http://".len()..])
    } else {
        return None;
    };
    let default_port = if use_tls { 443 } else { 80 };
    let (authority, base_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].trim_end_matches('/').to_string()),
        None => (rest, String::new()),
    };
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
        let (ipv6, port_part) = after_bracket.split_once(']')?;
        let port = if let Some(p) = port_part.strip_prefix(':') {
            p.parse::<u16>().ok()?
        } else {
            default_port
        };
        (ipv6.to_string(), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        (h.to_string(), p.parse::<u16>().ok()?)
    } else {
        (authority.to_string(), default_port)
    };
    if host.is_empty() || port == 0 {
        return None;
    }
    Some(ParsedEndpointUrl {
        use_tls,
        host,
        port,
        host_header: authority.to_string(),
        base_path,
    })
}

fn truncate_chars(raw: &str, max_chars: usize) -> String {
    if raw.chars().count() <= max_chars {
        return raw.to_string();
    }
    let mut out: String = raw.chars().take(max_chars).collect();
    out.push_str("\n...[truncated]");
    out
}

pub async fn verify_workflow(
    state: &AppState,
    workflow_id: &str,
) -> Result<WorkflowVerifyResponse, ApiError> {
    let wf_id = workflow_id.trim().to_string();
    let wf: WorkflowConfig = state
        .run_core({
            let id = wf_id.clone();
            move |core| core.get_workflow(&id)
        })
        .await?;

    let clients = discover_workflow_clients(state).await?;
    let client_entry = clients
        .iter()
        .find(|c| c.client_id.eq_ignore_ascii_case(&wf.planner.client_id));

    let client_detected = client_entry.is_some_and(|c| c.installed || c.detected);
    let runtime_sources = client_entry
        .map(|c| c.runtime_sources.clone())
        .unwrap_or_default();
    let known_models: Vec<String> = client_entry
        .map(|c| c.discovered_models.clone())
        .unwrap_or_default();

    let mut checks: Vec<WorkflowVerifyCheckDto> = Vec::new();

    // 1. Master client readiness
    checks.push(WorkflowVerifyCheckDto {
        key: "client_ready".to_string(),
        label: "主控客户端探测".to_string(),
        ok: client_detected,
        detail: if let Some(entry) = client_entry {
            if client_detected {
                let src = if entry.runtime_sources.is_empty() {
                    "本地配置".to_string()
                } else {
                    entry.runtime_sources.join(" / ")
                };
                format!(
                    "{} 已就绪（来源：{}，发现 {} 个可用模型）",
                    entry.name,
                    src,
                    entry.discovered_models.len()
                )
            } else {
                format!("{} 未在本机探测到安装或运行配置", entry.name)
            }
        } else {
            format!("未知客户端 '{}'", wf.planner.client_id)
        },
    });

    // 2. Single-client alignment
    let mismatched: Vec<String> = wf
        .subagents
        .iter()
        .filter(|s| !s.client_id.eq_ignore_ascii_case(&wf.planner.client_id))
        .map(|s| format!("{}({})", s.name, s.client_id))
        .collect();
    checks.push(WorkflowVerifyCheckDto {
        key: "single_client".to_string(),
        label: "单客户端一致性".to_string(),
        ok: mismatched.is_empty(),
        detail: if mismatched.is_empty() {
            format!(
                "主控与 {} 个子代理均绑定客户端 `{}`",
                wf.subagents.len(),
                wf.planner.client_id
            )
        } else {
            format!("存在跨客户端子代理：{}", mismatched.join(", "))
        },
    });

    // 3. Planner model availability
    let p_model = wf.planner.model_id.trim();
    let p_model_ok =
        p_model.is_empty() || known_models.iter().any(|m| m.eq_ignore_ascii_case(p_model));
    checks.push(WorkflowVerifyCheckDto {
        key: "planner_model".to_string(),
        label: "主控模型校验".to_string(),
        ok: p_model_ok,
        detail: if p_model.is_empty() {
            "跟随客户端默认模型".to_string()
        } else if p_model_ok {
            format!("模型 `{p_model}` 在 `{}` 可用列表中", wf.planner.client_id)
        } else {
            format!(
                "模型 `{p_model}` 未在 `{}` 当前探测列表中发现",
                wf.planner.client_id
            )
        },
    });

    // 4. Subagent models availability
    let missing_sub_models: Vec<String> = wf
        .subagents
        .iter()
        .filter_map(|s| {
            let m = s.model_id.trim();
            if m.is_empty() || known_models.iter().any(|k| k.eq_ignore_ascii_case(m)) {
                None
            } else {
                Some(format!("{}: `{m}`", s.name))
            }
        })
        .collect();
    checks.push(WorkflowVerifyCheckDto {
        key: "subagent_models".to_string(),
        label: "子代理模型校验".to_string(),
        ok: missing_sub_models.is_empty(),
        detail: if wf.subagents.is_empty() {
            "当前无独立子代理".to_string()
        } else if missing_sub_models.is_empty() {
            format!(
                "全部 {} 个子代理模型均通过当前客户端目录校验",
                wf.subagents.len()
            )
        } else {
            format!(
                "以下子代理模型未在当前客户端发现：{}",
                missing_sub_models.join("；")
            )
        },
    });

    // 5. Native config sync status on disk
    let dry_res = state
        .run_core({
            let id = wf.id.clone();
            let cid = wf.planner.client_id.clone();
            move |core| {
                core.sync_workflow(
                    &id,
                    SyncWorkflowRequest {
                        client_ids: vec![cid],
                        dry_run: true,
                        register_mcp: Some(true),
                        command_path: None,
                    },
                )
            }
        })
        .await;

    match dry_res {
        Ok(sync_preview) => {
            let client_res = sync_preview.clients.first();
            let all_paths: Vec<String> = client_res
                .map(|c| {
                    c.rule_target_paths
                        .iter()
                        .chain(c.native_agent_paths.iter())
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            let missing_files: Vec<String> = all_paths
                .iter()
                .filter(|p| !Path::new(p.as_str()).is_file())
                .cloned()
                .collect();
            let is_unchanged = client_res.is_some_and(|c| c.status == "unchanged");
            let native_count = client_res.map(|c| c.native_agent_paths.len()).unwrap_or(0);
            let sync_ok = missing_files.is_empty() && is_unchanged;
            checks.push(WorkflowVerifyCheckDto {
                key: "native_sync".to_string(),
                label: "原生配置同步状态".to_string(),
                ok: sync_ok,
                detail: if sync_ok {
                    format!("已同步并匹配磁盘配置（含 {native_count} 个原生子代理/工作流文件）")
                } else if !missing_files.is_empty() {
                    format!(
                        "尚未同步或缺少 {} 个配置文件（点击「同步到客户端」即可生成）",
                        missing_files.len()
                    )
                } else {
                    "当前配置与磁盘已同步文件存在差异，建议重新点击「同步到客户端」".to_string()
                },
            });
        }
        Err(err) => {
            checks.push(WorkflowVerifyCheckDto {
                key: "native_sync".to_string(),
                label: "原生配置同步状态".to_string(),
                ok: false,
                detail: format!("无法检查同步目标路径：{err}"),
            });
        }
    }

    // 6. Codex-specific `[agents]` global switch & role registration in config.toml
    if wf.planner.client_id.eq_ignore_ascii_case("codex") && !wf.subagents.is_empty() {
        let codex_cfg_res = state
            .run_core(|core| core.get_codex_subagent_settings())
            .await;
        match codex_cfg_res {
            Ok(settings) => {
                let expected_roles: Vec<String> = wf
                    .subagents
                    .iter()
                    .map(|sub| wp_core::sync::codex_agents::codex_subagent_role_name(&wf, sub))
                    .collect();
                let missing_roles: Vec<String> = expected_roles
                    .iter()
                    .filter(|r| {
                        !settings
                            .registered_roles
                            .iter()
                            .any(|reg| reg.name == **r && reg.file_exists)
                    })
                    .cloned()
                    .collect();
                let codex_ok = settings.enabled && missing_roles.is_empty();
                let detail = if !settings.enabled {
                    "~/.codex/config.toml 中 [agents].enabled = false，请在「Codex 子代理设置」中启用".to_string()
                } else if !missing_roles.is_empty() {
                    format!(
                        "以下角色尚未在 config.toml 注册或缺少 .toml 文件：{}",
                        missing_roles.join(", ")
                    )
                } else {
                    format!(
                        "已启用（最大并发 {}）且全部 {} 个角色已注册至 config.toml",
                        settings.max_concurrent_threads_per_session,
                        expected_roles.len()
                    )
                };
                checks.push(WorkflowVerifyCheckDto {
                    key: "codex_agents_config".to_string(),
                    label: "Codex config.toml 子代理注册".to_string(),
                    ok: codex_ok,
                    detail,
                });
            }
            Err(err) => {
                checks.push(WorkflowVerifyCheckDto {
                    key: "codex_agents_config".to_string(),
                    label: "Codex config.toml 子代理注册".to_string(),
                    ok: false,
                    detail: format!("读取 Codex 子代理设置失败：{err}"),
                });
            }
        }
    }

    let ok = checks.iter().all(|c| c.ok);
    Ok(WorkflowVerifyResponse {
        ok,
        workflow_id: wf.id,
        client_id: wf.planner.client_id,
        client_detected,
        runtime_sources,
        checks,
    })
}

fn find_target_subagent<'a>(
    wf: &'a WorkflowConfig,
    req: &DispatchWorkflowSubagentRequest,
) -> Result<&'a WorkflowSubagentConfig, ApiError> {
    if let Some(sid) = req
        .subagent_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return wf
            .subagents
            .iter()
            .find(|s| s.id == sid)
            .ok_or_else(|| ApiError::not_found(format!("subagent '{sid}' not found in workflow")));
    }
    if let Some(sname) = req
        .subagent_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return wf
            .subagents
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(sname))
            .ok_or_else(|| {
                ApiError::not_found(format!("subagent '{sname}' not found in workflow"))
            });
    }
    if wf.subagents.len() == 1 {
        return Ok(&wf.subagents[0]);
    }
    Err(ApiError::validation(
        "subagent_id or subagent_name is required when workflow has multiple subagents",
    ))
}

async fn run_api_chat_completion(
    endpoint: &LocalApiEndpoint,
    model_id: &str,
    effort: &str,
    system_prompt: &str,
    user_prompt: &str,
    timeout: Duration,
) -> Result<String, ApiError> {
    let parsed = parse_endpoint_url(&endpoint.base_url).ok_or_else(|| {
        ApiError::validation(format!("Invalid provider base_url '{}'", endpoint.base_url))
    })?;
    let req_path = if parsed.base_path.ends_with("/v1") {
        format!("{}/chat/completions", parsed.base_path)
    } else if parsed.base_path.is_empty() {
        "/v1/chat/completions".to_string()
    } else {
        format!("{}/v1/chat/completions", parsed.base_path)
    };

    let mut body = json!({
        "model": model_id,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt }
        ],
        "stream": false
    });
    if !effort.trim().is_empty() {
        body["reasoning_effort"] = Value::String(effort.trim().to_string());
    }
    let body_bytes = serde_json::to_vec(&body)
        .map_err(|err| ApiError::internal(format!("failed to serialize chat request: {err}")))?;

    let fut = async {
        let tcp = TcpStream::connect((parsed.host.as_str(), parsed.port))
            .await
            .map_err(|err| {
                ApiError::validation(format!(
                    "Failed to connect to local provider {}:{} ({err})",
                    parsed.host, parsed.port
                ))
            })?;

        let mut builder = Request::builder()
            .method(Method::POST)
            .uri(&req_path)
            .header(header::HOST, &parsed.host_header)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json")
            .header(header::CONNECTION, "close");

        if let Some(ref tok) = endpoint.bearer_token {
            if !tok.trim().is_empty() {
                builder = builder.header(header::AUTHORIZATION, format!("Bearer {}", tok.trim()));
            }
        }

        let req = builder
            .body(Full::new(Bytes::from(body_bytes)))
            .map_err(|err| ApiError::internal(format!("failed to build HTTP request: {err}")))?;

        let (status, resp_bytes) = if parsed.use_tls {
            let native = NativeTlsConnector::new()
                .map_err(|err| ApiError::internal(format!("TLS init failed: {err}")))?;
            let connector = TlsConnector::from(native);
            let tls = connector
                .connect(&parsed.host, tcp)
                .await
                .map_err(|err| ApiError::validation(format!("TLS connect failed: {err}")))?;
            exec_http1_post(tls, req).await?
        } else {
            exec_http1_post(tcp, req).await?
        };

        if !status.is_success() {
            let snippet = truncate_chars(&String::from_utf8_lossy(&resp_bytes), 400);
            return Err(ApiError::validation(format!(
                "Provider {} returned HTTP {}: {}",
                endpoint.provider_name,
                status.as_u16(),
                snippet
            )));
        }

        let val: Value = serde_json::from_slice(&resp_bytes)
            .map_err(|err| ApiError::internal(format!("Invalid provider JSON: {err}")))?;

        if let Some(text) = val
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
        {
            return Ok(truncate_chars(text, MAX_OUTPUT_CHARS));
        }
        if let Some(text) = val.get("output_text").and_then(Value::as_str) {
            return Ok(truncate_chars(text, MAX_OUTPUT_CHARS));
        }
        Ok(truncate_chars(&val.to_string(), MAX_OUTPUT_CHARS))
    };

    tokio::time::timeout(timeout, fut)
        .await
        .map_err(|_| ApiError::validation("Provider subagent execution timed out"))?
}

async fn exec_http1_post<S>(
    stream: S,
    req: Request<Full<Bytes>>,
) -> Result<(StatusCode, Bytes), ApiError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let io = TokioIo::new(stream);
    let (mut sender, conn) = http1::handshake(io)
        .await
        .map_err(|err| ApiError::validation(format!("HTTP handshake failed: {err}")))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let resp = sender
        .send_request(req)
        .await
        .map_err(|err| ApiError::validation(format!("HTTP request failed: {err}")))?;
    let status = resp.status();
    let collected = Limited::new(resp.into_body(), MAX_DISPATCH_RESPONSE_BYTES)
        .collect()
        .await
        .map_err(|err| ApiError::internal(format!("Failed to read provider response: {err}")))?;
    Ok((status, collected.to_bytes()))
}

pub async fn dispatch_workflow_subagent(
    state: &AppState,
    workflow_id: &str,
    req: DispatchWorkflowSubagentRequest,
) -> Result<DispatchWorkflowSubagentResponse, ApiError> {
    let task_prompt = req.task_prompt.trim().to_string();
    if task_prompt.is_empty() || task_prompt.chars().count() > 32_000 {
        return Err(ApiError::validation(
            "task_prompt must be 1..=32000 characters",
        ));
    }
    let wf_id = workflow_id.trim().to_string();
    let (wf, roots, bound_dir, custom_client) = state
        .run_core({
            let id = wf_id.clone();
            move |core| {
                let wf = core.get_workflow(&id)?;
                let roots = core.resolved_client_roots()?;
                let bound_dir = wf.bound_project_ids.first().and_then(|pid| {
                    core.resolve_project(pid)
                        .ok()
                        .and_then(|p| p.local_path)
                        .filter(|s| Path::new(s).is_dir())
                });
                let custom_client = core.get_custom_client(&wf.planner.client_id).ok();
                Ok((wf, roots, bound_dir, custom_client))
            }
        })
        .await?;

    let sub = find_target_subagent(&wf, &req)?.clone();
    let client_id = wf.planner.client_id.clone();
    let effective_model = if !sub.model_id.trim().is_empty() {
        sub.model_id.trim().to_string()
    } else {
        wf.planner.model_id.trim().to_string()
    };
    let effective_effort = if !sub.reasoning_effort.trim().is_empty() {
        sub.reasoning_effort.trim().to_string()
    } else {
        wf.planner.reasoning_effort.trim().to_string()
    };

    let working_dir: PathBuf = if let Some(raw_wd) = req
        .working_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let pb = PathBuf::from(raw_wd);
        if !pb.is_dir() {
            return Err(ApiError::validation(format!(
                "working_dir '{}' is not an existing directory",
                pb.display()
            )));
        }
        pb
    } else if let Some(dir) = bound_dir {
        PathBuf::from(dir)
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    };

    let timeout = Duration::from_secs(req.timeout_sec.unwrap_or(90).clamp(5, 300));
    let started = Instant::now();

    state.emit_event(HubEvent::WorkflowUpdated {
        workflow_id: wf.id.clone(),
        action: format!("dispatch_started:{}", sub.name),
    });

    let force_api = req
        .mode
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("api"));
    let force_cli = req
        .mode
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("cli"));

    let endpoint_opt = resolve_client_api_endpoint(&client_id, &roots);
    let system_prompt = format!(
        "你是 Work Flow 子代理「{}」（工作流：{}）。\n权限：{}\n职责：{}\n执行规则：\n{}\n",
        sub.name,
        wf.name,
        if sub.is_readonly {
            "只读检查模式，严禁修改任何代码或文件，仅审查并输出核实后的问题与建议。"
        } else {
            "可写实施模式，严格按要求交付并附上实际运行验证结果。"
        },
        sub.responsibility.trim(),
        wf.execution_rules.trim()
    );

    let full_cli_prompt = format!(
        "{}\n\n## 当前任务\n工作目录：{}\n\n{}",
        system_prompt,
        working_dir.display(),
        task_prompt
    );

    let outcome: Result<(String, Option<i32>, String), ApiError> = if force_api
        || (!force_cli && sub.is_readonly && endpoint_opt.is_some() && !effective_model.is_empty())
    {
        let ep = endpoint_opt.ok_or_else(|| {
            ApiError::validation(format!(
                "No local API provider configured for client '{client_id}'"
            ))
        })?;
        if effective_model.is_empty() {
            return Err(ApiError::validation(
                "API mode requires a concrete model_id on the subagent or planner",
            ));
        }
        let user_msg = format!("工作目录：{}\n\n{}", working_dir.display(), task_prompt);
        run_api_chat_completion(
            &ep,
            &effective_model,
            &effective_effort,
            &system_prompt,
            &user_msg,
            timeout,
        )
        .await
        .map(|out| (format!("api:{}", ep.provider_name), Some(0), out))
    } else {
        let lower_client = client_id.to_ascii_lowercase();
        let mut cmd_opt: Option<(String, Vec<String>)> = match lower_client.as_str() {
            "codex" => {
                let mut args = vec![
                    "exec".to_string(),
                    "--sandbox".to_string(),
                    if sub.is_readonly {
                        "read-only".to_string()
                    } else {
                        "workspace-write".to_string()
                    },
                    "-C".to_string(),
                    working_dir.to_string_lossy().into_owned(),
                ];
                if !effective_model.is_empty() {
                    args.push("-m".to_string());
                    args.push(effective_model.clone());
                }
                if !effective_effort.is_empty() {
                    args.push("-c".to_string());
                    args.push(format!("model_reasoning_effort=\"{effective_effort}\""));
                }
                args.push(full_cli_prompt.clone());
                Some(("codex".to_string(), args))
            }
            "claude" => {
                let mut args = vec!["-p".to_string()];
                if !effective_model.is_empty() {
                    args.push("--model".to_string());
                    args.push(effective_model.clone());
                }
                if sub.is_readonly {
                    args.push("--allowedTools".to_string());
                    args.push("Read,Grep,Glob".to_string());
                }
                args.push(full_cli_prompt.clone());
                Some(("claude".to_string(), args))
            }
            _ => custom_client.and_then(|cc| {
                let bin = cc.cli_command.trim().to_string();
                (!bin.is_empty()).then(|| (bin, vec![full_cli_prompt.clone()]))
            }),
        };

        if cmd_opt.is_none() {
            if let Some(ep) = endpoint_opt {
                if !effective_model.is_empty() {
                    let user_msg =
                        format!("工作目录：{}\n\n{}", working_dir.display(), task_prompt);
                    let res = run_api_chat_completion(
                        &ep,
                        &effective_model,
                        &effective_effort,
                        &system_prompt,
                        &user_msg,
                        timeout,
                    )
                    .await
                    .map(|out| (format!("api:{}", ep.provider_name), Some(0), out));
                    cmd_opt = None;
                    let _ = cmd_opt;
                    res
                } else {
                    Err(ApiError::validation(format!(
                        "Client '{client_id}' has no direct CLI runner and no model_id for API fallback"
                    )))
                }
            } else {
                Err(ApiError::validation(format!(
                    "Client '{client_id}' does not support direct CLI dispatch on this host"
                )))
            }
        } else if let Some((bin, args)) = cmd_opt {
            let mut cmd = tokio::process::Command::new(&bin);
            sys::configure_background_tokio_command(&mut cmd);
            cmd.args(&args)
                .current_dir(&working_dir)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            let child_out = tokio::time::timeout(timeout, cmd.output())
                .await
                .map_err(|_| ApiError::validation(format!("CLI '{bin}' timed out")))?
                .map_err(|err| ApiError::validation(format!("Failed to launch '{bin}': {err}")))?;
            let code = child_out.status.code();
            let stdout_str = String::from_utf8_lossy(&child_out.stdout);
            let stderr_str = String::from_utf8_lossy(&child_out.stderr);
            let combined = if stderr_str.trim().is_empty() {
                stdout_str.to_string()
            } else if stdout_str.trim().is_empty() {
                stderr_str.to_string()
            } else {
                format!("{stdout_str}\n--- stderr ---\n{stderr_str}")
            };
            Ok((
                format!("cli:{bin}"),
                code,
                truncate_chars(&combined, MAX_OUTPUT_CHARS),
            ))
        } else {
            unreachable!()
        }
    };

    let duration_ms = started.elapsed().as_millis() as u64;
    match outcome {
        Ok((runner, exit_code, output)) => {
            let ok = exit_code.unwrap_or(0) == 0;
            state.emit_event(HubEvent::WorkflowUpdated {
                workflow_id: wf.id.clone(),
                action: format!(
                    "dispatch_finished:{}:{}",
                    sub.name,
                    if ok { "ok" } else { "err" }
                ),
            });
            Ok(DispatchWorkflowSubagentResponse {
                ok,
                workflow_id: wf.id,
                subagent_id: sub.id,
                subagent_name: sub.name,
                runner,
                client_id,
                model_id: effective_model,
                is_readonly: sub.is_readonly,
                exit_code,
                output,
                duration_ms,
            })
        }
        Err(err) => {
            state.emit_event(HubEvent::WorkflowUpdated {
                workflow_id: wf.id.clone(),
                action: format!("dispatch_finished:{}:err", sub.name),
            });
            Err(err)
        }
    }
}
