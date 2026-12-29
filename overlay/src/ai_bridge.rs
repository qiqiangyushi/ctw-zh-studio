//! 本机 AI / 配方桥接客户端（纯标准库，零新依赖，不阻塞 D3D11 渲染线程）。
//! 对接仅监听 127.0.0.1:18765 的 ctw_http_bridge.py；桥接未启动时给出中文提示，绝不卡顿或闪退。
//! 可单独测试：rustc --edition=2021 --test overlay/src/ai_bridge.rs

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const BRIDGE_ADDR: &str = "127.0.0.1:18765";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const READ_TIMEOUT: Duration = Duration::from_secs(35);
const MAX_RESP_BYTES: usize = 128 * 1024;
const MAX_DISPLAY_CHARS: usize = 3500;
const CAPTURE_HIDE_MS: u64 = 220;
const CAPTURE_DELAY_MS: u64 = 110;
const MAX_HISTORY_TURNS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeMode {
    Recipe,
    AskAi,
    AskScreen,
    ChatClear,
    VoiceStart,
    VoiceStopAsk,
    VoiceStopStt,
}

pub struct BridgeState {
    pub query: String,
    pub output: String,
    pub status: String,
    pub busy: bool,
    pub recording: bool,
    pub hide_until: Option<Instant>,
    pub history: Vec<(String, String)>,
    pub pending_question: Option<String>,
    pub auto_scroll: bool,
    last_req: Option<(BridgeMode, String)>,
    req_epoch: u64,
    pending: Arc<Mutex<Option<(u64, Result<String, String>)>>>,
}

impl BridgeState {
    pub fn new() -> Self {
        Self {
            query: String::new(),
            output: "按 V 展开/收起并锁定鼠标目标；\n按 B 录音 > 再按 B 转文字填入输入框（可改错字）> 再按 B 或回车发送；\n右上「截屏问」可选附带屏幕截图辅助识图。".to_string(),
            status: "就绪".to_string(),
            busy: false,
            recording: false,
            hide_until: None,
            history: Vec::new(),
            pending_question: None,
            auto_scroll: false,
            last_req: None,
            req_epoch: 0,
            pending: Arc::new(Mutex::new(None)),
        }
    }

    fn push_history(&mut self, q: String, a: String) {
        self.history.push((q, a));
        if self.history.len() > MAX_HISTORY_TURNS {
            let drop_n = self.history.len() - MAX_HISTORY_TURNS;
            self.history.drain(0..drop_n);
        }
        self.auto_scroll = true;
    }

    pub fn is_hidden_for_capture(&mut self) -> bool {
        if let Some(t) = self.hide_until {
            if Instant::now() < t {
                return true;
            }
            self.hide_until = None;
        }
        false
    }

    /// 每帧非阻塞轮询后台线程结果。
    pub fn poll(&mut self) {
        if !self.busy {
            return;
        }
        let res = {
            let Ok(mut guard) = self.pending.try_lock() else {
                return;
            };
            guard.take()
        };
        if let Some((epoch, res)) = res {
            if epoch != self.req_epoch {
                // 过期在途结果：已被新的清空/语音停止打断，直接丢弃并继续等待当前请求。
                return;
            }
            self.busy = false;
            let last = self.last_req.take();
            let pq = self.pending_question.take();
            match res {
                Ok(text) => {
                    match last {
                        Some((BridgeMode::VoiceStopStt, _)) => {
                            self.query = text;
                            self.status = "已转文字，可修改后再按 B 或回车发送".to_string();
                        }
                        Some((BridgeMode::ChatClear, _)) => {
                            self.history.clear();
                            self.output.clear();
                            self.status = "已清空对话".to_string();
                        }
                        Some((BridgeMode::AskAi | BridgeMode::Recipe, uq)) => {
                            let q_show = if !uq.is_empty() {
                                uq.clone()
                            } else {
                                pq.unwrap_or_default()
                            };
                            self.push_history(q_show, text.clone());
                            self.output = text;
                            if !uq.is_empty() && self.query.trim() == uq {
                                self.query.clear();
                            }
                            self.status = "已完成".to_string();
                        }
                        Some((BridgeMode::AskScreen | BridgeMode::VoiceStopAsk, uq)) => {
                            let q_show = if !uq.is_empty() {
                                uq
                            } else {
                                pq.unwrap_or_else(|| "看屏幕问 AI".to_string())
                            };
                            self.push_history(q_show, text.clone());
                            self.output = text;
                            self.status = "已完成".to_string();
                        }
                        _ => {
                            self.output = text;
                            self.status = "已完成".to_string();
                        }
                    }
                }
                Err(err) => {
                    if matches!(last, Some((BridgeMode::VoiceStopStt, _))) {
                        self.status = err;
                    } else {
                        self.output = err;
                        self.auto_scroll = true;
                        self.status = if matches!(last, Some((BridgeMode::ChatClear, _))) {
                            "清空失败（本地已清空）".to_string()
                        } else {
                            "请求失败（未卡顿）".to_string()
                        };
                    }
                }
            }
        }
    }

    /// 启动异步后台请求（不会阻塞渲染帧；AskScreen / VoiceStopAsk 先隐身 0.22s 保证截屏纯净）。
    pub fn trigger(&mut self, mode: BridgeMode, query: String) {
        self.trigger_with_world_state(mode, query, None);
    }

    pub fn trigger_with_world_state(
        &mut self,
        mode: BridgeMode,
        query: String,
        world_state: Option<String>,
    ) {
        let q = query.trim().to_string();
        let no_query_needed = matches!(
            mode,
            BridgeMode::AskScreen
                | BridgeMode::ChatClear
                | BridgeMode::VoiceStart
                | BridgeMode::VoiceStopAsk
                | BridgeMode::VoiceStopStt
        );
        if q.is_empty() && !no_query_needed {
            self.status = "请先输入关键词或问题".to_string();
            return;
        }
        if self.busy
            && !matches!(
                mode,
                BridgeMode::VoiceStopAsk | BridgeMode::VoiceStopStt | BridgeMode::ChatClear
            )
        {
            self.status = "请求处理中，请稍候…".to_string();
            return;
        }
        let user_q = if q.is_empty() { String::new() } else { q.clone() };
        let req_q = if q.is_empty() {
            "请看我当前游戏屏幕和任务栏，告诉我下一步该怎么办、先做什么、点哪里？".to_string()
        } else {
            q
        };
        if !no_query_needed {
            self.query = req_q.clone();
        }
        if mode != BridgeMode::VoiceStart {
            self.last_req = Some((mode, user_q.clone()));
        }
        self.req_epoch = self.req_epoch.wrapping_add(1);
        let epoch = self.req_epoch;
        self.busy = true;
        self.status = match mode {
            BridgeMode::Recipe => {
                self.pending_question = Some(req_q.clone());
                self.auto_scroll = true;
                self.output = "正在查本机配方…".to_string();
                "正在查本机配方…".to_string()
            }
            BridgeMode::AskAi => {
                self.pending_question = Some(req_q.clone());
                self.auto_scroll = true;
                self.output = "正在思考…".to_string();
                "正在询问 AI…".to_string()
            }
            BridgeMode::AskScreen => {
                let label = if user_q.is_empty() {
                    "看屏幕问 AI".to_string()
                } else {
                    user_q
                };
                self.pending_question = Some(label.clone());
                self.last_req = Some((mode, label));
                self.auto_scroll = true;
                self.hide_until = Some(Instant::now() + Duration::from_millis(CAPTURE_HIDE_MS));
                self.output = "已截取当前画面，正在识图分析…".to_string();
                "截屏识图中…".to_string()
            }
            BridgeMode::ChatClear => {
                self.query.clear();
                self.history.clear();
                self.output.clear();
                self.pending_question = None;
                self.recording = false;
                self.auto_scroll = false;
                "正在清空追问记忆…".to_string()
            }
            BridgeMode::VoiceStart => {
                self.recording = true;
                "录音中…再按 B 转文字".to_string()
            }
            BridgeMode::VoiceStopStt => {
                self.recording = false;
                self.pending_question = None;
                self.last_req = Some((mode, String::new()));
                "正在本地识别语音…".to_string()
            }
            BridgeMode::VoiceStopAsk => {
                self.recording = false;
                self.pending_question = Some("语音提问".to_string());
                self.last_req = Some((mode, "语音提问".to_string()));
                self.auto_scroll = true;
                self.output = "正在识别语音并结合实时世界分析…".to_string();
                "识别语音中…".to_string()
            }
        };
        let slot = Arc::clone(&self.pending);
        thread::spawn(move || {
            if matches!(mode, BridgeMode::AskScreen) {
                thread::sleep(Duration::from_millis(CAPTURE_DELAY_MS));
            }
            let res = perform_request(mode, &req_q, world_state.as_deref());
            if let Ok(mut guard) = slot.lock() {
                *guard = Some((epoch, res));
            }
        });
    }

    /// Directly sends an OpenAI-compatible HTTPS/HTTP chat completion via WinHTTP (no Python bridge required).
    pub fn trigger_direct_chat(
        &mut self,
        acc: crate::ai_auth::AiAccount,
        query: String,
        world_state: Option<String>,
    ) {
        let q = query.trim().to_string();
        if q.is_empty() {
            self.status = "请先输入问题".to_string();
            return;
        }
        if self.busy {
            self.status = "请求处理中，请稍候…".to_string();
            return;
        }
        self.req_epoch = self.req_epoch.wrapping_add(1);
        let epoch = self.req_epoch;
        self.busy = true;
        self.last_req = Some((BridgeMode::AskAi, q.clone()));
        self.pending_question = Some(q.clone());
        self.auto_scroll = true;
        self.output = format!("正在通过 {} 思考…", acc.label);
        self.status = format!("请求中（{}）…", acc.model);
        let hist = self.history.clone();
        let slot = Arc::clone(&self.pending);
        crate::ai_auth::spawn_direct_chat(acc, hist, q, world_state, epoch, slot);
    }
}

pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0x0F) as usize] as char);
            }
        }
    }
    out
}

pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out
}

/// map_drops 聚合行的纯 JSON 序列化：按最近距离升序、限量；放在本模块便于 rustc --test 独立测试。
pub fn map_drops_json_rows(
    acc: &mut Vec<(i64, String, usize, [i32; 2])>,
    limit: usize,
) -> Vec<String> {
    acc.sort_by_key(|t| t.0);
    acc.iter()
        .take(limit)
        .map(|(_d2, nm, cnt, pos)| {
            format!(
                "{{\"name\":\"{}\",\"count\":{},\"nearest\":[{},{}]}}",
                json_escape(nm),
                cnt,
                pos[0],
                pos[1]
            )
        })
        .collect()
}

fn build_http_request(mode: BridgeMode, query: &str) -> Vec<u8> {
    build_http_request_with_ws(mode, query, None)
}

fn build_http_request_with_ws(
    mode: BridgeMode,
    query: &str,
    world_state: Option<&str>,
) -> Vec<u8> {
    let ws_suffix = match world_state.filter(|s| !s.is_empty() && s.len() <= 32 * 1024) {
        Some(ws) => format!(",\"world_state\":{ws}"),
        None => String::new(),
    };
    match mode {
        BridgeMode::Recipe => {
            let path = format!("/recipe?q={}", percent_encode(query));
            format!(
                "GET {path} HTTP/1.1\r\nHost: {BRIDGE_ADDR}\r\nConnection: close\r\n\r\n"
            )
            .into_bytes()
        }
        BridgeMode::AskAi => {
            let esc = json_escape(query);
            let body = format!("{{\"question\":\"{esc}\",\"keyword\":\"{esc}\"{ws_suffix}}}");
            format!(
                "POST /ask HTTP/1.1\r\nHost: {BRIDGE_ADDR}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .into_bytes()
        }
        BridgeMode::AskScreen => {
            let esc = json_escape(query);
            let body = format!("{{\"question\":\"{esc}\",\"capture_screen\":true{ws_suffix}}}");
            format!(
                "POST /ask_screen HTTP/1.1\r\nHost: {BRIDGE_ADDR}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .into_bytes()
        }
        BridgeMode::ChatClear => format!(
            "POST /chat_clear HTTP/1.1\r\nHost: {BRIDGE_ADDR}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        )
        .into_bytes(),
        BridgeMode::VoiceStart => format!(
            "POST /voice/start HTTP/1.1\r\nHost: {BRIDGE_ADDR}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        )
        .into_bytes(),
        BridgeMode::VoiceStopAsk => {
            let body = format!("{{\"capture_screen\":false{ws_suffix}}}");
            format!(
                "POST /voice/stop_ask HTTP/1.1\r\nHost: {BRIDGE_ADDR}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .into_bytes()
        }
        BridgeMode::VoiceStopStt => format!(
            "POST /voice/stop_stt HTTP/1.1\r\nHost: {BRIDGE_ADDR}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        )
        .into_bytes(),
    }
}

pub fn parse_stt_transcript(body: &str) -> Result<String, String> {
    if body.contains("\"ok\":false") || body.contains("\"ok\": false") {
        let err = extract_json_str(body, "error").unwrap_or_else(|| "未知错误".to_string());
        return Err(format!("语音识别失败：{err}"));
    }
    let tr = extract_json_str(body, "transcript")
        .unwrap_or_default()
        .trim()
        .to_string();
    if tr.is_empty() {
        return Err("未识别到有效语音，请再按 B 重录".to_string());
    }
    Ok(tr)
}

fn split_http_body(raw: &[u8]) -> Result<(u16, String), String> {
    let sep = b"\r\n\r\n";
    let Some(pos) = raw.windows(4).position(|w| w == sep) else {
        return Err("本机桥接返回格式异常（缺少 HTTP 头分隔）。".to_string());
    };
    let head = String::from_utf8_lossy(&raw[..pos]);
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let body = String::from_utf8_lossy(&raw[pos + 4..]).to_string();
    Ok((status, body))
}

fn perform_request(mode: BridgeMode, query: &str, world_state: Option<&str>) -> Result<String, String> {
    let addr: SocketAddr = BRIDGE_ADDR
        .parse()
        .map_err(|_| "无效的本机桥接地址。".to_string())?;
    let mut stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|_| {
        "未检测到本机桥接服务（127.0.0.1:18765）。\n请先双击运行 011-McpAiBridge\\work\\start_ai_bridge.bat，再回来点查询。\n（桥接未启动不会影响游戏运行，也不会卡顿。）".to_string()
    })?;
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(CONNECT_TIMEOUT));
    let req = build_http_request_with_ws(mode, query, world_state);
    stream
        .write_all(&req)
        .map_err(|_| "发送请求到本机桥接失败。".to_string())?;

    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() >= MAX_RESP_BYTES {
                    break;
                }
            }
            Err(_) => {
                if buf.is_empty() {
                    return Err("等待本机桥接回应超时（请检查桥接窗口或 API 网络）。".to_string());
                }
                break;
            }
        }
    }
    let (status, body) = split_http_body(&buf)?;
    if status < 200 || status >= 300 {
        return Err(format!("本机桥接返回错误（HTTP {status}）：\n{}", truncate_chars(&body, 600)));
    }
    if mode == BridgeMode::VoiceStopStt {
        return parse_stt_transcript(&body);
    }
    Ok(format_bridge_response(mode, &body))
}

/// 轻量提取 JSON 字符串值（兼容转义 \n / \" / \\），避免引入 serde_json 依赖。
pub fn extract_json_str(src: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let mut rest = src;
    while let Some(kpos) = rest.find(&needle) {
        let after_key = rest[kpos + needle.len()..].trim_start();
        if let Some(after_colon) = after_key.strip_prefix(':') {
            let v = after_colon.trim_start();
            if let Some(s) = v.strip_prefix('"') {
                return parse_json_string_literal(s);
            }
        }
        rest = &rest[kpos + needle.len()..];
    }
    None
}

fn parse_json_string_literal(s: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let mut hex = String::with_capacity(4);
                    for _ in 0..4 {
                        hex.push(chars.next()?);
                    }
                    if let Ok(code) = u32::from_str_radix(&hex, 16) {
                        if let Some(ch) = char::from_u32(code) {
                            out.push(ch);
                        }
                    }
                }
                other => out.push(other),
            },
            other => out.push(other),
        }
    }
    None
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push_str("\n…（内容过长已截断）");
    out
}

/// 将桥接返回的 JSON 转为游戏内适合 22px 阅读的纯文本。
pub fn format_bridge_response(mode: BridgeMode, body: &str) -> String {
    if mode == BridgeMode::ChatClear {
        return "已清空追问记忆和上一张截图缓存。".to_string();
    }
    if mode == BridgeMode::VoiceStart {
        if body.contains("\"ok\": true") || body.contains("\"ok\":true") {
            return "正在录音…对着麦克风说完后，再点「说完发送」。".to_string();
        }
        return extract_json_str(body, "error")
            .unwrap_or_else(|| "麦克风启动失败。".to_string());
    }
    if matches!(mode, BridgeMode::AskAi | BridgeMode::AskScreen | BridgeMode::VoiceStopAsk) {
        if mode == BridgeMode::VoiceStopAsk && (body.contains("\"ok\": false") || body.contains("\"ok\":false")) {
            if let Some(err) = extract_json_str(body, "error") {
                return format!("语音识别提示：{err}");
            }
        }
        if let Some(ans) = extract_json_str(body, "content") {
            let mut out = if mode == BridgeMode::VoiceStopAsk {
                if let Some(tr) = extract_json_str(body, "transcript") {
                    format!("【你说】{tr}\n\n{ans}")
                } else {
                    ans
                }
            } else {
                ans
            };
            if mode == BridgeMode::AskAi {
                if let Some(nm) = extract_json_str(body, "name") {
                    out.push_str(&format!("\n\n【关联本机 XML】{nm}"));
                }
            }
            return truncate_chars(&out, MAX_DISPLAY_CHARS);
        }
        if let Some(reason) = extract_json_str(body, "reason") {
            let mut out = format!("【纯本地模式】未调远程 AI：{reason}\n");
            if let Some(guide) = extract_json_str(body, "guide_excerpt") {
                if !guide.trim().is_empty() {
                    out.push_str(&format!("\n【相关本机攻略 (guide.txt)】\n{guide}\n"));
                }
            }
            if !body.contains("\"match_count\": 0") && !body.contains("\"match_count\":0") {
                out.push_str("\n【本机 XML 真实证据】\n");
                out.push_str(&format_recipe_compact(body));
            }
            return truncate_chars(&out, MAX_DISPLAY_CHARS);
        }
    }
    truncate_chars(&format_recipe_compact(body), MAX_DISPLAY_CHARS)
}

fn format_recipe_compact(body: &str) -> String {
    // 尽量抽出核心可读字段；如无匹配直接展示精简 JSON。
    let mut lines = Vec::new();
    if let Some(cnt_pos) = body.find("\"match_count\"") {
        let slice = &body[cnt_pos..];
        if let Some(colon) = slice.find(':') {
            let num: String = slice[colon + 1..]
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if !num.is_empty() {
                lines.push(format!("命中配方数：{num}"));
            }
        }
    }
    if body.contains("\"unique_single_source\": true") || body.contains("\"unique_single_source\":true") {
        lines.push("⚠ 唯一来源提示：不可合成，全游戏仅 1 处掉落！".to_string());
    }
    // 摘录关键 JSON 行，去掉纯括号噪音，让 22px 面板清爽可读。
    for raw in body.lines() {
        let t = raw.trim();
        if t.is_empty() || matches!(t, "{" | "}" | "}," | "[" | "]" | "],") {
            continue;
        }
        if t.starts_with("\"total_recipes_indexed\"")
            || t.starts_with("\"query\"")
            || t.starts_with("\"match_count\"")
            || t.starts_with("\"file\"")
            || t.starts_with("\"pak\"")
        {
            continue;
        }
        let cleaned = t
            .replace("\"id\":", "ID:")
            .replace("\"name\":", "名称:")
            .replace("\"station\":", "做工台:")
            .replace("\"produce\":", "产出:")
            .replace("\"group\":", "组:")
            .replace("\"craftable\":", "可合成:")
            .replace("\"slot\":", "格:")
            .replace("\"source_id\":", "来源:")
            .replace("\"source_type\":", "类型:")
            .replace("\"drop_source_count\":", "掉落处数:")
            .replace("\"direct_drop_sources_count\":", "直接掉落处数:")
            .replace("\"ingredients\":", "材料:")
            .replace("\"non_craftable_materials\":", "不可合成原料:")
            .replace("\"direct_drop_sources_sample\":", "掉落示例:")
            .replace("\"raw\":", "原始掉落:")
            .replace(['"', ','], "")
            .trim()
            .to_string();
        if !cleaned.is_empty() && cleaned != "{" && cleaned != "}" && cleaned != "[" && cleaned != "]" {
            lines.push(cleaned);
        }
    }
    if lines.is_empty() {
        body.to_string()
    } else {
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_chinese_and_escapes_json() {
        let enc = percent_encode("钓鱼竿");
        assert!(enc.starts_with('%') && enc.contains("E9"));
        assert_eq!(percent_encode("jet_pack-1.0"), "jet_pack-1.0");
        assert_eq!(json_escape("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
    }

    #[test]
    fn builds_valid_http_requests() {
        let r = String::from_utf8(build_http_request(BridgeMode::Recipe, "jet_pack")).unwrap();
        assert!(r.starts_with("GET /recipe?q=jet_pack HTTP/1.1\r\n"));
        let a = String::from_utf8(build_http_request(BridgeMode::AskAi, "喷气背包 \"?\"")).unwrap();
        assert!(a.starts_with("POST /ask HTTP/1.1\r\n"));
        assert!(a.contains("\\\"?\\\""));
    }

    #[test]
    fn splits_http_and_parses_json_strings() {
        let (code, body) = split_http_body(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}").unwrap();
        assert_eq!(code, 200);
        assert_eq!(body, "{}");
        let j = r#"{"content":"第一行\n50% \"重点\""}"#;
        assert_eq!(extract_json_str(j, "content").unwrap(), "第一行\n50% \"重点\"");
    }

    #[test]
    fn formats_recipe_and_offline_ai_fallback() {
        let body = r#"{
  "match_count": 1,
  "results": [
    {
      "id": "alien_gun_magnetic_resonator",
      "name": "磁谐振器",
      "craftable": false,
      "unique_single_source": true
    }
  ]
}"#;
        let out = format_bridge_response(BridgeMode::Recipe, body);
        assert!(out.contains("命中配方数：1"));
        assert!(out.contains("唯一来源提示"));
        assert!(out.contains("磁谐振器"));

        let ask_body = r#"{"evidence":{"match_count":1,"results":[{"name":"喷气背包"}]},"llm":{"ok":false,"reason":"api_key_missing: 未设置密钥"}}"#;
        let out2 = format_bridge_response(BridgeMode::AskAi, ask_body);
        assert!(out2.contains("纯本地模式") && out2.contains("喷气背包"));
    }

    #[test]
    fn unicode_escape_decoded() {
        assert_eq!(extract_json_str(r#"{"name":"\u9493\u9c7c\u7aff"}"#, "name").unwrap(), "钓鱼竿");
    }

    #[test]
    fn builds_ask_screen_request_and_formats_guide() {
        let req = String::from_utf8(build_http_request(BridgeMode::AskScreen, "看当前任务")).unwrap();
        assert!(req.starts_with("POST /ask_screen HTTP/1.1\r\n"));
        assert!(req.contains("\"capture_screen\":true"));
        let body = r#"{"guide_excerpt":"先做石镐","evidence":{"match_count":0},"llm":{"ok":false,"reason":"api_key_missing"}}"#;
        let out = format_bridge_response(BridgeMode::AskScreen, body);
        assert!(out.contains("相关本机攻略") && out.contains("先做石镐"));
    }

    #[test]
    fn poll_echoes_question_and_clears_query_only_on_success() {
        let mut st = BridgeState::new();
        st.query = "喷气背包怎么做".to_string();
        st.last_req = Some((BridgeMode::AskAi, "喷气背包怎么做".to_string()));
        st.pending_question = Some("喷气背包怎么做".to_string());
        st.busy = true;
        *st.pending.lock().unwrap() = Some((st.req_epoch, Err("连接失败".to_string())));
        st.poll();
        assert_eq!(st.query, "喷气背包怎么做");
        assert_eq!(st.output, "连接失败");
        assert!(st.history.is_empty());

        st.last_req = Some((BridgeMode::AskAi, "喷气背包怎么做".to_string()));
        st.pending_question = Some("喷气背包怎么做".to_string());
        st.busy = true;
        *st.pending.lock().unwrap() = Some((st.req_epoch, Ok("先造工作台".to_string())));
        st.poll();
        assert_eq!(st.query, "");
        assert_eq!(st.output, "先造工作台");
        assert_eq!(st.history.last().unwrap(), &("喷气背包怎么做".to_string(), "先造工作台".to_string()));
        assert!(st.auto_scroll);

        st.query = "新追问".to_string();
        st.last_req = Some((BridgeMode::Recipe, "钓鱼竿".to_string()));
        st.pending_question = Some("钓鱼竿".to_string());
        st.busy = true;
        *st.pending.lock().unwrap() = Some((st.req_epoch, Ok("木棍+线".to_string())));
        st.poll();
        assert_eq!(st.query, "新追问");
        assert_eq!(st.history.len(), 2);
        assert_eq!(st.history.last().unwrap(), &("钓鱼竿".to_string(), "木棍+线".to_string()));

        st.query = "保留此句".to_string();
        st.last_req = Some((BridgeMode::AskScreen, String::new()));
        st.pending_question = None;
        st.busy = true;
        *st.pending.lock().unwrap() = Some((st.req_epoch, Ok("先点科技树".to_string())));
        st.poll();
        assert_eq!(st.query, "保留此句");
        assert_eq!(st.history.len(), 3);
        assert_eq!(st.history.last().unwrap(), &("看屏幕问 AI".to_string(), "先点科技树".to_string()));
    }

    #[test]
    fn history_keeps_multiple_turns_caps_at_20_and_clears() {
        let mut st = BridgeState::new();
        for i in 1..=22 {
            st.auto_scroll = false;
            st.last_req = Some((BridgeMode::AskAi, format!("问{}", i)));
            st.pending_question = Some(format!("问{}", i));
            st.busy = true;
        *st.pending.lock().unwrap() = Some((st.req_epoch, Ok(format!("答{}", i))));
            st.poll();
            assert!(st.auto_scroll);
        }
        assert_eq!(st.history.len(), 20);
        assert_eq!(st.history.first().unwrap(), &("问3".to_string(), "答3".to_string()));
        assert_eq!(st.history.last().unwrap(), &("问22".to_string(), "答22".to_string()));

        st.last_req = Some((BridgeMode::ChatClear, String::new()));
        st.pending_question = None;
        st.busy = true;
        *st.pending.lock().unwrap() = Some((st.req_epoch, Ok("ok".to_string())));
        st.poll();
        assert!(st.history.is_empty());
        assert!(st.output.is_empty());
        assert!(st.pending_question.is_none());
    }

    #[test]
    fn builds_world_state_field_escapes_and_drops_oversized() {
        let ws = r#"{"mouse_tile":[10,20],"hover_block":{"front":"dirt"},"map_items":[{"name":"shop_goblin","count":1,"coords":[[90,43]]}],"map_creatures":[{"name":"skeleton","count":2,"nearest":[102,44]}],"stock_nonzero":[{"id":8,"name":"stone","count":176}],"items_total":3,"items_sample_first5":[{"name":"shop_goblin","tx":90,"ty":43}],"debug_counts":{"creatures_vec_total":0}}"#;
        let raw = build_http_request_with_ws(BridgeMode::AskAi, "这是\"什么\"\n", Some(ws));
        let (hdr, body) = String::from_utf8(raw).unwrap().split_once("\r\n\r\n").map(|(h, b)| (h.to_string(), b.to_string())).unwrap();
        assert!(hdr.contains(&format!("Content-Length: {}", body.len())));
        assert!(body.contains(r#""question":"这是\"什么\"\n""#));
        assert!(body.contains(&format!("\"world_state\":{ws}")));
        assert!(body.contains("\"map_items\":[{\"name\":\"shop_goblin\",\"count\":1,\"coords\":[[90,43]]}]"));
        assert!(body.contains("\"map_creatures\":[{\"name\":\"skeleton\",\"count\":2,\"nearest\":[102,44]}]"));
        assert!(body.contains("\"stock_nonzero\":[{\"id\":8,\"name\":\"stone\",\"count\":176}]"));
        assert!(body.contains("\"debug_counts\":"));

        let raw_scr = String::from_utf8(build_http_request_with_ws(BridgeMode::AskScreen, "看屏幕", Some(ws))).unwrap();
        assert!(raw_scr.contains("\"capture_screen\":true,\"world_state\":"));

        let raw_voice = String::from_utf8(build_http_request_with_ws(BridgeMode::VoiceStopAsk, "", Some(ws))).unwrap();
        assert!(raw_voice.contains("\"capture_screen\":false,\"world_state\":"));
        let raw_voice_none = String::from_utf8(build_http_request_with_ws(BridgeMode::VoiceStopAsk, "", None)).unwrap();
        assert!(raw_voice_none.contains("\"capture_screen\":false}"));
        assert!(!raw_voice_none.contains("world_state"));

        let huge = "a".repeat(32 * 1024 + 1);
        let raw_drop = String::from_utf8(build_http_request_with_ws(BridgeMode::AskAi, "hi", Some(&huge))).unwrap();
        assert!(!raw_drop.contains("world_state"));

        let raw_none = String::from_utf8(build_http_request_with_ws(BridgeMode::AskAi, "hi", None)).unwrap();
        assert!(!raw_none.contains("world_state"));

        assert_eq!(truncate_chars("你好世界ABC", 4), "你好世界\n…（内容过长已截断）");
    }

    #[test]
    fn voice_stop_stt_builds_request_parses_transcript_and_does_not_autosend() {
        let req = String::from_utf8(build_http_request(BridgeMode::VoiceStopStt, "")).unwrap();
        assert!(req.starts_with("POST /voice/stop_stt HTTP/1.1\r\n"));
        assert!(req.ends_with("\r\n\r\n{}"));

        let tr = parse_stt_transcript(r#"{"ok":true,"transcript":"  这个门怎么开  "}"#).unwrap();
        assert_eq!(tr, "这个门怎么开");
        assert!(parse_stt_transcript(r#"{"ok":false,"error":"mic_empty"}"#).is_err());
        assert!(parse_stt_transcript(r#"{"ok":true,"transcript":"   "}"#).is_err());

        let mut st = BridgeState::new();
        st.last_req = Some((BridgeMode::VoiceStopStt, String::new()));
        st.busy = true;
        *st.pending.lock().unwrap() = Some((st.req_epoch, Ok(tr)));
        st.poll();
        assert_eq!(st.query, "这个门怎么开");
        assert!(st.history.is_empty());
        assert!(!st.busy);
    }

    #[test]
    fn chat_clear_forced_even_when_busy_or_recording() {
        let mut st = BridgeState::new();
        st.query = "在途草稿".to_string();
        st.output = "旧回答".to_string();
        st.history = vec![("旧问".to_string(), "旧答".to_string())];
        st.pending_question = Some("旧问".to_string());
        st.recording = true;
        st.busy = true;
        st.auto_scroll = true;
        st.last_req = Some((BridgeMode::AskAi, "旧问".to_string()));
        st.trigger(BridgeMode::ChatClear, String::new());
        assert!(st.query.is_empty());
        assert!(st.history.is_empty());
        assert!(st.output.is_empty());
        assert!(st.pending_question.is_none());
        assert!(!st.recording);
        assert!(!st.auto_scroll);
        assert!(st.busy);
        assert!(matches!(st.last_req, Some((BridgeMode::ChatClear, _))));
    }

    #[test]
    fn stale_inflight_result_discarded_and_current_epoch_consumed() {
        let mut st = BridgeState::new();
        st.busy = true;
        st.req_epoch = 7;
        st.last_req = Some((BridgeMode::ChatClear, String::new()));
        st.output = "旧内容".to_string();
        *st.pending.lock().unwrap() = Some((6, Ok("迟到回答".to_string())));
        st.poll();
        assert!(st.busy);
        assert_eq!(st.output, "旧内容");
        *st.pending.lock().unwrap() = Some((
            7,
            Ok("已清空追问记忆和上一张截图缓存。".to_string()),
        ));
        st.poll();
        assert!(!st.busy);
        assert!(st.history.is_empty());
        assert!(st.output.is_empty());
        assert_eq!(st.status, "已清空对话");
    }

    #[test]
    fn map_drops_json_rows_sorted_capped_and_escaped() {
        let mut acc = vec![
            (100i64, "zombie_brain".to_string(), 3usize, [42i32, 7]),
            (25, "stone".to_string(), 12, [10, 20]),
            (400, "木柴\"x\"".to_string(), 1, [5, 5]),
        ];
        let rows = map_drops_json_rows(&mut acc, 2);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0],
            "{\"name\":\"stone\",\"count\":12,\"nearest\":[10,20]}"
        );
        assert_eq!(
            rows[1],
            "{\"name\":\"zombie_brain\",\"count\":3,\"nearest\":[42,7]}"
        );
        let mut acc2 = vec![(1i64, "木柴\"x\"".to_string(), 1usize, [5, 5])];
        let rows2 = map_drops_json_rows(&mut acc2, 48);
        assert_eq!(
            rows2[0],
            "{\"name\":\"木柴\\\"x\\\"\",\"count\":1,\"nearest\":[5,5]}"
        );
    }
}
