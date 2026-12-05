use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use axum::extract::State;
use axum::Json;
use serde::{Deserialize, Serialize};
use wp_core::dto::common::HubEvent;

use crate::state::AppState;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OmarchyThemeResponse {
    pub available: bool,
    pub theme_name: Option<String>,
    pub is_light: bool,
    pub colors: BTreeMap<String, String>,
    pub source_path: Option<String>,
}

fn is_valid_hex_color(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.first() != Some(&b'#') || (bytes.len() != 7 && bytes.len() != 9) {
        return false;
    }
    bytes[1..].iter().all(|b| b.is_ascii_hexdigit())
}

fn is_valid_color_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 48
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn parse_colors_toml(raw: &str) -> BTreeMap<String, String> {
    let mut colors = BTreeMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('[') {
            continue;
        }
        let Some((raw_key, raw_rest)) = trimmed.split_once('=') else {
            continue;
        };
        let key = raw_key.trim().trim_matches('"').trim_matches('\'');
        if !is_valid_color_key(key) {
            continue;
        }
        let rest = raw_rest.trim();
        let value = if let Some(quoted) = rest.strip_prefix('"') {
            quoted.split('"').next().unwrap_or("").trim()
        } else if let Some(quoted) = rest.strip_prefix('\'') {
            quoted.split('\'').next().unwrap_or("").trim()
        } else {
            rest.split('#').next().unwrap_or("").trim()
        };
        if is_valid_hex_color(value) {
            colors.insert(key.to_string(), value.to_string());
        }
    }
    colors
}

fn hex_is_light(hex: &str) -> bool {
    let trimmed = hex.trim_start_matches('#');
    if trimmed.len() < 6 {
        return false;
    }
    let Ok(r) = u8::from_str_radix(&trimmed[0..2], 16) else {
        return false;
    };
    let Ok(g) = u8::from_str_radix(&trimmed[2..4], 16) else {
        return false;
    };
    let Ok(b) = u8::from_str_radix(&trimmed[4..6], 16) else {
        return false;
    };
    let luma = (0.299 * (r as f64) + 0.587 * (g as f64) + 0.114 * (b as f64)) / 255.0;
    luma > 0.6
}

fn resolve_omarchy_theme_dir() -> Option<PathBuf> {
    if let Ok(override_dir) = std::env::var("WP_OMARCHY_THEME_DIR") {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            let candidate = PathBuf::from(trimmed).join("omarchy/current/theme");
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    Some(home.join(".config/omarchy/current/theme"))
}

fn detect_theme_name(theme_dir: &Path) -> Option<String> {
    let name_file = theme_dir.join("theme.name");
    if let Ok(raw) = std::fs::read_to_string(&name_file) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let canonical = std::fs::canonicalize(theme_dir).ok()?;
    let base = canonical.file_name()?.to_string_lossy().trim().to_string();
    if base.is_empty() || base == "theme" {
        None
    } else {
        Some(base)
    }
}

pub fn load_omarchy_theme_from_dir(theme_dir: &Path) -> OmarchyThemeResponse {
    let colors_path = theme_dir.join("colors.toml");
    let Ok(raw) = std::fs::read_to_string(&colors_path) else {
        return OmarchyThemeResponse {
            available: false,
            theme_name: None,
            is_light: false,
            colors: BTreeMap::new(),
            source_path: None,
        };
    };
    let colors = parse_colors_toml(&raw);
    if colors.is_empty() {
        return OmarchyThemeResponse {
            available: false,
            theme_name: None,
            is_light: false,
            colors: BTreeMap::new(),
            source_path: None,
        };
    }

    let is_light = theme_dir.join("light.mode").exists()
        || colors.get("background").is_some_and(|bg| hex_is_light(bg));

    OmarchyThemeResponse {
        available: true,
        theme_name: detect_theme_name(theme_dir),
        is_light,
        colors,
        source_path: Some(colors_path.to_string_lossy().into_owned()),
    }
}

pub async fn get_omarchy_theme() -> Json<OmarchyThemeResponse> {
    let res = match resolve_omarchy_theme_dir() {
        Some(dir) => load_omarchy_theme_from_dir(&dir),
        None => OmarchyThemeResponse {
            available: false,
            theme_name: None,
            is_light: false,
            colors: BTreeMap::new(),
            source_path: None,
        },
    };
    Json(res)
}

pub async fn notify_omarchy_theme(State(state): State<AppState>) -> Json<OmarchyThemeResponse> {
    let res = match resolve_omarchy_theme_dir() {
        Some(dir) => load_omarchy_theme_from_dir(&dir),
        None => OmarchyThemeResponse {
            available: false,
            theme_name: None,
            is_light: false,
            colors: BTreeMap::new(),
            source_path: None,
        },
    };
    let _ = state.events.send(HubEvent::ThemeChanged {
        theme_name: res.theme_name.clone(),
    });
    Json(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_omarchy_colors_toml_and_ignores_invalid_values() {
        let raw = r##"
# Tokyo Night
accent = "#7aa2f7"
background = "#1a1b26"
foreground = "#a9b1d6"
color1 = "#f7768e"
color2 = "#9ece6a"
color3 = "#e0af68"
bad_css = "url(javascript:alert(1))"
bad_hex = "#12345"
"##;
        let parsed = parse_colors_toml(raw);
        assert_eq!(parsed.get("accent").map(String::as_str), Some("#7aa2f7"));
        assert_eq!(
            parsed.get("background").map(String::as_str),
            Some("#1a1b26")
        );
        assert_eq!(parsed.get("color1").map(String::as_str), Some("#f7768e"));
        assert!(!parsed.contains_key("bad_css"));
        assert!(!parsed.contains_key("bad_hex"));
        assert!(!hex_is_light("#1a1b26"));
        assert!(hex_is_light("#eff1f5"));
    }

    #[test]
    fn loads_theme_dir_with_light_mode_marker_and_missing_dir_degrades_gracefully() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let missing = tmp.path().join("does-not-exist");
        let missing_res = load_omarchy_theme_from_dir(&missing);
        assert!(!missing_res.available);
        assert!(missing_res.colors.is_empty());

        let theme_dir = tmp.path().join("catppuccin-latte");
        std::fs::create_dir_all(&theme_dir).expect("mkdir");
        std::fs::write(
            theme_dir.join("colors.toml"),
            "background = \"#eff1f5\"\nforeground = \"#4c4f69\"\naccent = \"#1e66f5\"\n",
        )
        .expect("write colors.toml");
        std::fs::write(theme_dir.join("light.mode"), "").expect("write light.mode");

        let loaded = load_omarchy_theme_from_dir(&theme_dir);
        assert!(loaded.available);
        assert!(loaded.is_light);
        assert_eq!(loaded.theme_name.as_deref(), Some("catppuccin-latte"));
        assert_eq!(
            loaded.colors.get("accent").map(String::as_str),
            Some("#1e66f5")
        );
    }
}
