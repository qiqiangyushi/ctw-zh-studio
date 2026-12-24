use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::PathBuf;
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

/// Mirror format matching gh-proxy.org nodes.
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

#[derive(Clone, Debug)]
pub enum DownloadMsg {
    Progress { downloaded: u64, total: u64 },
    Done { path: PathBuf },
    Failed(String),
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

fn fetch_latest_json() -> Result<serde_json::Value, String> {
    let ureq_res = ureq::get(API_LATEST_URL)
        .set("User-Agent", "CTW-ZHRust")
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())
        .and_then(|resp| resp.into_json::<serde_json::Value>().map_err(|e| e.to_string()));
    if ureq_res.is_ok() {
        return ureq_res;
    }

    // Fallback to Windows curl.exe (uses Schannel + system proxy settings automatically)
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        if let Ok(out) = std::process::Command::new("curl.exe")
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-fsSL",
                "--connect-timeout",
                "10",
                "--max-time",
                "15",
                "-H",
                "User-Agent: CTW-ZHRust",
                "-H",
                "Accept: application/vnd.github+json",
                API_LATEST_URL,
            ])
            .output()
        {
            if out.status.success() {
                if let Ok(text) = String::from_utf8(out.stdout) {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                        return Ok(v);
                    }
                }
            }
        }
    }

    ureq_res
}

pub fn check_latest_async() -> Receiver<UpdateResult> {
    let (tx, rx) = mpsc::channel();
    let cur = env!("CARGO_PKG_VERSION").to_string();
    thread::spawn(move || {
        let res = (|| -> Result<UpdateResult, String> {
            let json = fetch_latest_json()?;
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

/// Silently download CTW-ZHRust.exe to %TEMP% with live progress & PE header verification.
pub fn download_exe_async(url: String) -> Receiver<DownloadMsg> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let res = (|| -> Result<PathBuf, String> {
            let resp = ureq::get(&url)
                .set("User-Agent", "CTW-ZHRust")
                .call()
                .map_err(|e| format!("下载请求失败: {e}"))?;
            let total = resp
                .header("content-length")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let dst = std::env::temp_dir().join("CTW-ZHRust-update.exe");
            let mut file = File::create(&dst).map_err(|e| format!("创建临时文件失败: {e}"))?;
            let mut reader = resp.into_reader();
            let mut buf = [0u8; 32 * 1024];
            let mut downloaded = 0u64;
            let mut first_bytes = [0u8; 2];
            let mut got_magic = false;

            loop {
                let n = reader.read(&mut buf).map_err(|e| format!("读取流失败: {e}"))?;
                if n == 0 {
                    break;
                }
                if !got_magic && n >= 2 {
                    first_bytes.copy_from_slice(&buf[..2]);
                    got_magic = true;
                }
                file.write_all(&buf[..n]).map_err(|e| format!("写入失败: {e}"))?;
                downloaded += n as u64;
                let _ = tx.send(DownloadMsg::Progress { downloaded, total });
            }
            drop(file);

            if downloaded < 500_000 || first_bytes != *b"MZ" {
                let _ = fs::remove_file(&dst);
                return Err("下载到的文件不是有效 EXE（可能镜像节点返回了错误页，请换个节点重试）".to_string());
            }
            Ok(dst)
        })();
        match res {
            Ok(path) => {
                let _ = tx.send(DownloadMsg::Done { path });
            }
            Err(e) => {
                let _ = tx.send(DownloadMsg::Failed(e));
            }
        }
    });
    rx
}

/// Replace the running EXE via a tiny detached .cmd helper and relaunch automatically.
pub fn apply_downloaded_update(new_exe: &PathBuf) -> Result<(), String> {
    let cur_exe = std::env::current_exe().map_err(|e| format!("无法获取当前程序路径: {e}"))?;
    let bat_path = std::env::temp_dir().join("ctw_zhrust_apply_update.cmd");
    let script = format!(
        "@echo off\r\n\
        ping -n 3 127.0.0.1 >nul\r\n\
        move /Y \"{}\" \"{}\"\r\n\
        if errorlevel 1 (\r\n\
          ping -n 3 127.0.0.1 >nul\r\n\
          move /Y \"{}\" \"{}\"\r\n\
        )\r\n\
        start \"\" \"{}\"\r\n\
        del \"%~f0\"\r\n",
        new_exe.display(),
        cur_exe.display(),
        new_exe.display(),
        cur_exe.display(),
        cur_exe.display(),
    );
    fs::write(&bat_path, script).map_err(|e| format!("写入更新脚本失败: {e}"))?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("cmd")
            .args(["/C", &bat_path.to_string_lossy()])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("启动更新器失败: {e}"))?;
    }
    Ok(())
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
