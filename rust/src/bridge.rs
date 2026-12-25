use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ctw_core::{bridge_info_path, BridgeInfo, DEFAULT_BRIDGE_PORT};
use eframe::egui;
use serde_json::{json, Value};

pub struct BridgeCmd {
    pub req: Value,
    pub reply: mpsc::SyncSender<Value>,
}

pub struct BridgeHandle {
    pub port: u16,
    pub token: String,
    pub rx: mpsc::Receiver<BridgeCmd>,
    pub state: Arc<Mutex<Value>>,
    stop: Arc<AtomicBool>,
    pid: u32,
}

impl BridgeHandle {
    pub fn update_state(&self, val: Value) {
        if let Ok(mut guard) = self.state.lock() {
            *guard = val;
        }
    }
}

impl Drop for BridgeHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(p) = bridge_info_path() {
            if let Ok(txt) = fs::read_to_string(&p) {
                if let Ok(info) = serde_json::from_str::<BridgeInfo>(&txt) {
                    if info.pid == self.pid {
                        let _ = fs::remove_file(&p);
                    }
                }
            }
        }
    }
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn gen_token(pid: u32, port: u16) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x5A5A_1234);
    let seed1 = nanos ^ ((pid as u64) << 32) ^ (port as u64);
    let marker = 0u8;
    let stack_addr = (&marker as *const u8) as usize as u64;
    let a = splitmix64(seed1 ^ stack_addr);
    let b = splitmix64(a ^ nanos.rotate_left(17));
    format!("{a:016x}{b:016x}")
}

pub fn start_bridge(preferred_port: u16, ctx: egui::Context) -> Result<BridgeHandle, String> {
    let target_port = if preferred_port == 0 {
        DEFAULT_BRIDGE_PORT
    } else {
        preferred_port
    };
    let listener = TcpListener::bind(("127.0.0.1", target_port))
        .or_else(|_| TcpListener::bind(("127.0.0.1", 0)))
        .map_err(|e| format!("绑定本地桥接端口失败: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("读取本地桥接端口失败: {e}"))?
        .port();
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("设置非阻塞监听失败: {e}"))?;

    let pid = std::process::id();
    let token = gen_token(pid, port);
    let version = env!("CARGO_PKG_VERSION").to_string();

    if let Some(p) = bridge_info_path() {
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let info = BridgeInfo {
            port,
            token: token.clone(),
            pid,
            version: version.clone(),
        };
        if let Ok(s) = serde_json::to_string_pretty(&info) {
            let _ = fs::write(&p, s);
        }
    }

    let (tx, rx) = mpsc::channel::<BridgeCmd>();
    let state = Arc::new(Mutex::new(json!({
        "ok": true,
        "app": "CTW-ZHRust",
        "version": version,
        "pid": pid,
        "port": port,
    })));
    let stop = Arc::new(AtomicBool::new(false));

    let st_bg = Arc::clone(&state);
    let stop_bg = Arc::clone(&stop);
    let tok_bg = token.clone();
    let ver_bg = version;

    thread::spawn(move || {
        while !stop_bg.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _addr)) => {
                    let tx_c = tx.clone();
                    let st_c = Arc::clone(&st_bg);
                    let tok_c = tok_bg.clone();
                    let ctx_c = ctx.clone();
                    let ver_c = ver_bg.clone();
                    thread::spawn(move || {
                        handle_conn(stream, tx_c, st_c, tok_c, ctx_c, ver_c, pid, port);
                    });
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(40));
                }
                Err(_) => {
                    thread::sleep(Duration::from_millis(80));
                }
            }
        }
    });

    Ok(BridgeHandle {
        port,
        token,
        rx,
        state,
        stop,
        pid,
    })
}

fn write_http_json(stream: &mut TcpStream, status: &str, body: &Value) {
    let payload = serde_json::to_string(body).unwrap_or_else(|_| "{}".to_string());
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

fn extract_query_token(path_and_query: &str) -> Option<&str> {
    let (_, q) = path_and_query.split_once('?')?;
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == "token" {
                return Some(v);
            }
        }
    }
    None
}

fn handle_conn(
    mut stream: TcpStream,
    tx: mpsc::Sender<BridgeCmd>,
    state: Arc<Mutex<Value>>,
    expected_token: String,
    ctx: egui::Context,
    version: String,
    pid: u32,
    port: u16,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_nonblocking(false);

    let mut reader = match stream.try_clone() {
        Ok(s) => BufReader::new(s),
        Err(_) => return,
    };

    let mut req_line = String::new();
    if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
        return;
    }
    let parts: Vec<&str> = req_line.trim().split_whitespace().collect();
    if parts.len() < 2 {
        write_http_json(&mut stream, "400 Bad Request", &json!({"ok": false, "error": "malformed request"}));
        return;
    }
    let method = parts[0];
    let raw_target = parts[1];
    let path = raw_target.split('?').next().unwrap_or(raw_target);

    let mut content_len: usize = 0;
    let mut header_token: Option<String> = None;
    let mut header_bytes = 0usize;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).unwrap_or(0);
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        header_bytes += n;
        if header_bytes > 65536 {
            write_http_json(&mut stream, "431 Request Header Fields Too Large", &json!({"ok": false, "error": "headers too large"}));
            return;
        }
        if let Some((k, v)) = line.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if kl == "content-length" {
                content_len = val.parse::<usize>().unwrap_or(0);
            } else if kl == "x-ctw-token" {
                header_token = Some(val.to_string());
            }
        }
    }

    if path == "/health" && method == "GET" {
        write_http_json(
            &mut stream,
            "200 OK",
            &json!({
                "ok": true,
                "app": "CTW-ZHRust",
                "version": version,
                "pid": pid,
                "port": port
            }),
        );
        return;
    }

    let got_token = header_token
        .as_deref()
        .or_else(|| extract_query_token(raw_target));
    if got_token != Some(expected_token.as_str()) {
        write_http_json(
            &mut stream,
            "401 Unauthorized",
            &json!({"ok": false, "error": "invalid or missing X-CTW-Token"}),
        );
        return;
    }

    if path == "/state" && method == "GET" {
        let snap = state
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| json!({"ok": false, "error": "state poisoned"}));
        write_http_json(&mut stream, "200 OK", &snap);
        return;
    }

    if path == "/rpc" && method == "POST" {
        if content_len > 1024 * 1024 {
            write_http_json(
                &mut stream,
                "413 Payload Too Large",
                &json!({"ok": false, "error": "body exceeds 1MB"}),
            );
            return;
        }
        let mut body_buf = vec![0u8; content_len];
        if content_len > 0 && reader.read_exact(&mut body_buf).is_err() {
            write_http_json(
                &mut stream,
                "400 Bad Request",
                &json!({"ok": false, "error": "incomplete body"}),
            );
            return;
        }
        let req_json: Value = match serde_json::from_slice(&body_buf) {
            Ok(v) => v,
            Err(e) => {
                write_http_json(
                    &mut stream,
                    "400 Bad Request",
                    &json!({"ok": false, "error": format!("invalid json: {e}")}),
                );
                return;
            }
        };

        let (rtx, rrx) = mpsc::sync_channel::<Value>(1);
        if tx
            .send(BridgeCmd {
                req: req_json,
                reply: rtx,
            })
            .is_err()
        {
            write_http_json(
                &mut stream,
                "503 Service Unavailable",
                &json!({"ok": false, "error": "GUI bridge closed"}),
            );
            return;
        }
        ctx.request_repaint();

        match rrx.recv_timeout(Duration::from_secs(3)) {
            Ok(ans) => write_http_json(&mut stream, "200 OK", &ans),
            Err(_) => write_http_json(
                &mut stream,
                "504 Gateway Timeout",
                &json!({"ok": false, "error": "GUI response timeout"}),
            ),
        }
        return;
    }

    write_http_json(
        &mut stream,
        "404 Not Found",
        &json!({"ok": false, "error": format!("unknown endpoint: {method} {path}")}),
    );
}
