//! Self-contained AI account store & direct OpenAI-compatible WinHTTP client.
//! Zero external crates (links Windows built-in `winhttp.dll` for HTTPS/TLS).
//! Accounts are saved persistently to `<game_dir>\ai_accounts.cfg` (never logged!).

use std::ffi::c_void;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

use crate::ai_bridge::{extract_json_str, json_escape};

const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x2000_0000;
const WINHTTP_ADDREQ_FLAG_REPLACE: u32 = 0x8000_0000;
const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(
        psz_agent: *const u16,
        dw_access_type: u32,
        psz_proxy: *const u16,
        psz_proxy_bypass: *const u16,
        dw_flags: u32,
    ) -> *mut c_void;
    fn WinHttpSetTimeouts(
        h_internet: *mut c_void,
        n_resolve: i32,
        n_connect: i32,
        n_send: i32,
        n_receive: i32,
    ) -> i32;
    fn WinHttpConnect(
        h_session: *mut c_void,
        pswz_server_name: *const u16,
        n_server_port: u16,
        dw_reserved: u32,
    ) -> *mut c_void;
    fn WinHttpOpenRequest(
        h_connect: *mut c_void,
        pwsz_verb: *const u16,
        pwsz_object_name: *const u16,
        pwsz_version: *const u16,
        pwsz_referrer: *const u16,
        ppwsz_accept_types: *const *const u16,
        dw_flags: u32,
    ) -> *mut c_void;
    fn WinHttpAddRequestHeaders(
        h_request: *mut c_void,
        lpsz_headers: *const u16,
        dw_headers_length: u32,
        dw_modifiers: u32,
    ) -> i32;
    fn WinHttpSendRequest(
        h_request: *mut c_void,
        lpsz_headers: *const u16,
        dw_headers_length: u32,
        lp_optional: *const c_void,
        dw_optional_length: u32,
        dw_total_length: u32,
        dw_context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(h_request: *mut c_void, lp_reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(
        h_request: *mut c_void,
        dw_info_level: u32,
        pwsz_name: *const u16,
        lp_buffer: *mut c_void,
        lpdw_buffer_length: *mut u32,
        lpdw_index: *mut u32,
    ) -> i32;
    fn WinHttpQueryDataAvailable(h_request: *mut c_void, lpdw_bytes: *mut u32) -> i32;
    fn WinHttpReadData(
        h_request: *mut c_void,
        lp_buffer: *mut c_void,
        dw_bytes_to_read: u32,
        lpdw_bytes_read: *mut u32,
    ) -> i32;
    fn WinHttpCloseHandle(h_internet: *mut c_void) -> i32;
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct HandleGuard(*mut c_void);
impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct AiAccount {
    pub label: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub is_bridge: bool,
}

impl AiAccount {
    pub fn display_tag(&self) -> String {
        if self.is_bridge {
            format!("{} (本机桥接)", self.label)
        } else {
            format!("{} ({})", self.label, self.model)
        }
    }
}

pub struct AiAuthStore {
    pub accounts: Vec<AiAccount>,
    pub active: Option<usize>,
    pub show_login: bool,
    pub show_key: bool,
    pub draft_label: String,
    pub draft_url: String,
    pub draft_key: String,
    pub draft_model: String,
    pub draft_is_bridge: bool,
    pub auth_msg: String,
}

fn store_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("ai_accounts.cfg")))
        .unwrap_or_else(|| PathBuf::from("ai_accounts.cfg"))
}

fn esc_field(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "")
}

fn unesc_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('\\') => out.push('\\'),
                Some(o) => {
                    out.push('\\');
                    out.push(o);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

impl AiAuthStore {
    pub fn load() -> Self {
        let mut accounts = Vec::new();
        let mut active: Option<usize> = None;
        if let Ok(txt) = fs::read_to_string(store_path()) {
            for line in txt.lines() {
                if let Some(rest) = line.strip_prefix("ACTIVE=") {
                    if let Ok(idx) = rest.trim().parse::<usize>() {
                        active = Some(idx);
                    }
                } else if let Some(rest) = line.strip_prefix("ACC\t") {
                    let parts: Vec<&str> = rest.split('\t').collect();
                    if parts.len() >= 5 {
                        accounts.push(AiAccount {
                            label: unesc_field(parts[0]),
                            base_url: unesc_field(parts[1]),
                            api_key: unesc_field(parts[2]),
                            model: unesc_field(parts[3]),
                            is_bridge: parts[4].trim() == "1",
                        });
                    }
                }
            }
        }
        if let Some(i) = active {
            if i >= accounts.len() {
                active = None;
            }
        }
        let show_login = active.is_none();
        Self {
            accounts,
            active,
            show_login,
            show_key: false,
            draft_label: "主账号".to_string(),
            draft_url: "https://api.deepseek.com/v1".to_string(),
            draft_key: String::new(),
            draft_model: "deepseek-chat".to_string(),
            draft_is_bridge: false,
            auth_msg: String::new(),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let mut out = String::new();
        match self.active {
            Some(i) => out.push_str(&format!("ACTIVE={i}\n")),
            None => out.push_str("ACTIVE=NONE\n"),
        }
        for a in &self.accounts {
            out.push_str(&format!(
                "ACC\t{}\t{}\t{}\t{}\t{}\n",
                esc_field(&a.label),
                esc_field(&a.base_url),
                esc_field(&a.api_key),
                esc_field(&a.model),
                if a.is_bridge { "1" } else { "0" }
            ));
        }
        fs::write(store_path(), out).map_err(|e| format!("保存账号配置失败：{e}"))
    }

    pub fn current(&self) -> Option<&AiAccount> {
        self.active.and_then(|i| self.accounts.get(i))
    }

    pub fn apply_preset(&mut self, id: u8) {
        match id {
            0 => {
                // DeepSeek
                self.draft_label = "DeepSeek".to_string();
                self.draft_url = "https://api.deepseek.com/v1".to_string();
                self.draft_model = "deepseek-chat".to_string();
                self.draft_is_bridge = false;
            }
            1 => {
                // OpenAI
                self.draft_label = "OpenAI".to_string();
                self.draft_url = "https://api.openai.com/v1".to_string();
                self.draft_model = "gpt-4o-mini".to_string();
                self.draft_is_bridge = false;
            }
            2 => {
                // 智谱 GLM
                self.draft_label = "智谱 GLM".to_string();
                self.draft_url = "https://open.bigmodel.cn/api/paas/v4".to_string();
                self.draft_model = "glm-4-flash".to_string();
                self.draft_is_bridge = false;
            }
            3 => {
                // 本机桥接
                self.draft_label = "本机桥接".to_string();
                self.draft_url = "http://127.0.0.1:18765".to_string();
                self.draft_model = "bridge".to_string();
                self.draft_is_bridge = true;
            }
            _ => {
                self.draft_label = "自定义".to_string();
                self.draft_url.clear();
                self.draft_model.clear();
                self.draft_is_bridge = false;
            }
        }
        self.auth_msg.clear();
    }

    pub fn save_and_login(&mut self) -> Result<String, String> {
        let label = self.draft_label.trim();
        let url = self.draft_url.trim().trim_end_matches('/');
        let key = self.draft_key.trim();
        let model = self.draft_model.trim();
        if label.is_empty() {
            return Err("请填写备注名".to_string());
        }
        if !self.draft_is_bridge {
            if !url.starts_with("https://") && !url.starts_with("http://") {
                return Err("接口地址需以 https:// 或 http:// 开头".to_string());
            }
            if key.is_empty() {
                return Err("请填写 API Key".to_string());
            }
            if model.is_empty() {
                return Err("请填写模型名".to_string());
            }
        }
        let acc = AiAccount {
            label: label.to_string(),
            base_url: url.to_string(),
            api_key: key.to_string(),
            model: if self.draft_is_bridge {
                "bridge".to_string()
            } else {
                model.to_string()
            },
            is_bridge: self.draft_is_bridge,
        };
        let idx = if let Some(pos) = self.accounts.iter().position(|a| a.label == acc.label) {
            self.accounts[pos] = acc;
            pos
        } else {
            self.accounts.push(acc);
            self.accounts.len() - 1
        };
        self.active = Some(idx);
        self.show_login = false;
        self.draft_key.clear();
        self.save()?;
        Ok(format!("已登录：{}", self.accounts[idx].display_tag()))
    }

    pub fn switch_to(&mut self, idx: usize) -> Result<String, String> {
        if idx >= self.accounts.len() {
            return Err("账号索引无效".to_string());
        }
        self.active = Some(idx);
        self.show_login = false;
        self.save()?;
        Ok(format!("已切换至：{}", self.accounts[idx].display_tag()))
    }

    pub fn logout(&mut self) -> Result<String, String> {
        self.active = None;
        self.show_login = true;
        self.save()?;
        Ok("已退出登录（已保存账号仍可一键切换）".to_string())
    }

    pub fn remove(&mut self, idx: usize) -> Result<String, String> {
        if idx >= self.accounts.len() {
            return Err("账号索引无效".to_string());
        }
        let removed = self.accounts.remove(idx);
        self.active = match self.active {
            Some(a) if a == idx => None,
            Some(a) if a > idx => Some(a - 1),
            other => other,
        };
        if self.active.is_none() {
            self.show_login = true;
        }
        self.save()?;
        Ok(format!("已删除账号：{}", removed.label))
    }
}

fn parse_url(base_url: &str) -> Result<(bool, String, u16, String), String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    let (secure, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("接口地址必须以 https:// 或 http:// 开头".to_string());
    };
    let (host_port, base_path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let (host, port) = match host_port.rfind(':') {
        Some(i) => {
            let p = host_port[i + 1..]
                .parse::<u16>()
                .map_err(|_| "端口号无效".to_string())?;
            (&host_port[..i], p)
        }
        None => (host_port, if secure { 443 } else { 80 }),
    };
    if host.is_empty() {
        return Err("接口域名为空".to_string());
    }
    let path = if base_path.ends_with("/chat/completions") {
        base_path.to_string()
    } else {
        format!("{base_path}/chat/completions")
    };
    Ok((secure, host.to_string(), port, path))
}

fn build_chat_body(
    model: &str,
    history: &[(String, String)],
    question: &str,
    world_state: Option<&str>,
) -> String {
    let mut sys = "你是《打造世界》(Craft The World) 游戏内中文 AI 助手，请用简洁直观的中文回答。".to_string();
    if let Some(ws) = world_state.filter(|s| !s.is_empty() && s.len() <= 8192) {
        sys.push_str("\n当前游戏画面上下文JSON：");
        sys.push_str(ws);
    }
    let mut msgs = vec![format!(
        "{{\"role\":\"system\",\"content\":\"{}\"}}",
        json_escape(&sys)
    )];
    let keep = history.len().saturating_sub(6);
    for (q, a) in &history[keep..] {
        msgs.push(format!(
            "{{\"role\":\"user\",\"content\":\"{}\"}}",
            json_escape(q)
        ));
        msgs.push(format!(
            "{{\"role\":\"assistant\",\"content\":\"{}\"}}",
            json_escape(a)
        ));
    }
    msgs.push(format!(
        "{{\"role\":\"user\",\"content\":\"{}\"}}",
        json_escape(question)
    ));
    format!(
        "{{\"model\":\"{}\",\"messages\":[{}],\"temperature\":0.6}}",
        json_escape(model),
        msgs.join(",")
    )
}

/// Sends a synchronous OpenAI-compatible HTTPS/HTTP POST via Windows WinHTTP.
/// Always call from a background worker thread, never on the D3D11 render thread.
pub fn chat_completion(
    acc: &AiAccount,
    history: &[(String, String)],
    question: &str,
    world_state: Option<&str>,
) -> Result<String, String> {
    let (secure, host, port, path) = parse_url(&acc.base_url)?;
    let body = build_chat_body(&acc.model, history, question, world_state);
    let body_bytes = body.as_bytes();

    unsafe {
        let agent = to_wide("CTW-ZH-Overlay/0.232");
        let h_sess = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        );
        if h_sess.is_null() {
            return Err("WinHttpOpen 失败".to_string());
        }
        let _sg = HandleGuard(h_sess);
        WinHttpSetTimeouts(h_sess, 5000, 8000, 15000, 35000);

        let w_host = to_wide(&host);
        let h_conn = WinHttpConnect(h_sess, w_host.as_ptr(), port, 0);
        if h_conn.is_null() {
            return Err(format!("无法连接服务器 {host}:{port}"));
        }
        let _cg = HandleGuard(h_conn);

        let verb = to_wide("POST");
        let w_path = to_wide(&path);
        let flags = if secure { WINHTTP_FLAG_SECURE } else { 0 };
        let h_req = WinHttpOpenRequest(
            h_conn,
            verb.as_ptr(),
            w_path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        );
        if h_req.is_null() {
            return Err("WinHttpOpenRequest 失败".to_string());
        }
        let _rg = HandleGuard(h_req);

        let hdrs = format!(
            "Content-Type: application/json; charset=utf-8\r\nAuthorization: Bearer {}\r\n",
            acc.api_key
        );
        let w_hdrs = to_wide(&hdrs);
        WinHttpAddRequestHeaders(
            h_req,
            w_hdrs.as_ptr(),
            u32::MAX,
            WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
        );

        let sent = WinHttpSendRequest(
            h_req,
            std::ptr::null(),
            0,
            body_bytes.as_ptr() as *const c_void,
            body_bytes.len() as u32,
            body_bytes.len() as u32,
            0,
        );
        if sent == 0 {
            return Err(format!("发送请求失败（请检查网络/接口地址 {host}）"));
        }
        if WinHttpReceiveResponse(h_req, std::ptr::null_mut()) == 0 {
            return Err("等待 AI 服务器响应超时".to_string());
        }

        let mut status: u32 = 0;
        let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            h_req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&mut status as *mut u32) as *mut c_void,
            &mut status_len,
            std::ptr::null_mut(),
        );

        let mut raw = Vec::with_capacity(4096);
        loop {
            let mut avail: u32 = 0;
            if WinHttpQueryDataAvailable(h_req, &mut avail) == 0 || avail == 0 {
                break;
            }
            let chunk = (avail as usize).min(16384);
            let mut buf = vec![0u8; chunk];
            let mut read: u32 = 0;
            if WinHttpReadData(h_req, buf.as_mut_ptr() as *mut c_void, chunk as u32, &mut read) == 0
                || read == 0
            {
                break;
            }
            raw.extend_from_slice(&buf[..read as usize]);
            if raw.len() > 256 * 1024 {
                break;
            }
        }
        let resp = String::from_utf8_lossy(&raw).into_owned();
        if status >= 400 {
            let msg = extract_json_str(&resp, "message")
                .or_else(|| extract_json_str(&resp, "error"))
                .unwrap_or_else(|| resp.chars().take(240).collect());
            return Err(format!("接口返回 HTTP {status}：{msg}"));
        }
        extract_json_str(&resp, "content")
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| format!("未解析到回复内容：{}", resp.chars().take(240).collect::<String>()))
    }
}

/// Spawns a background direct API request and writes the result into `slot`.
pub fn spawn_direct_chat(
    acc: AiAccount,
    history: Vec<(String, String)>,
    question: String,
    world_state: Option<String>,
    epoch: u64,
    slot: Arc<Mutex<Option<(u64, Result<String, String>)>>>,
) {
    thread::spawn(move || {
        let res = chat_completion(&acc, &history, &question, world_state.as_deref());
        if let Ok(mut guard) = slot.lock() {
            *guard = Some((epoch, res));
        }
    });
}
