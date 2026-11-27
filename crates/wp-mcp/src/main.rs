use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use wp_core::config::default_data_root;
use wp_mcp::bridge::McpBridge;
use wp_mcp::protocol::McpServer;

const DEFAULT_HUB_URL: &str = "http://127.0.0.1:18420";

struct CliConfig {
    data_dir: PathBuf,
    hub_url: String,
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

    let bridge = McpBridge::new(cfg.data_dir, cfg.hub_url);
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

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                eprintln!(
                    "wp-mcp {}\nUsage: wp-mcp [--data-dir <PATH>] [--hub-url <URL>]",
                    env!("CARGO_PKG_VERSION")
                );
                return Ok(None);
            }
            "-V" | "--version" => {
                eprintln!("wp-mcp {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "--data-dir" => {
                let val = args
                    .next()
                    .ok_or_else(|| "--data-dir requires a path value".to_string())?;
                data_dir_arg = Some(PathBuf::from(val));
            }
            "--hub-url" => {
                let val = args
                    .next()
                    .ok_or_else(|| "--hub-url requires a URL value".to_string())?;
                hub_url_arg = Some(val);
            }
            other if other.starts_with("--data-dir=") => {
                let val = &other["--data-dir=".len()..];
                data_dir_arg = Some(PathBuf::from(val));
            }
            other if other.starts_with("--hub-url=") => {
                let val = &other["--hub-url=".len()..];
                hub_url_arg = Some(val.to_string());
            }
            other => {
                return Err(format!("unknown argument: {other}"));
            }
        }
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

    Ok(Some(CliConfig { data_dir, hub_url }))
}
