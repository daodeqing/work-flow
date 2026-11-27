use std::net::SocketAddr;
use std::path::PathBuf;

use clap::Parser;

fn parse_path_allow_empty(raw: &str) -> Result<PathBuf, std::convert::Infallible> {
    Ok(PathBuf::from(raw))
}

#[derive(Debug, Clone, Parser)]
#[command(
    name = "wp-relay",
    version,
    about = "Work Platform cloud relay & mobile PWA server"
)]
pub struct RelayCliArgs {
    #[arg(long, env = "WP_RELAY_LISTEN", default_value = "127.0.0.1:18430")]
    pub listen: String,

    #[arg(long, env = "WP_RELAY_DB_PATH", default_value = "./relay.db")]
    pub db_path: PathBuf,

    #[arg(long, env = "WP_RELAY_TOKEN_HASH")]
    pub token_hash: Option<String>,

    #[arg(long, env = "WP_RELAY_STATIC_DIR", value_parser = parse_path_allow_empty)]
    pub static_dir: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct RelayConfig {
    pub listen_addr: SocketAddr,
    pub db_path: PathBuf,
    pub token_hash: [u8; 32],
    pub static_dir: Option<PathBuf>,
}

impl RelayConfig {
    pub fn from_cli(cli: RelayCliArgs) -> Result<Self, String> {
        let listen_raw = cli.listen.trim();
        let listen_addr: SocketAddr = listen_raw
            .parse()
            .map_err(|err| format!("invalid WP_RELAY_LISTEN '{listen_raw}': {err}"))?;

        let db_path = if cli.db_path.to_string_lossy().trim().is_empty() {
            PathBuf::from("./relay.db")
        } else {
            cli.db_path
        };

        let raw_hash = cli
            .token_hash
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                "WP_RELAY_TOKEN_HASH (--token-hash) is required and must be a 64-character hex SHA-256 digest".to_string()
            })?;

        let token_hash = parse_token_hash_hex(raw_hash)?;

        let static_dir = cli
            .static_dir
            .filter(|dir| !dir.to_string_lossy().trim().is_empty());
        if let Some(ref dir) = static_dir {
            if !dir.is_dir() {
                return Err(format!(
                    "configured static directory '{}' does not exist or is not a directory",
                    dir.display()
                ));
            }
        }

        Ok(Self {
            listen_addr,
            db_path,
            token_hash,
            static_dir,
        })
    }

    pub fn from_env_and_args() -> Result<Self, String> {
        Self::from_cli(RelayCliArgs::parse())
    }
}

pub fn parse_token_hash_hex(raw: &str) -> Result<[u8; 32], String> {
    let trimmed = raw.trim();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(
            "WP_RELAY_TOKEN_HASH must be exactly 64 hexadecimal characters (SHA-256 digest)"
                .to_string(),
        );
    }
    let decoded = hex::decode(trimmed)
        .map_err(|_| "WP_RELAY_TOKEN_HASH contains invalid hex characters".to_string())?;
    let arr: [u8; 32] = decoded
        .try_into()
        .map_err(|_| "WP_RELAY_TOKEN_HASH must decode to 32 bytes".to_string())?;
    Ok(arr)
}
