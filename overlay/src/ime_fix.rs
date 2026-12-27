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
                // 跳过高频的 0x9 (IMN_SETCANDIDATEPOS) / 0xB (IMN_SETCOMPOSITIONWINDOW) 刷屏，
                // 重点记录候选框打开/变化/关闭（0x3/0x4/0x5）与候选词数量，判断是否为游戏遮挡还是 TSF 空列表。
                if matches!(wparam, 0x0003 | 0x0004 | 0x0005 | 0x0008) {
                    let mut cand_info = String::new();
                    if matches!(wparam, 0x0004 | 0x0005) {
                        let himc = ImmGetContext(hwnd);
                        if himc != 0 {
                            let need = ImmGetCandidateListW(himc, 0, std::ptr::null_mut(), 0);
                            if need >= 24 && need <= 16384 {
                                let mut buf = vec![0u8; need as usize];
                                let got = ImmGetCandidateListW(
                                    himc,
                                    0,
                                    buf.as_mut_ptr() as *mut c_void,
                                    need,
                                );
                                if got >= 24 {
                                    let count = u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]);
                                    let sel = u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]);
                                    cand_info = format!(" cand_bytes={} count={} sel={}", got, count, sel);
                                } else {
                                    cand_info = format!(" cand_got={}", got);
                                }
                            } else {
                                cand_info = format!(" cand_need={}", need);
                            }
                            ImmReleaseContext(hwnd, himc);
                        }
                    }
                    ime_log(format!("WM_IME_NOTIFY cmd=0x{:X}{} ->DefWindowProcW", wparam, cand_info));
                }
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            WM_IME_COMPOSITION => {
                let has_res = (lparam & GCS_RESULTSTR) != 0;
                let has_comp = (lparam & GCS_COMPSTR) != 0;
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
                        if byte_len > 0 && byte_len <= 4096 {
                            let u16_len = (byte_len as usize) / 2;
                            let mut buf = vec![0u16; u16_len];
                            let got = ImmGetCompositionStringW(
                                himc,
                                GCS_RESULTSTR as u32,
                                buf.as_mut_ptr() as *mut c_void,
                                byte_len as u32,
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
                    ime_log(format!("WM_IME_COMPOSITION COMP lp=0x{:X} ->DefWindowProcW", lparam as u32));
                }
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            WM_IME_ENDCOMPOSITION => {
                GOT_COMP_RESULT.store(false, Ordering::Relaxed);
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
    CallWindowProcW(orig, hwnd, msg, wparam, lparam)
}
