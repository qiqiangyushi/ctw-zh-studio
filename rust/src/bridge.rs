use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ctw_core::{bridge_info_path_for, BridgeInfo, DEFAULT_BRIDGE_PORT};
use eframe::egui;
use serde_json::{json, Value};

pub struct BridgeCmd {
    pub req: Value,
    pub reply: mpsc::SyncSender<Value>,
}

pub struct BridgeHandle {
    pub port: u16,
    pub token: String,
    pub space: String,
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
        if let Some(p) = bridge_info_path_for(&self.space) {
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

pub fn start_bridge(
    preferred_port: u16,
    space: &str,
    read_only: bool,
    ctx: egui::Context,
) -> Result<BridgeHandle, String> {
    let listener = if space == "qa" {
        TcpListener::bind(("127.0.0.1", 0))
    } else {
        let target_port = if preferred_port == 0 {
            DEFAULT_BRIDGE_PORT
        } else {
            preferred_port
        };
        TcpListener::bind(("127.0.0.1", target_port))
            .or_else(|_| TcpListener::bind(("127.0.0.1", 0)))
    }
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
    let space_s = space.to_string();

    if let Some(p) = bridge_info_path_for(&space_s) {
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let info = BridgeInfo {
            port,
            token: token.clone(),
            pid,
            version: version.clone(),
            space: space_s.clone(),
            read_only,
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
        "space": space_s,
        "read_only": read_only,
    })));
    let stop = Arc::new(AtomicBool::new(false));

    let st_bg = Arc::clone(&state);
    let stop_bg = Arc::clone(&stop);
    let tok_bg = token.clone();
    let ver_bg = version;
    let sp_bg = space_s.clone();

    thread::spawn(move || {
        while !stop_bg.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _addr)) => {
                    let tx_c = tx.clone();
                    let st_c = Arc::clone(&st_bg);
                    let tok_c = tok_bg.clone();
                    let ctx_c = ctx.clone();
                    let ver_c = ver_bg.clone();
                    let sp_c = sp_bg.clone();
                    thread::spawn(move || {
                        handle_conn(stream, tx_c, st_c, tok_c, ctx_c, ver_c, sp_c, read_only, pid, port);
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
        space: space_s,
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
    space: String,
    read_only: bool,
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
                "space": space,
                "read_only": read_only,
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

#[cfg(windows)]
pub fn capture_window_png(hwnd: isize, out_path: &std::path::Path) -> Result<(u32, u32), String> {
    use std::ffi::c_void;

    #[repr(C)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    struct BitmapInfoHeader {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }

    #[repr(C)]
    struct BitmapInfo {
        bmi_header: BitmapInfoHeader,
        bmi_colors: [u32; 1],
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetWindowRect(hwnd: isize, lp_rect: *mut Rect) -> i32;
        fn GetDC(hwnd: isize) -> isize;
        fn ReleaseDC(hwnd: isize, hdc: isize) -> i32;
        fn PrintWindow(hwnd: isize, hdc_blt: isize, n_flags: u32) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(hdc: isize) -> isize;
        fn DeleteDC(hdc: isize) -> i32;
        fn CreateDIBSection(
            hdc: isize,
            pbmi: *const BitmapInfo,
            usage: u32,
            ppv_bits: *mut *mut c_void,
            h_section: isize,
            offset: u32,
        ) -> isize;
        fn SelectObject(hdc: isize, h: isize) -> isize;
        fn DeleteObject(ho: isize) -> i32;
    }

    if hwnd == 0 {
        return Err("尚未获取到窗口句柄 (HWND)".to_string());
    }
    unsafe {
        let mut rect = Rect { left: 0, top: 0, right: 0, bottom: 0 };
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return Err("GetWindowRect 失败".to_string());
        }
        let w = (rect.right - rect.left).max(0) as u32;
        let h = (rect.bottom - rect.top).max(0) as u32;
        if w < 10 || h < 10 {
            return Err(format!("窗口尺寸异常或已最小化: {w}x{h}"));
        }
        let screen_dc = GetDC(0);
        if screen_dc == 0 {
            return Err("GetDC(0) 失败".to_string());
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc == 0 {
            ReleaseDC(0, screen_dc);
            return Err("CreateCompatibleDC 失败".to_string());
        }
        let bmi = BitmapInfo {
            bmi_header: BitmapInfoHeader {
                bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                bi_width: w as i32,
                bi_height: -(h as i32), // top-down DIB
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: 0, // BI_RGB
                bi_size_image: 0,
                bi_x_pels_per_meter: 0,
                bi_y_pels_per_meter: 0,
                bi_clr_used: 0,
                bi_clr_important: 0,
            },
            bmi_colors: [0],
        };
        let mut bits_ptr: *mut c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(mem_dc, &bmi, 0, &mut bits_ptr, 0, 0);
        if hbmp == 0 || bits_ptr.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(0, screen_dc);
            return Err("CreateDIBSection 失败".to_string());
        }
        let old_obj = SelectObject(mem_dc, hbmp);
        let ok = PrintWindow(hwnd, mem_dc, 2); // PW_RENDERFULLCONTENT
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        if ok != 0 {
            let src = std::slice::from_raw_parts(bits_ptr as *const u8, (w * h * 4) as usize);
            for i in (0..src.len()).step_by(4) {
                rgba[i] = src[i + 2];     // R
                rgba[i + 1] = src[i + 1]; // G
                rgba[i + 2] = src[i];     // B
                rgba[i + 3] = 255;        // A
            }
        }
        SelectObject(mem_dc, old_obj);
        DeleteObject(hbmp);
        DeleteDC(mem_dc);
        ReleaseDC(0, screen_dc);
        if ok == 0 {
            return Err("PrintWindow 截图失败".to_string());
        }
        if let Some(parent) = out_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let img = image::RgbaImage::from_raw(w, h, rgba)
            .ok_or_else(|| "构造 RGBA 图像失败".to_string())?;
        img.save(out_path)
            .map_err(|e| format!("保存 PNG 失败: {e}"))?;
        Ok((w, h))
    }
}

#[cfg(not(windows))]
pub fn capture_window_png(_hwnd: isize, _out_path: &std::path::Path) -> Result<(u32, u32), String> {
    Err("当前平台暂不支持原生窗口截图".to_string())
}
