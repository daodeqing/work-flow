use std::path::Path;
use std::process::Command;

use wp_core::dto::projects::OpenDirResponse;
use wp_core::workspace::strip_verbatim_prefix;

use crate::error::ApiError;

pub fn process_rss_bytes() -> u64 {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;

        let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let ok =
            unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
        if ok != 0 {
            counters.WorkingSetSize as u64
        } else {
            0
        }
    }

    #[cfg(target_os = "linux")]
    {
        if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
            for line in status.lines() {
                if let Some(rest) = line.strip_prefix("VmRSS:") {
                    let kb_str = rest.split_whitespace().next().unwrap_or("");
                    if let Ok(kb) = kb_str.parse::<u64>() {
                        return kb * 1024;
                    }
                }
            }
        }
        if let Ok(statm) = std::fs::read_to_string("/proc/self/statm") {
            let mut parts = statm.split_whitespace();
            let _total = parts.next();
            if let Some(res_pages) = parts.next() {
                if let Ok(pages) = res_pages.parse::<u64>() {
                    return pages * 4096;
                }
            }
        }
        0
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        0
    }
}

pub fn open_local_dir(local_path: &str, no_gui_open: bool) -> Result<OpenDirResponse, ApiError> {
    let trimmed = local_path.trim();
    if trimmed.is_empty() {
        return Err(ApiError::validation("project local_path is not set"));
    }

    let raw_path = Path::new(trimmed);
    let canon = std::fs::canonicalize(raw_path).map_err(|_| {
        ApiError::not_found(format!(
            "project local_path '{trimmed}' does not exist on disk"
        ))
    })?;
    let meta = std::fs::metadata(&canon).map_err(|_| {
        ApiError::not_found(format!("project local_path '{trimmed}' cannot be accessed"))
    })?;
    if !meta.is_dir() {
        return Err(ApiError::not_found(format!(
            "project local_path '{trimmed}' is not a directory"
        )));
    }

    let display_path = strip_verbatim_prefix(&canon);
    if no_gui_open {
        return Ok(OpenDirResponse {
            local_path: display_path,
            opened: false,
        });
    }

    spawn_dir_opener(&display_path)?;

    Ok(OpenDirResponse {
        local_path: display_path,
        opened: true,
    })
}

fn spawn_dir_opener(display_path: &str) -> Result<(), ApiError> {
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer.exe")
            .arg(display_path)
            .spawn()
            .map_err(|err| ApiError::internal(format!("failed to launch explorer.exe: {err}")))?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(display_path)
            .spawn()
            .map_err(|err| ApiError::internal(format!("failed to launch open: {err}")))?;
        Ok(())
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(display_path)
            .spawn()
            .map_err(|err| ApiError::internal(format!("failed to launch xdg-open: {err}")))?;
        Ok(())
    }
}

#[cfg(target_os = "windows")]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn configure_background_command(cmd: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = cmd;
    }
}

pub fn configure_background_tokio_command(cmd: &mut tokio::process::Command) {
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = cmd;
    }
}

pub fn open_browser_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err("only http:// and https:// URLs can be opened".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("explorer.exe");
        configure_background_command(&mut cmd);
        cmd.arg(trimmed).spawn().map_err(|err| err.to_string())?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(trimmed)
            .spawn()
            .map_err(|err| err.to_string())?;
        Ok(())
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(trimmed)
            .spawn()
            .map_err(|err| err.to_string())?;
        Ok(())
    }
}

fn env_is_truthy(name: &str) -> bool {
    std::env::var(name)
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
}

pub(crate) fn is_loopback_host(host: &str) -> bool {
    let clean = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    clean == "localhost"
        || clean == "::1"
        || clean == "127.0.0.1"
        || clean.starts_with("127.")
        || clean.ends_with(".localhost")
}

pub(crate) fn host_matches_no_proxy(host: &str, no_proxy_list: &str) -> bool {
    let target = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if target.is_empty() {
        return false;
    }
    for raw_entry in no_proxy_list.split([',', ';']) {
        let entry = raw_entry.trim().to_ascii_lowercase();
        if entry.is_empty() {
            continue;
        }
        if entry == "*" {
            return true;
        }
        if entry == "<local>" {
            if !target.contains('.') {
                return true;
            }
            continue;
        }
        let pattern = entry.split(':').next().unwrap_or(&entry);
        if let Some(prefix) = pattern.strip_suffix('*') {
            if !prefix.is_empty() && target.starts_with(prefix) {
                return true;
            }
            continue;
        }
        if let Some(suffix) = pattern.strip_prefix("*.") {
            if target == suffix || target.ends_with(&format!(".{suffix}")) {
                return true;
            }
            continue;
        }
        if let Some(suffix) = pattern.strip_prefix('.') {
            if target == suffix || target.ends_with(&format!(".{suffix}")) {
                return true;
            }
            continue;
        }
        if target == pattern || target.ends_with(&format!(".{pattern}")) {
            return true;
        }
    }
    false
}

pub(crate) fn normalize_proxy_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Some(trimmed.to_string());
    }
    if let Some(rest) = trimmed
        .strip_prefix("socks5h://")
        .or_else(|| trimmed.strip_prefix("SOCKS5H://"))
    {
        return Some(format!("socks5://{rest}"));
    }
    if let Some(rest) = trimmed
        .strip_prefix("socks5://")
        .or_else(|| trimmed.strip_prefix("SOCKS5://"))
    {
        return Some(format!("socks5://{rest}"));
    }
    if let Some(rest) = trimmed
        .strip_prefix("socks://")
        .or_else(|| trimmed.strip_prefix("SOCKS://"))
    {
        return Some(format!("socks5://{rest}"));
    }
    if trimmed.contains("://") {
        return Some(trimmed.to_string());
    }
    Some(format!("http://{trimmed}"))
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn parse_windows_proxy_server(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.contains('=') {
        return normalize_proxy_url(trimmed);
    }
    let mut https_val: Option<String> = None;
    let mut http_val: Option<String> = None;
    let mut socks_val: Option<String> = None;
    for part in trimmed.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        if val.is_empty() {
            continue;
        }
        match key.as_str() {
            "https" => https_val = normalize_proxy_url(val),
            "http" => http_val = normalize_proxy_url(val),
            "socks" | "socks5" | "socks5h" => {
                socks_val = if val.contains("://") {
                    normalize_proxy_url(val)
                } else {
                    Some(format!("socks5://{val}"))
                };
            }
            _ => {}
        }
    }
    https_val.or(http_val).or(socks_val)
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn parse_windows_internet_settings_reg(
    stdout: &str,
    target_host: &str,
) -> Option<String> {
    let mut enabled = false;
    let mut proxy_server: Option<String> = None;
    let mut proxy_override: Option<String> = None;

    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(key) = parts.next() else {
            continue;
        };
        let Some(_reg_type) = parts.next() else {
            continue;
        };
        let value = parts.collect::<Vec<_>>().join(" ");
        if value.is_empty() {
            continue;
        }
        if key.eq_ignore_ascii_case("ProxyEnable") {
            let v = value.trim().to_ascii_lowercase();
            enabled = v == "0x1" || v == "1";
        } else if key.eq_ignore_ascii_case("ProxyServer") {
            proxy_server = Some(value);
        } else if key.eq_ignore_ascii_case("ProxyOverride") {
            proxy_override = Some(value);
        }
    }

    if !enabled {
        return None;
    }
    if let Some(ref bypass) = proxy_override {
        if host_matches_no_proxy(target_host, bypass) {
            return None;
        }
    }
    proxy_server.as_deref().and_then(parse_windows_proxy_server)
}

#[cfg(target_os = "windows")]
fn detect_windows_registry_proxy(target_host: &str) -> Option<String> {
    let mut cmd = Command::new("reg");
    configure_background_command(&mut cmd);
    cmd.args([
        "query",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings",
    ]);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    parse_windows_internet_settings_reg(&text, target_host)
}

#[cfg(not(target_os = "windows"))]
fn detect_windows_registry_proxy(_target_host: &str) -> Option<String> {
    None
}

fn detect_git_global_proxy() -> Option<String> {
    for key in ["https.proxy", "http.proxy"] {
        let mut cmd = Command::new("git");
        configure_background_command(&mut cmd);
        cmd.args(["config", "--global", "--get", key]);
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                let raw = String::from_utf8_lossy(&out.stdout);
                if let Some(proxy) = normalize_proxy_url(&raw) {
                    return Some(proxy);
                }
            }
        }
    }
    None
}

fn detect_system_or_git_proxy_cached(target_host: &str) -> Option<String> {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    type ProxyCacheEntry = (Instant, String, Option<String>);
    static CACHE: OnceLock<Mutex<Option<ProxyCacheEntry>>> = OnceLock::new();
    const TTL: Duration = Duration::from_secs(15);

    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some((ts, cached_host, cached_val)) = guard.as_ref() {
            if ts.elapsed() < TTL && cached_host.eq_ignore_ascii_case(target_host) {
                return cached_val.clone();
            }
        }
    }

    let resolved = detect_windows_registry_proxy(target_host).or_else(detect_git_global_proxy);
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((Instant::now(), target_host.to_string(), resolved.clone()));
    }
    resolved
}

/// Resolves an outbound proxy URL for GitHub requests only (env -> Windows system proxy -> git proxy).
/// Never proxies loopback hosts unless explicitly requested via `WP_GITHUB_PROXY`.
pub fn detect_outbound_proxy(target_host: &str) -> Option<String> {
    let no_proxy = std::env::var("NO_PROXY")
        .or_else(|_| std::env::var("no_proxy"))
        .unwrap_or_default();

    if let Ok(explicit) = std::env::var("WP_GITHUB_PROXY") {
        if let Some(proxy) = normalize_proxy_url(&explicit) {
            if no_proxy.is_empty() || !host_matches_no_proxy(target_host, &no_proxy) {
                return Some(proxy);
            }
            return None;
        }
    }

    if is_loopback_host(target_host) {
        return None;
    }
    if !no_proxy.is_empty() && host_matches_no_proxy(target_host, &no_proxy) {
        return None;
    }

    for var in [
        "HTTPS_PROXY", // DECOUPLING_ALLOW: read-only GitHub outbound proxy lookup
        "https_proxy",
        "ALL_PROXY", // DECOUPLING_ALLOW: read-only GitHub outbound proxy lookup
        "all_proxy",
        "HTTP_PROXY", // DECOUPLING_ALLOW: read-only GitHub outbound proxy lookup
        "http_proxy",
    ] {
        if let Ok(val) = std::env::var(var) {
            if let Some(proxy) = normalize_proxy_url(&val) {
                return Some(proxy);
            }
        }
    }

    if env_is_truthy("WP_ISOLATED_CLIENTS") || env_is_truthy("WP_TEST_ISOLATE_ENV") {
        return None;
    }

    detect_system_or_git_proxy_cached(target_host)
}

/// Injects detected system proxy into a child `gh` subprocess when no proxy env var is already set,
/// so `gh auth login --web` uses the same Windows system proxy as Chrome/Edge.
pub fn apply_github_proxy_env_tokio(cmd: &mut tokio::process::Command) {
    let has_env_proxy = [
        "HTTPS_PROXY", // DECOUPLING_ALLOW: read-only check before scoping child gh CLI process
        "https_proxy",
        "ALL_PROXY", // DECOUPLING_ALLOW: read-only check before scoping child gh CLI process
        "all_proxy",
    ]
    .iter()
    .any(|k| {
        std::env::var(k)
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
    });

    if has_env_proxy && std::env::var("WP_GITHUB_PROXY").is_err() {
        return;
    }

    if let Some(proxy_url) = detect_outbound_proxy("github.com") {
        cmd.env("HTTPS_PROXY", &proxy_url); // DECOUPLING_ALLOW: scoped to gh CLI child process for GitHub OAuth
        cmd.env("HTTP_PROXY", &proxy_url); // DECOUPLING_ALLOW: scoped to gh CLI child process for GitHub OAuth
        cmd.env("ALL_PROXY", &proxy_url); // DECOUPLING_ALLOW: scoped to gh CLI child process for GitHub OAuth
        if std::env::var("NO_PROXY").is_err() && std::env::var("no_proxy").is_err() {
            cmd.env("NO_PROXY", "127.0.0.1,localhost,::1");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        host_matches_no_proxy, is_loopback_host, normalize_proxy_url,
        parse_windows_internet_settings_reg, parse_windows_proxy_server,
    };

    #[test]
    fn windows_registry_proxy_parsing_handles_single_map_and_override() {
        let reg_enabled = r#"
HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Internet Settings
    ProxyEnable    REG_DWORD    0x1
    ProxyServer    REG_SZ    127.0.0.1:7890
    ProxyOverride    REG_SZ    localhost;127.*;*.local;<local>
"#;
        assert_eq!(
            parse_windows_internet_settings_reg(reg_enabled, "github.com").as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(
            parse_windows_internet_settings_reg(reg_enabled, "127.0.0.1"),
            None
        );
        assert_eq!(
            parse_windows_internet_settings_reg(reg_enabled, "intranet.local"),
            None
        );

        let reg_disabled = r#"
    ProxyEnable    REG_DWORD    0x0
    ProxyServer    REG_SZ    127.0.0.1:7890
"#;
        assert_eq!(
            parse_windows_internet_settings_reg(reg_disabled, "github.com"),
            None
        );

        assert_eq!(
            parse_windows_proxy_server("http=127.0.0.1:7890;https=127.0.0.1:7891").as_deref(),
            Some("http://127.0.0.1:7891")
        );
        assert_eq!(
            parse_windows_proxy_server("socks=127.0.0.1:10808").as_deref(),
            Some("socks5://127.0.0.1:10808")
        );
        assert_eq!(
            normalize_proxy_url("socks5h://127.0.0.1:7891").as_deref(),
            Some("socks5://127.0.0.1:7891")
        );
        assert!(is_loopback_host("127.0.0.1"));
        assert!(is_loopback_host("localhost"));
        assert!(!is_loopback_host("github.com"));
        assert!(host_matches_no_proxy("api.github.com", "*.github.com"));
        assert!(!host_matches_no_proxy(
            "api.github.com",
            "localhost,127.0.0.1"
        ));
    }
}
