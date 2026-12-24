use std::sync::mpsc::{self, Receiver};
use std::thread;

pub const REPO_URL: &str = "https://github.com/qiqiangyushi/ctw-zh-studio";
pub const RELEASES_URL: &str = "https://github.com/qiqiangyushi/ctw-zh-studio/releases";
const API_LATEST_URL: &str =
    "https://api.github.com/repos/qiqiangyushi/ctw-zh-studio/releases/latest";

#[derive(Clone, Copy)]
pub struct MirrorNode {
    pub label: &'static str,
    pub badge: &'static str,
    pub desc: &'static str,
    pub prefix: &'static str,
    pub recommended: bool,
}

/// Mirror format matching gh-proxy.org nodes requested by user.
pub const MIRRORS: &[MirrorNode] = &[
    MirrorNode {
        label: "cloudflare (v4)",
        badge: "主站",
        desc: "主站加速，全球高速分发",
        prefix: "https://gh-proxy.org/",
        recommended: false,
    },
    MirrorNode {
        label: "Cloudflare (v4)",
        badge: "推荐",
        desc: "优选加速服务器，仅支持 IPv4 智能解析",
        prefix: "https://v4.gh-proxy.org/",
        recommended: true,
    },
    MirrorNode {
        label: "Cloudflare (v4/v6)",
        badge: "双栈",
        desc: "优选加速服务器，支持 IPv6/IPv4 智能解析",
        prefix: "https://v6.gh-proxy.org/",
        recommended: false,
    },
    MirrorNode {
        label: "自建节点 v4",
        badge: "备用",
        desc: "自建加速节点，仅支持 IPv4 网络",
        prefix: "https://cdn.gh-proxy.org/",
        recommended: false,
    },
    MirrorNode {
        label: "GitHub 直连",
        badge: "官方",
        desc: "直接从 GitHub Releases 下载",
        prefix: "",
        recommended: false,
    },
];

pub fn build_exe_url(tag: &str, mirror_idx: usize) -> String {
    let clean_tag = if tag.is_empty() {
        format!("v{}", env!("CARGO_PKG_VERSION"))
    } else if tag.starts_with('v') {
        tag.to_string()
    } else {
        format!("v{tag}")
    };
    let base = format!(
        "https://github.com/qiqiangyushi/ctw-zh-studio/releases/download/{clean_tag}/CTW-ZHRust.exe"
    );
    let prefix = MIRRORS.get(mirror_idx).map(|m| m.prefix).unwrap_or("");
    format!("{prefix}{base}")
}

#[derive(Clone, Debug)]
pub enum UpdateResult {
    UpToDate(String),
    Available { tag: String, page_url: String },
    Error(String),
}

pub fn parse_semver(tag: &str) -> (u32, u32, u32) {
    let s = tag.trim().trim_start_matches('v').trim_start_matches('V');
    let mut it = s.split('.').map(|x| {
        x.chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse::<u32>()
            .unwrap_or(0)
    });
    (it.next().unwrap_or(0), it.next().unwrap_or(0), it.next().unwrap_or(0))
}

pub fn check_latest_async() -> Receiver<UpdateResult> {
    let (tx, rx) = mpsc::channel();
    let cur = env!("CARGO_PKG_VERSION").to_string();
    thread::spawn(move || {
        let res = (|| -> Result<UpdateResult, String> {
            let resp = ureq::get(API_LATEST_URL)
                .set("User-Agent", "CTW-ZHRust")
                .set("Accept", "application/vnd.github+json")
                .call()
                .map_err(|e| e.to_string())?;
            let json: serde_json::Value = resp.into_json().map_err(|e| e.to_string())?;
            let tag = json
                .get("tag_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let page_url = json
                .get("html_url")
                .and_then(|v| v.as_str())
                .unwrap_or(RELEASES_URL)
                .to_string();
            if tag.is_empty() {
                return Err("empty tag".to_string());
            }
            if parse_semver(&tag) > parse_semver(&cur) {
                Ok(UpdateResult::Available { tag, page_url })
            } else {
                Ok(UpdateResult::UpToDate(tag))
            }
        })();
        let _ = tx.send(res.unwrap_or_else(UpdateResult::Error));
    });
    rx
}

pub fn open_url(url: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}
