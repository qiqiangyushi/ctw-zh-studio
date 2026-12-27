//! Win32 中文输入法（IME）/ 键盘语音（KEYEVENTF_UNICODE）转发补丁（纯 FFI，零新依赖）。
//! 解决 hudhook 0.9（dx11）在非 Unicode 游戏窗口下丢失 WM_IME_COMPOSITION / WM_IME_CHAR / 宽字符 WM_CHAR 的问题。
//! 仅在 AI 助手或控制台输入框聚焦时转发 >= 0x80 的字符，ASCII/Ctrl+V/回车/游戏热键与 flight_tech.dll 全部原样透传。

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;

const GWLP_WNDPROC: i32 = -4;
const WM_CHAR: u32 = 0x0102;
const WM_IME_COMPOSITION: u32 = 0x010F;
const WM_IME_ENDCOMPOSITION: u32 = 0x010E;
const WM_IME_CHAR: u32 = 0x0286;
const GCS_RESULTSTR: isize = 0x0800;
const CFS_POINT: u32 = 0x0002;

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

type WndProc = unsafe extern "system" fn(isize, u32, usize, isize) -> isize;
type EnumWindowsProc = unsafe extern "system" fn(isize, isize) -> i32;

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(cb: EnumWindowsProc, lparam: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn GetClientRect(hwnd: isize, lp_rect: *mut RECT) -> i32;
    fn SetWindowLongW(hwnd: isize, n_index: i32, dw_new_long: isize) -> isize;
    fn CallWindowProcW(
        lp_prev_wnd_func: isize,
        hwnd: isize,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcessId() -> u32;
}

#[link(name = "imm32")]
extern "system" {
    fn ImmGetContext(hwnd: isize) -> isize;
    fn ImmReleaseContext(hwnd: isize, himc: isize) -> i32;
    fn ImmGetCompositionStringW(
        himc: isize,
        dw_index: u32,
        lp_buf: *mut c_void,
        dw_buf_len: u32,
    ) -> i32;
    fn ImmSetCompositionWindow(himc: isize, lp_comp_form: *const COMPOSITIONFORM) -> i32;
}

static INSTALLED: AtomicBool = AtomicBool::new(false);
static TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
static ORIG_WNDPROC: AtomicIsize = AtomicIsize::new(0);
static INPUT_ACTIVE: AtomicBool = AtomicBool::new(false);
static GOT_COMP_RESULT: AtomicBool = AtomicBool::new(false);
static PENDING_CHARS: Mutex<Vec<char>> = Mutex::new(Vec::new());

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
        let prev = SetWindowLongW(st.best_hwnd, GWLP_WNDPROC, ime_wnd_proc as WndProc as isize);
        if prev == 0 {
            return false;
        }
        TARGET_HWND.store(st.best_hwnd, Ordering::Release);
        ORIG_WNDPROC.store(prev, Ordering::Release);
        INSTALLED.store(true, Ordering::Release);
        true
    }
}

pub fn set_input_active(active: bool) {
    INPUT_ACTIVE.store(active, Ordering::Relaxed);
    if !active {
        GOT_COMP_RESULT.store(false, Ordering::Relaxed);
    }
}

/// 将拼音候选框跟随移动到输入框附近。
pub fn set_composition_pos(x: f32, y: f32) {
    if !INSTALLED.load(Ordering::Relaxed) {
        return;
    }
    let hwnd = TARGET_HWND.load(Ordering::Acquire);
    if hwnd == 0 {
        return;
    }
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc != 0 {
            let cf = COMPOSITIONFORM {
                dw_style: CFS_POINT,
                pt_current_pos: POINT { x: x.max(0.0) as i32, y: y.max(0.0) as i32 },
                rc_area: RECT { left: 0, top: 0, right: 0, bottom: 0 },
            };
            ImmSetCompositionWindow(himc, &cf);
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

fn push_non_ascii_str(s: &str) {
    if let Ok(mut q) = PENDING_CHARS.try_lock() {
        if q.len() > 256 {
            q.clear();
        }
        for ch in s.chars() {
            if (ch as u32) >= 0x80 && !ch.is_control() {
                q.push(ch);
            }
        }
    }
}

unsafe extern "system" fn ime_wnd_proc(
    hwnd: isize,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let orig = ORIG_WNDPROC.load(Ordering::Acquire);
    if INPUT_ACTIVE.load(Ordering::Relaxed) {
        match msg {
            WM_IME_COMPOSITION if (lparam & GCS_RESULTSTR) != 0 => {
                let himc = ImmGetContext(hwnd);
                if himc != 0 {
                    let byte_len =
                        ImmGetCompositionStringW(himc, GCS_RESULTSTR as u32, std::ptr::null_mut(), 0);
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
                            push_non_ascii_str(&text);
                            GOT_COMP_RESULT.store(true, Ordering::Relaxed);
                        }
                    }
                    ImmReleaseContext(hwnd, himc);
                }
                return 0;
            }
            WM_IME_ENDCOMPOSITION => {
                GOT_COMP_RESULT.store(false, Ordering::Relaxed);
            }
            WM_IME_CHAR => {
                if !GOT_COMP_RESULT.load(Ordering::Relaxed) {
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
