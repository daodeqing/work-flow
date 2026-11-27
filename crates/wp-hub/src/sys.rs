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
