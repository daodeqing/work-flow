use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use wp_core::config::default_data_root;
use wp_core::dto::mcp::WfSkillInput;
use wp_mcp::bridge::{McpBridge, ToolCallOutcome};
use wp_mcp::protocol::McpServer;

const DEFAULT_HUB_URL: &str = "http://127.0.0.1:18420";

enum CliAction {
    Serve,
    Skill(WfSkillInput),
}

struct CliConfig {
    data_dir: PathBuf,
    hub_url: String,
    action: CliAction,
}

fn main() {
    let cfg = match parse_args() {
        Ok(Some(cfg)) => cfg,
        Ok(None) => return,
        Err(err) => {
            eprintln!("wp-mcp error: {err}");
            std::process::exit(2);
        }
    };

    let mut bridge = McpBridge::new(cfg.data_dir, cfg.hub_url);
    match cfg.action {
        CliAction::Skill(input) => match bridge.execute_wf_skill(input) {
            ToolCallOutcome::Success(val) => {
                let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                println!("{text}");
                return;
            }
            ToolCallOutcome::ToolError(msg) => {
                eprintln!("wp-mcp skill error: {msg}");
                std::process::exit(1);
            }
        },
        CliAction::Serve => {}
    }

    let mut server = McpServer::new(bridge);

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();

    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                if let Some(resp) = server.handle_line(&line) {
                    if let Err(err) = serde_json::to_writer(&mut writer, &resp)
                        .map_err(io::Error::from)
                        .and_then(|_| writer.write_all(b"\n"))
                        .and_then(|_| writer.flush())
                    {
                        eprintln!("wp-mcp stdout write error: {err}");
                        std::process::exit(1);
                    }
                }
            }
            Err(err) => {
                eprintln!("wp-mcp stdin read error: {err}");
                std::process::exit(1);
            }
        }
    }
}

fn parse_args() -> Result<Option<CliConfig>, String> {
    let mut data_dir_arg: Option<PathBuf> = None;
    let mut hub_url_arg: Option<String> = None;
    let mut raw_args: Vec<String> = std::env::args().skip(1).collect();
    let mut skill_mode = false;
    let mut client_arg: Option<String> = None;
    let mut limit_arg: Option<usize> = None;
    let mut routed_only = false;
    let mut task_parts: Vec<String> = Vec::new();

    if raw_args.first().map(String::as_str) == Some("skill") {
        skill_mode = true;
        raw_args.remove(0);
    }

    let mut idx = 0usize;
    while idx < raw_args.len() {
        let arg = &raw_args[idx];
        match arg.as_str() {
            "-h" | "--help" => {
                eprintln!(
                    "wp-mcp {}\nUsage:\n  wp-mcp [--data-dir <PATH>] [--hub-url <URL>]\n  wp-mcp skill \"<TASK>\" [--client <ID>] [--limit <N>] [--routed-only] [--data-dir <PATH>] [--hub-url <URL>]",
                    env!("CARGO_PKG_VERSION")
                );
                return Ok(None);
            }
            "-V" | "--version" => {
                eprintln!("wp-mcp {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "--data-dir" => {
                idx += 1;
                let val = raw_args
                    .get(idx)
                    .ok_or_else(|| "--data-dir requires a path value".to_string())?;
                data_dir_arg = Some(PathBuf::from(val));
            }
            "--hub-url" => {
                idx += 1;
                let val = raw_args
                    .get(idx)
                    .ok_or_else(|| "--hub-url requires a URL value".to_string())?;
                hub_url_arg = Some(val.clone());
            }
            "--client" if skill_mode => {
                idx += 1;
                let val = raw_args
                    .get(idx)
                    .ok_or_else(|| "--client requires a client id".to_string())?;
                client_arg = Some(val.clone());
            }
            "--limit" if skill_mode => {
                idx += 1;
                let val = raw_args
                    .get(idx)
                    .ok_or_else(|| "--limit requires an integer".to_string())?;
                let parsed = val
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --limit value: {val}"))?;
                limit_arg = Some(parsed);
            }
            "--routed-only" if skill_mode => {
                routed_only = true;
            }
            other if other.starts_with("--data-dir=") => {
                let val = &other["--data-dir=".len()..];
                data_dir_arg = Some(PathBuf::from(val));
            }
            other if other.starts_with("--hub-url=") => {
                let val = &other["--hub-url=".len()..];
                hub_url_arg = Some(val.to_string());
            }
            other if skill_mode && other.starts_with("--client=") => {
                client_arg = Some(other["--client=".len()..].to_string());
            }
            other if skill_mode && other.starts_with("--limit=") => {
                let val = &other["--limit=".len()..];
                let parsed = val
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --limit value: {val}"))?;
                limit_arg = Some(parsed);
            }
            other if skill_mode && !other.starts_with('-') => {
                task_parts.push(other.to_string());
            }
            other => {
                return Err(format!("unknown argument: {other}"));
            }
        }
        idx += 1;
    }

    let data_dir = match data_dir_arg.filter(|p| !p.as_os_str().is_empty()) {
        Some(p) => p,
        None => match std::env::var("WP_DATA_DIR")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            Some(env_dir) => PathBuf::from(env_dir),
            None => default_data_root().map_err(|e| e.to_string())?,
        },
    };

    let hub_url = hub_url_arg
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            std::env::var("WP_HUB_URL")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| DEFAULT_HUB_URL.to_string());

    let action = if skill_mode {
        let task = task_parts.join(" ").trim().to_string();
        if task.is_empty() {
            return Err("wp-mcp skill requires a non-empty task description".to_string());
        }
        CliAction::Skill(WfSkillInput {
            task,
            client: client_arg,
            limit: limit_arg,
            include_pinned: Some(!routed_only),
        })
    } else {
        CliAction::Serve
    };

    Ok(Some(CliConfig {
        data_dir,
        hub_url,
        action,
    }))
}
