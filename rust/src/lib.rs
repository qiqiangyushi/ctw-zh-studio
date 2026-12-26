pub mod annotator;
pub mod catalog;
pub mod drops;
pub mod extras;
pub mod help;
pub mod i18n;
pub mod index;
pub mod items_mod;
pub mod profile;
pub mod save_ed;
pub mod scanner;
pub mod tweaker;
pub mod workshop;
pub mod xml_browser;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

pub(crate) fn read_utf8(path: &Path) -> Result<String, String> {
    let raw = fs::read(path).map_err(|e| format!("读取失败 {}: {e}", path.display()))?;
    let s = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&raw);
    Ok(String::from_utf8_lossy(s).to_string())
}

pub(crate) fn write_utf8_norm(path: &Path, text: &str) -> Result<(), String> {
    static HDR_RE: OnceLock<Regex> = OnceLock::new();
    let re = HDR_RE.get_or_init(|| {
        Regex::new(r#"(?i)(<\?xml[^>]*?encoding=["'])windows-1251(["'])"#).unwrap()
    });
    let out = re.replace(text, "${1}utf-8${2}");
    fs::write(path, out.as_bytes()).map_err(|e| format!("写入失败 {}: {e}", path.display()))
}

pub(crate) fn comment_ranges(s: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        if &bytes[i..i + 4] == b"<!--" {
            let end = s[i + 4..].find("-->").map_or(bytes.len(), |r| i + 4 + r + 3);
            ranges.push((i, end));
            i = end;
        } else {
            i += 1;
        }
    }
    ranges
}

pub(crate) fn in_comment(pos: usize, ranges: &[(usize, usize)]) -> bool {
    ranges.iter().any(|&(a, b)| pos >= a && pos < b)
}

pub const DEFAULT_BRIDGE_PORT: u16 = 17865;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum ThemeMode {
    Light,
    Dark,
    System,
}

impl Default for ThemeMode {
    fn default() -> Self {
        Self::System
    }
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub theme_mode: ThemeMode,
    #[serde(default)]
    pub lang: i18n::Lang,
    #[serde(default = "default_true")]
    pub auto_check_update: bool,
    #[serde(default)]
    pub mirror_idx: usize,
    #[serde(default)]
    pub known_game_dirs: Vec<String>,
    #[serde(default)]
    pub last_game_dir: Option<String>,
    #[serde(default = "default_true")]
    pub enable_mcp_bridge: bool,
    #[serde(default)]
    pub bridge_port: u16,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::System,
            lang: i18n::Lang::ZhCn,
            auto_check_update: true,
            mirror_idx: 1, // Cloudflare v4 recommended mirror
            known_game_dirs: Vec::new(),
            last_game_dir: None,
            enable_mcp_bridge: true,
            bridge_port: 0, // 0 = use DEFAULT_BRIDGE_PORT and auto-fallback if busy
        }
    }
}

pub fn app_data_dir() -> Option<PathBuf> {
    let appdata = std::env::var("APPDATA").ok()?;
    if appdata.is_empty() {
        return None;
    }
    Some(PathBuf::from(appdata).join("CTW-ZHRust"))
}

pub fn config_path() -> Option<PathBuf> {
    Some(app_data_dir()?.join("config.json"))
}

pub fn bridge_info_path() -> Option<PathBuf> {
    bridge_info_path_for("user")
}

pub fn bridge_info_path_for(space: &str) -> Option<PathBuf> {
    let fname = if space == "qa" {
        "bridge_qa.json"
    } else {
        "bridge.json"
    };
    Some(app_data_dir()?.join(fname))
}

pub fn load_config() -> AppConfig {
    if let Some(p) = config_path() {
        if let Ok(txt) = fs::read_to_string(&p) {
            if let Ok(cfg) = serde_json::from_str::<AppConfig>(&txt) {
                return cfg;
            }
        }
    }
    AppConfig::default()
}

pub fn save_config(cfg: &AppConfig) {
    if let Some(p) = config_path() {
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(cfg) {
            let _ = fs::write(&p, json);
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BridgeInfo {
    pub port: u16,
    pub token: String,
    pub pid: u32,
    pub version: String,
    #[serde(default)]
    pub space: String,
    #[serde(default)]
    pub read_only: bool,
}

pub fn read_bridge_info() -> Option<BridgeInfo> {
    read_bridge_info_for("user")
}

pub fn read_bridge_info_for(space: &str) -> Option<BridgeInfo> {
    let p = bridge_info_path_for(space)?;
    let txt = fs::read_to_string(p).ok()?;
    serde_json::from_str::<BridgeInfo>(&txt).ok()
}
