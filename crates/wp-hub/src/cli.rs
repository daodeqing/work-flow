use std::path::PathBuf;

use clap::Parser;
use wp_core::config::{default_data_root, RelayRuntimeOverrides};
use wp_core::{WpError, WpResult};

fn parse_path_allow_empty(raw: &str) -> Result<PathBuf, std::convert::Infallible> {
    Ok(PathBuf::from(raw))
}

#[derive(Debug, Clone, Default, Parser)]
#[command(
    name = "wp-hub",
    version,
    about = "Work Platform local control-plane daemon"
)]
pub struct CliArgs {
    #[arg(long, env = "WP_DATA_DIR", value_parser = parse_path_allow_empty)]
    pub data_dir: Option<PathBuf>,

    #[arg(long, env = "WP_HOST", default_value = "127.0.0.1")]
    pub host: String,

    #[arg(long, env = "WP_PORT")]
    pub port: Option<u16>,

    #[arg(long, env = "WP_STATIC_DIR", value_parser = parse_path_allow_empty)]
    pub static_dir: Option<PathBuf>,

    #[arg(long, env = "WP_RELAY_URL")]
    pub relay_url: Option<String>,

    #[arg(long, env = "WP_RELAY_TOKEN")]
    pub relay_token: Option<String>,

    #[arg(long, default_value_t = false)]
    pub open: bool,
}

#[derive(Debug, Clone)]
pub struct HubConfig {
    pub data_dir: PathBuf,
    pub host: String,
    pub port_override: Option<u16>,
    pub explicit_static_dir: Option<PathBuf>,
    pub relay_overrides: RelayRuntimeOverrides,
    pub open_browser: bool,
    pub no_gui_open: bool,
}

impl HubConfig {
    pub fn from_cli(cli: CliArgs) -> WpResult<Self> {
        let data_dir = match cli.data_dir {
            Some(dir) if !dir.to_string_lossy().trim().is_empty() => dir,
            _ => default_data_root()?,
        };
        let host = {
            let trimmed = cli.host.trim();
            if trimmed.is_empty() {
                "127.0.0.1".to_string()
            } else {
                trimmed.to_string()
            }
        };
        let explicit_static_dir = cli
            .static_dir
            .filter(|dir| !dir.to_string_lossy().trim().is_empty());
        if let Some(ref static_dir) = explicit_static_dir {
            if !static_dir.is_dir() {
                return Err(WpError::Config(format!(
                    "configured static directory '{}' does not exist or is not a directory",
                    static_dir.display()
                )));
            }
        }
        let relay_overrides = RelayRuntimeOverrides {
            relay_url: cli
                .relay_url
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            relay_token: cli
                .relay_token
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        };
        let no_gui_open = is_truthy_env("WP_NO_GUI_OPEN");
        Ok(Self {
            data_dir,
            host,
            port_override: cli.port,
            explicit_static_dir,
            relay_overrides,
            open_browser: cli.open && !no_gui_open,
            no_gui_open,
        })
    }

    pub fn from_env_and_args() -> WpResult<Self> {
        Self::from_cli(CliArgs::parse())
    }
}

pub fn is_truthy_env(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}
