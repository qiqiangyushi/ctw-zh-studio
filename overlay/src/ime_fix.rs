//! Win32 中文输入法（IME）/ 键盘语音（KEYEVENTF_UNICODE）转发补丁（纯 FFI，零新依赖）。
//! 解决 hudhook 0.9（dx11）在非 Unicode 游戏窗口下丢失 WM_IME_COMPOSITION / WM_IME_CHAR / 宽字符 WM_CHAR 的问题。
//! 仅在 AI 助手或控制台输入框聚焦时转发 >= 0x80 的字符，ASCII/Ctrl+V/回车/游戏热键与 flight_tech.dll 全部原样透传。

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;

const GWLP_WNDPROC: i32 = -4;
const WM_CHAR: u32 = 0x0102;
const WM_IME_STARTCOMPOSITION: u32 = 0x010D;
const WM_IME_ENDCOMPOSITION: u32 = 0x010E;
const WM_IME_COMPOSITION: u32 = 0x010F;
const WM_IME_SETCONTEXT: u32 = 0x0281;
const WM_IME_NOTIFY: u32 = 0x0282;
const WM_IME_CHAR: u32 = 0x0286;
const GCS_COMPSTR: isize = 0x0008;
const GCS_RESULTSTR: isize = 0x0800;
const CFS_POINT: u32 = 0x0002;
const CFS_CANDIDATEPOS: u32 = 0x0040;
const IACE_DEFAULT: u32 = 0x0010;
const ISC_SHOWUIALL: u32 = 0xC000_000F;
const MAX_IME_LOGS: u32 = 80;

#[repr(C)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct COMPOSITIONFORM {
    dw_style: u32,
    pt_current_pos: POINT,
    rc_area: RECT,
}

#[repr(C)]
struct CANDIDATEFORM {
    dw_index: u32,
    dw_style: u32,
    pt_current_pos: POINT,
    rc_area: RECT,
}

type WndProc = unsafe extern "system" fn(isize, u32, usize, isize) -> isize;
type EnumWindowsProc = unsafe extern "system" fn(isize, isize) -> i32;

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(cb: EnumWindowsProc, lparam: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn IsWindowUnicode(hwnd: isize) -> i32;
    fn GetClientRect(hwnd: isize, lp_rect: *mut RECT) -> i32;
    fn SetWindowLongW(hwnd: isize, n_index: i32, dw_new_long: isize) -> isize;
    fn CallWindowProcW(
        lp_prev_wnd_func: isize,
        hwnd: isize,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize;
    fn DefWindowProcW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcessId() -> u32;
}

#[link(name = "imm32")]
extern "system" {
    fn ImmGetContext(hwnd: isize) -> isize;
    fn ImmReleaseContext(hwnd: isize, himc: isize) -> i32;
    fn ImmAssociateContextEx(hwnd: isize, himc: isize, dw_flags: u32) -> i32;
    fn ImmGetCompositionStringW(
        himc: isize,
        dw_index: u32,
        lp_buf: *mut c_void,
        dw_buf_len: u32,
    ) -> i32;
    fn ImmGetCandidateListW(
        himc: isize,
        de_index: u32,
        lp_cand_list: *mut c_void,
        dw_buf_len: u32,
    ) -> u32;
    fn ImmSetCompositionWindow(himc: isize, lp_comp_form: *const COMPOSITIONFORM) -> i32;
    fn ImmSetCandidateWindow(himc: isize, lp_candidate: *const CANDIDATEFORM) -> i32;
}

static INSTALLED: AtomicBool = AtomicBool::new(false);
static TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
static ORIG_WNDPROC: AtomicIsize = AtomicIsize::new(0);
static INPUT_ACTIVE: AtomicBool = AtomicBool::new(false);
static GOT_COMP_RESULT: AtomicBool = AtomicBool::new(false);
static LOG_COUNT: AtomicU32 = AtomicU32::new(0);
static LAST_COMP_X: AtomicIsize = AtomicIsize::new(-10000);
static LAST_COMP_Y: AtomicIsize = AtomicIsize::new(-10000);
static PENDING_CHARS: Mutex<Vec<char>> = Mutex::new(Vec::new());

#[derive(Default, Clone)]
struct CandidateState {
    comp: String,
    items: Vec<String>,
    selection: usize,
}

static CAND_STATE: Mutex<CandidateState> = Mutex::new(CandidateState {
    comp: String::new(),
    items: Vec::new(),
    selection: 0,
});

fn clear_candidates() {
    if let Ok(mut st) = CAND_STATE.try_lock() {
        st.comp.clear();
        st.items.clear();
        st.selection = 0;
    }
}

fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    let b = buf.get(off..off + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn update_candidates_from_himc(hwnd: isize) -> String {
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc == 0 {
            return " himc=null".to_string();
        }
        let need = ImmGetCandidateListW(himc, 0, std::ptr::null_mut(), 0);
        let info = if need >= 24 && need <= 16384 {
            let mut buf = vec![0u8; need as usize];
            let got = ImmGetCandidateListW(himc, 0, buf.as_mut_ptr() as *mut c_void, need);
            if got >= 24 {
                let len = (got as usize).min(buf.len());
                let count = read_u32_le(&buf[..len], 8).unwrap_or(0) as usize;
                let sel = read_u32_le(&buf[..len], 12).unwrap_or(0) as usize;
                let page_start = read_u32_le(&buf[..len], 16).unwrap_or(0) as usize;
                let page_size = read_u32_le(&buf[..len], 20).unwrap_or(9) as usize;
                let page_len = if page_size == 0 { 9 } else { page_size.min(9) };
                let start = page_start.min(count);
                let end = start.saturating_add(page_len).min(count);
                let mut items = Vec::with_capacity(end.saturating_sub(start));
                for i in start..end {
                    let Some(off_pos) = i.checked_mul(4).and_then(|v| 24usize.checked_add(v)) else {
                        break;
                    };
                    let Some(str_off) = read_u32_le(&buf[..len], off_pos) else {
                        break;
                    };
                    let off = str_off as usize;
                    if off >= len {
                        continue;
                    }
                    let mut u16s = Vec::new();
                    let mut pos = off;
                    while pos + 1 < len {
                        let ch = u16::from_le_bytes([buf[pos], buf[pos + 1]]);
                        if ch == 0 {
                            break;
                        }
                        u16s.push(ch);
                        pos += 2;
                        if u16s.len() >= 32 {
                            break;
                        }
                    }
                    if !u16s.is_empty() {
                        items.push(String::from_utf16_lossy(&u16s));
                    }
                }
                let local_sel = sel.saturating_sub(start).min(items.len().saturating_sub(1));
                let n = items.len();
                if let Ok(mut st) = CAND_STATE.try_lock() {
                    st.items = items;
                    st.selection = local_sel;
                }
                format!(" cand_bytes={} count={} shown={} sel={}", got, count, n, sel)
            } else {
                format!(" cand_got={}", got)
            }
        } else {
            format!(" cand_need={}", need)
        };
        ImmReleaseContext(hwnd, himc);
        info
    }
}

/// 在 AI 输入框正上方用 ImGui 前景层绘制自绘拼音候选栏（彻底绕过 D3D11 全屏/无边框遮挡原生候选窗）。
pub fn draw_candidate_overlay(ui: &hudhook::imgui::Ui, anchor_x: f32, anchor_y: f32) {
    let snap = match CAND_STATE.try_lock() {
        Ok(st) if !st.items.is_empty() || !st.comp.is_empty() => st.clone(),
        _ => return,
    };
    let line_h = ui.text_line_height_with_spacing();
    let pad_x = 12.0f32;
    let pad_y = 8.0f32;
    let gap = 14.0f32;
    let labels: Vec<String> = snap
        .items
        .iter()
        .enumerate()
        .map(|(i, w)| format!("{}.{}", i + 1, w))
        .collect();
    let mut row_w = 0.0f32;
    for (i, lbl) in labels.iter().enumerate() {
        row_w += ui.calc_text_size(lbl)[0];
        if i + 1 < labels.len() {
            row_w += gap;
        }
    }
    let comp_w = if snap.comp.is_empty() {
        0.0
    } else {
        ui.calc_text_size(&snap.comp)[0]
    };
    let total_w = (row_w.max(comp_w).max(120.0) + pad_x * 2.0).min((ds_w(ui) - 16.0).max(120.0));
    let rows = (if snap.comp.is_empty() { 0 } else { 1 })
        + (if labels.is_empty() { 0 } else { 1 });
    let total_h = (rows as f32) * line_h + pad_y * 2.0;

    let ds = ui.io().display_size;
    let x0 = anchor_x.clamp(8.0, (ds[0] - total_w - 8.0).max(8.0));
    let mut y0 = anchor_y - total_h;
    if y0 < 8.0 {
        y0 = anchor_y + 44.0;
    }
    y0 = y0.clamp(8.0, (ds[1] - total_h - 8.0).max(8.0));

    let dl = ui.get_foreground_draw_list();
    let p_min = [x0, y0];
    let p_max = [x0 + total_w, y0 + total_h];
    dl.add_rect(p_min, p_max, [0.12, 0.09, 0.07, 0.96])
        .filled(true)
        .rounding(8.0)
        .build();
    dl.add_rect(p_min, p_max, [0.85, 0.50, 0.18, 0.95])
        .rounding(8.0)
        .thickness(1.5)
        .build();

    let mut cy = y0 + pad_y;
    if !snap.comp.is_empty() {
        dl.add_text([x0 + pad_x, cy], [0.98, 0.72, 0.32, 1.0], &snap.comp);
        cy += line_h;
    }
    let mut cx = x0 + pad_x;
    for (i, lbl) in labels.iter().enumerate() {
        let lw = ui.calc_text_size(lbl)[0];
        if i > 0 && cx + lw > p_max[0] - pad_x {
            break;
        }
        let col = if i == snap.selection {
            dl.add_rect(
                [cx - 4.0, cy - 1.0],
                [cx + lw + 4.0, cy + line_h - 2.0],
                [0.62, 0.34, 0.10, 0.92],
            )
            .filled(true)
            .rounding(4.0)
            .build();
            [1.0, 0.97, 0.86, 1.0]
        } else {
            [0.93, 0.91, 0.87, 1.0]
        };
        dl.add_text([cx, cy], col, lbl);
        cx += lw + gap;
    }
}

#[inline]
fn ds_w(ui: &hudhook::imgui::Ui) -> f32 {
    ui.io().display_size[0]
}

fn ime_log(msg: String) {
    let n = LOG_COUNT.fetch_add(1, Ordering::Relaxed);
    if n < MAX_IME_LOGS {
        crate::log_line(&format!("[IME#{n}] {msg}"));
    }
}

struct FindState {
    pid: u32,
    best_hwnd: isize,
    best_area: i64,
}

unsafe extern "system" fn enum_cb(hwnd: isize, lparam: isize) -> i32 {
    let st = &mut *(lparam as *mut FindState);
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid != st.pid {
        return 1;
    }
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    if GetClientRect(hwnd, &mut rc) != 0 {
        let w = (rc.right - rc.left) as i64;
        let h = (rc.bottom - rc.top) as i64;
        let area = w * h;
        if w >= 400 && h >= 300 && area > st.best_area {
            st.best_area = area;
            st.best_hwnd = hwnd;
        }
    }
    1
}

/// 在主游戏窗口上安装一次 SetWindowLongW 子类钩子（应在首几十帧后再调，确保包在 hudhook 之上）。
pub fn ensure_installed() -> bool {
    if INSTALLED.load(Ordering::Relaxed) {
        return true;
    }
    unsafe {
        let mut st = FindState {
            pid: GetCurrentProcessId(),
            best_hwnd: 0,
            best_area: 0,
        };
        EnumWindows(enum_cb, (&mut st as *mut FindState) as isize);
        if st.best_hwnd == 0 {
            return false;
        }
        let unicode = IsWindowUnicode(st.best_hwnd) != 0;
        let himc_init = ImmGetContext(st.best_hwnd);
        let has_himc = himc_init != 0;
        if himc_init != 0 {
            ImmReleaseContext(st.best_hwnd, himc_init);
        }
        let prev = SetWindowLongW(st.best_hwnd, GWLP_WNDPROC, ime_wnd_proc as WndProc as isize);
        if prev == 0 {
            return false;
        }
        TARGET_HWND.store(st.best_hwnd, Ordering::Release);
        ORIG_WNDPROC.store(prev, Ordering::Release);
        INSTALLED.store(true, Ordering::Release);
        ime_log(format!(
            "installed hwnd=0x{:X} unicode={} has_himc_init={}",
            st.best_hwnd, unicode, has_himc
        ));
        true
    }
}

pub fn set_input_active(active: bool) {
    let prev = INPUT_ACTIVE.swap(active, Ordering::Relaxed);
    if !active {
        GOT_COMP_RESULT.store(false, Ordering::Relaxed);
        LAST_COMP_X.store(-10000, Ordering::Relaxed);
        LAST_COMP_Y.store(-10000, Ordering::Relaxed);
        clear_candidates();
    }
    if active != prev {
        let hwnd = TARGET_HWND.load(Ordering::Acquire);
        let mut himc_info = String::new();
        if active && hwnd != 0 && INSTALLED.load(Ordering::Relaxed) {
            unsafe {
                let himc = ImmGetContext(hwnd);
                if himc == 0 {
                    let re = ImmAssociateContextEx(hwnd, 0, IACE_DEFAULT) != 0;
                    let himc2 = ImmGetContext(hwnd);
                    let ok2 = himc2 != 0;
                    if himc2 != 0 {
                        ImmReleaseContext(hwnd, himc2);
                    }
                    himc_info = format!(" reassociate={} himc_after={}", re, ok2);
                } else {
                    ImmReleaseContext(hwnd, himc);
                    himc_info = " himc=ok".to_string();
                }
            }
        }
        ime_log(format!("input_active={}->{}{}", prev, active, himc_info));
    }
}

/// 将拼音组合框与候选框定位到输入框附近（仅坐标变化 >=2px 时调用一次，避免每帧触发 IMN_SETCANDIDATEPOS 打断候选框）。
pub fn set_composition_pos(x: f32, y: f32) {
    if !INSTALLED.load(Ordering::Relaxed) {
        return;
    }
    let hwnd = TARGET_HWND.load(Ordering::Acquire);
    if hwnd == 0 {
        return;
    }
    let ix = x.max(0.0) as isize;
    let iy = y.max(0.0) as isize;
    let lx = LAST_COMP_X.load(Ordering::Relaxed);
    let ly = LAST_COMP_Y.load(Ordering::Relaxed);
    if (ix - lx).abs() < 2 && (iy - ly).abs() < 2 {
        return;
    }
    LAST_COMP_X.store(ix, Ordering::Relaxed);
    LAST_COMP_Y.store(iy, Ordering::Relaxed);
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc != 0 {
            let rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            let cf = COMPOSITIONFORM {
                dw_style: CFS_POINT,
                pt_current_pos: POINT { x: ix as i32, y: iy as i32 },
                rc_area: RECT { left: rc.left, top: rc.top, right: rc.right, bottom: rc.bottom },
            };
            ImmSetCompositionWindow(himc, &cf);
            let cand = CANDIDATEFORM {
                dw_index: 0,
                dw_style: CFS_CANDIDATEPOS,
                pt_current_pos: POINT { x: ix as i32, y: (iy + 32) as i32 },
                rc_area: rc,
            };
            ImmSetCandidateWindow(himc, &cand);
            ImmReleaseContext(hwnd, himc);
        }
    }
}

/// 每帧把捕获到的中文字符直接喂给 Dear ImGui IO（imgui-rs 0.9 的 Ui 不暴露 io_mut）。
pub fn drain_chars() {
    if let Ok(mut q) = PENDING_CHARS.try_lock() {
        if q.is_empty() {
            return;
        }
        unsafe {
            let io = hudhook::imgui::sys::igGetIO();
            if !io.is_null() {
                for ch in q.drain(..) {
                    hudhook::imgui::sys::ImGuiIO_AddInputCharacter(io, ch as u32);
                }
            } else {
                q.clear();
            }
        }
    }
}

fn push_non_ascii_str(s: &str) -> usize {
    let mut pushed = 0usize;
    if let Ok(mut q) = PENDING_CHARS.try_lock() {
        if q.len() > 256 {
            q.clear();
        }
        for ch in s.chars() {
            if (ch as u32) >= 0x80 && !ch.is_control() {
                q.push(ch);
                pushed += 1;
            }
        }
    }
    pushed
}

unsafe extern "system" fn ime_wnd_proc(
    hwnd: isize,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let orig = ORIG_WNDPROC.load(Ordering::Acquire);
    let active = INPUT_ACTIVE.load(Ordering::Relaxed);

    if msg == WM_IME_SETCONTEXT {
        if active {
            let new_lp = if wparam != 0 {
                lparam | (ISC_SHOWUIALL as isize)
            } else {
                lparam
            };
            ime_log(format!(
                "WM_IME_SETCONTEXT active=true wp={} lp=0x{:X}->0x{:X} ->DefWindowProcW",
                wparam, lparam as u32, new_lp as u32
            ));
            return DefWindowProcW(hwnd, msg, wparam, new_lp);
        } else if LOG_COUNT.load(Ordering::Relaxed) < 12 {
            ime_log(format!(
                "WM_IME_SETCONTEXT active=false wp={} lp=0x{:X}",
                wparam, lparam as u32
            ));
        }
    }

    if active {
        match msg {
            WM_IME_STARTCOMPOSITION => {
                ime_log("WM_IME_STARTCOMPOSITION ->DefWindowProcW".to_string());
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            WM_IME_NOTIFY => {
                // 实际 Win32 常量：0x3=IMN_CHANGECANDIDATE，0x4=IMN_CLOSECANDIDATE，0x5=IMN_OPENCANDIDATE。
                match wparam {
                    0x0003 | 0x0005 => {
                        let cand_info = update_candidates_from_himc(hwnd);
                        ime_log(format!("WM_IME_NOTIFY cmd=0x{:X}{}", wparam, cand_info));
                    }
                    0x0004 => {
                        clear_candidates();
                        ime_log("WM_IME_NOTIFY cmd=0x4 CLOSECANDIDATE".to_string());
                    }
                    0x0008 => {
                        ime_log("WM_IME_NOTIFY cmd=0x8 SETOPENSTATUS".to_string());
                    }
                    _ => {}
                }
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            WM_IME_COMPOSITION => {
                let has_res = (lparam & GCS_RESULTSTR) != 0;
                let has_comp = (lparam & GCS_COMPSTR) != 0;
                if has_comp {
                    let himc = ImmGetContext(hwnd);
                    if himc != 0 {
                        let clen = ImmGetCompositionStringW(
                            himc,
                            GCS_COMPSTR as u32,
                            std::ptr::null_mut(),
                            0,
                        );
                        if clen >= 2 && clen <= 1024 {
                            let mut cbuf = vec![0u16; (clen as usize) / 2];
                            let byte_cap = (cbuf.len() * 2) as u32;
                            let cgot = ImmGetCompositionStringW(
                                himc,
                                GCS_COMPSTR as u32,
                                cbuf.as_mut_ptr() as *mut c_void,
                                byte_cap,
                            );
                            if cgot > 0 {
                                let valid = (cgot as usize / 2).min(cbuf.len());
                                let comp_text = String::from_utf16_lossy(&cbuf[..valid]);
                                if let Ok(mut st) = CAND_STATE.try_lock() {
                                    st.comp = comp_text;
                                }
                            }
                        }
                        ImmReleaseContext(hwnd, himc);
                    }
                    let _ = update_candidates_from_himc(hwnd);
                }
                if has_res {
                    let himc = ImmGetContext(hwnd);
                    let mut byte_len = -1;
                    let mut pushed = 0usize;
                    if himc != 0 {
                        byte_len = ImmGetCompositionStringW(
                            himc,
                            GCS_RESULTSTR as u32,
                            std::ptr::null_mut(),
                            0,
                        );
                        if byte_len >= 2 && byte_len <= 4096 {
                            let u16_len = (byte_len as usize) / 2;
                            let mut buf = vec![0u16; u16_len];
                            let byte_cap = (buf.len() * 2) as u32;
                            let got = ImmGetCompositionStringW(
                                himc,
                                GCS_RESULTSTR as u32,
                                buf.as_mut_ptr() as *mut c_void,
                                byte_cap,
                            );
                            if got > 0 {
                                let valid_len = (got as usize / 2).min(buf.len());
                                let text = String::from_utf16_lossy(&buf[..valid_len]);
                                pushed = push_non_ascii_str(&text);
                                GOT_COMP_RESULT.store(true, Ordering::Relaxed);
                            }
                        }
                        ImmReleaseContext(hwnd, himc);
                    }
                    if !has_comp {
                        clear_candidates();
                    }
                    ime_log(format!(
                        "WM_IME_COMPOSITION RES lp=0x{:X} himc={} bytes={} pushed={} comp={}",
                        lparam as u32, himc != 0, byte_len, pushed, has_comp
                    ));
                    if has_comp {
                        return DefWindowProcW(hwnd, msg, wparam, lparam & !GCS_RESULTSTR);
                    }
                    return 0;
                }
                if has_comp {
                    ime_log(format!("WM_IME_COMPOSITION COMP lp=0x{:X}", lparam as u32));
                }
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            WM_IME_ENDCOMPOSITION => {
                GOT_COMP_RESULT.store(false, Ordering::Relaxed);
                clear_candidates();
                ime_log("WM_IME_ENDCOMPOSITION ->DefWindowProcW".to_string());
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            WM_IME_CHAR => {
                let skipped = GOT_COMP_RESULT.load(Ordering::Relaxed);
                ime_log(format!(
                    "WM_IME_CHAR code=0x{:X} skipped={}",
                    wparam as u32, skipped
                ));
                if !skipped {
                    if let Some(ch) = char::from_u32(wparam as u32) {
                        if (ch as u32) >= 0x80 && !ch.is_control() {
                            if let Ok(mut q) = PENDING_CHARS.try_lock() {
                                if q.len() < 256 {
                                    q.push(ch);
                                }
                            }
                        }
                    }
                }
                return 0;
            }
            WM_CHAR if (wparam as u32) >= 0x80 => {
                ime_log(format!("WM_CHAR code=0x{:X}", wparam as u32));
                if let Some(ch) = char::from_u32(wparam as u32) {
                    if !ch.is_control() {
                        if let Ok(mut q) = PENDING_CHARS.try_lock() {
                            if q.len() < 256 {
                                q.push(ch);
                            }
                        }
                    }
                }
                return 0;
            }
            _ => {}
        }
    }
    if orig == 0 {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    CallWindowProcW(orig, hwnd, msg, wparam, lparam)
}
