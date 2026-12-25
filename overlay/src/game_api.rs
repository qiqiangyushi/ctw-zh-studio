use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use hudhook::mh::{MH_CreateHook, MH_EnableHook, MH_STATUS};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleA;

// Byte-verified RVAs for CraftWorld.exe (Steam Build, PE32 x86)
const RVA_GAME_GET_INSTANCE: usize = 0x0020_9690;
const RVA_CHAR_LEVELS_GET_INSTANCE: usize = 0x0044_81A0;
const RVA_GAME_SET_MANA: usize = 0x0045_6B40;
const RVA_CHAR_LEVELS_ADD_EXP: usize = 0x0033_A0E0;
const RVA_DAYTIME_UPDATE: usize = 0x0037_E620;
const RVA_DAYTIME_SET_TIME: usize = 0x0037_EB30;
const RVA_MPORTAL_CLOSE: usize = 0x005E_B1E0;

// Verified offsets inside DayTime (from DayTime::Update / SetCurrentDayTime)
const OFF_DT_CURRENT_TIME: usize = 0xC0;
const OFF_DT_STATE0_END: usize = 0xC4;
const OFF_DT_CYCLE_LEN: usize = 0xD8;
const OFF_DT_STATE_IDX: usize = 0xDC;

type GetInstanceFn = unsafe extern "C" fn() -> *mut c_void;
type SetManaFn = unsafe extern "thiscall" fn(*mut c_void, f32);
type AddExpFn = unsafe extern "thiscall" fn(*mut c_void, i32);
type DayTimeUpdateFn = unsafe extern "thiscall" fn(*mut c_void, f32);
type DayTimeSetTimeFn = unsafe extern "thiscall" fn(*mut c_void, f32);
type MPortalCloseFn = unsafe extern "thiscall" fn(*mut c_void, u32);

static EXE_BASE: AtomicUsize = AtomicUsize::new(0);
static HOOKS_OK: AtomicBool = AtomicBool::new(false);

static DAYTIME_PTR: AtomicUsize = AtomicUsize::new(0);
static DAYTIME_SEEN_TICK: AtomicU32 = AtomicU32::new(0);
static RENDER_TICK: AtomicU32 = AtomicU32::new(0);

pub static FREEZE_DAYTIME: AtomicBool = AtomicBool::new(false);
pub static LOCK_PORTALS: AtomicBool = AtomicBool::new(false);
pub static PORTAL_BLOCK_COUNT: AtomicU32 = AtomicU32::new(0);

static mut ORIG_DAYTIME_UPDATE: Option<DayTimeUpdateFn> = None;
static mut ORIG_MPORTAL_CLOSE: Option<MPortalCloseFn> = None;

pub fn note_render_tick() {
    RENDER_TICK.fetch_add(1, Ordering::Relaxed);
}

fn exe_base() -> usize {
    let cur = EXE_BASE.load(Ordering::Relaxed);
    if cur != 0 {
        return cur;
    }
    let b = unsafe { GetModuleHandleA(std::ptr::null()) as usize };
    EXE_BASE.store(b, Ordering::Relaxed);
    b
}

unsafe extern "thiscall" fn hk_daytime_update(this: *mut c_void, delta: f32) {
    if !this.is_null() {
        DAYTIME_PTR.store(this as usize, Ordering::Relaxed);
        DAYTIME_SEEN_TICK.store(RENDER_TICK.load(Ordering::Relaxed), Ordering::Relaxed);
    }
    let d = if FREEZE_DAYTIME.load(Ordering::Relaxed) {
        0.0
    } else {
        delta
    };
    if let Some(orig) = ORIG_DAYTIME_UPDATE {
        orig(this, d);
    }
}

unsafe extern "thiscall" fn hk_mportal_close(this: *mut c_void, flag: u32) {
    if LOCK_PORTALS.load(Ordering::Relaxed) {
        PORTAL_BLOCK_COUNT.fetch_add(1, Ordering::Relaxed);
        return;
    }
    if let Some(orig) = ORIG_MPORTAL_CLOSE {
        orig(this, flag);
    }
}

pub fn install_game_hooks() -> Result<String, String> {
    if HOOKS_OK.load(Ordering::SeqCst) {
        return Ok("游戏 Hook 已就绪".to_string());
    }
    let base = exe_base();
    if base == 0 {
        return Err("无法获取主模块基址".to_string());
    }
    unsafe {
        let dt_target = (base + RVA_DAYTIME_UPDATE) as *mut c_void;
        let mut dt_orig: *mut c_void = std::ptr::null_mut();
        let s1 = MH_CreateHook(dt_target, hk_daytime_update as *mut c_void, &mut dt_orig);
        if s1 != MH_STATUS::MH_OK && s1 != MH_STATUS::MH_ERROR_ALREADY_CREATED {
            return Err(format!("DayTime::Update Hook 失败: {s1:?}"));
        }
        if !dt_orig.is_null() {
            ORIG_DAYTIME_UPDATE = Some(std::mem::transmute::<*mut c_void, DayTimeUpdateFn>(dt_orig));
        }
        let e1 = MH_EnableHook(dt_target);
        if e1 != MH_STATUS::MH_OK && e1 != MH_STATUS::MH_ERROR_ENABLED {
            return Err(format!("启用 DayTime::Update Hook 失败: {e1:?}"));
        }

        let mp_target = (base + RVA_MPORTAL_CLOSE) as *mut c_void;
        let mut mp_orig: *mut c_void = std::ptr::null_mut();
        let s2 = MH_CreateHook(mp_target, hk_mportal_close as *mut c_void, &mut mp_orig);
        if s2 != MH_STATUS::MH_OK && s2 != MH_STATUS::MH_ERROR_ALREADY_CREATED {
            return Err(format!("MPortal::Close Hook 失败: {s2:?}"));
        }
        if !mp_orig.is_null() {
            ORIG_MPORTAL_CLOSE = Some(std::mem::transmute::<*mut c_void, MPortalCloseFn>(mp_orig));
        }
        let e2 = MH_EnableHook(mp_target);
        if e2 != MH_STATUS::MH_OK && e2 != MH_STATUS::MH_ERROR_ENABLED {
            return Err(format!("启用 MPortal::Close Hook 失败: {e2:?}"));
        }
    }
    HOOKS_OK.store(true, Ordering::SeqCst);
    Ok(format!("已挂载 DayTime / MPortal Hook（基址 0x{base:08X}）"))
}

fn live_daytime_ptr() -> Option<*mut c_void> {
    let ptr = DAYTIME_PTR.load(Ordering::Relaxed);
    if ptr == 0 {
        return None;
    }
    let now = RENDER_TICK.load(Ordering::Relaxed);
    let seen = DAYTIME_SEEN_TICK.load(Ordering::Relaxed);
    // Avoid touching stale pointer after returning to main menu
    if now.wrapping_sub(seen) > 180 {
        return None;
    }
    Some(ptr as *mut c_void)
}

#[derive(Clone, Copy, Debug)]
pub struct DayTimeSnapshot {
    pub current: f32,
    pub day_end: f32,
    pub cycle: f32,
    pub state: i32,
}

pub fn read_daytime() -> Option<DayTimeSnapshot> {
    let ptr = live_daytime_ptr()? as usize;
    unsafe {
        let current = *((ptr + OFF_DT_CURRENT_TIME) as *const f32);
        let day_end = *((ptr + OFF_DT_STATE0_END) as *const f32);
        let cycle = *((ptr + OFF_DT_CYCLE_LEN) as *const f32);
        let state = *((ptr + OFF_DT_STATE_IDX) as *const i32);
        if !current.is_finite() || !cycle.is_finite() || cycle <= 0.0 {
            return None;
        }
        Some(DayTimeSnapshot {
            current,
            day_end,
            cycle,
            state,
        })
    }
}

pub fn set_day_or_night(to_night: bool) -> Result<String, String> {
    let Some(ptr) = live_daytime_ptr() else {
        return Err("请先进入游戏存档（尚未捕获到 DayTime 实例）".to_string());
    };
    let snap = read_daytime().ok_or_else(|| "DayTime 数据无效".to_string())?;
    let target = if to_night {
        let t = if snap.day_end > 1.0 && snap.day_end < snap.cycle {
            snap.day_end + 1.0
        } else {
            snap.cycle * 0.55
        };
        t.min((snap.cycle - 1.0).max(0.0))
    } else {
        0.0
    };
    let base = exe_base();
    unsafe {
        let f: DayTimeSetTimeFn =
            std::mem::transmute((base + RVA_DAYTIME_SET_TIME) as *const c_void);
        f(ptr, target);
    }
    Ok(if to_night {
        format!("已切换为黑夜（{target:.1}s / {:.1}s）", snap.cycle)
    } else {
        format!("已切换为白天（0.0s / {:.1}s）", snap.cycle)
    })
}

pub fn add_exp(amount: i32) -> Result<String, String> {
    if amount <= 0 {
        return Err("经验值必须大于 0".to_string());
    }
    let base = exe_base();
    if base == 0 {
        return Err("主模块基址无效".to_string());
    }
    unsafe {
        let get_cl: GetInstanceFn =
            std::mem::transmute((base + RVA_CHAR_LEVELS_GET_INSTANCE) as *const c_void);
        let inst = get_cl();
        if inst.is_null() {
            return Err("未找到 CharLevels 实例（请先进入存档）".to_string());
        }
        let add_fn: AddExpFn =
            std::mem::transmute((base + RVA_CHAR_LEVELS_ADD_EXP) as *const c_void);
        add_fn(inst, amount);
    }
    Ok(format!("已增加经验 +{amount}"))
}

pub fn set_mana(value: f32) -> Result<String, String> {
    if !value.is_finite() || value < 0.0 {
        return Err("法力值无效".to_string());
    }
    let base = exe_base();
    if base == 0 {
        return Err("主模块基址无效".to_string());
    }
    unsafe {
        let get_game: GetInstanceFn =
            std::mem::transmute((base + RVA_GAME_GET_INSTANCE) as *const c_void);
        let inst = get_game();
        if inst.is_null() {
            return Err("未找到 Game 实例（请先进入存档）".to_string());
        }
        let set_fn: SetManaFn =
            std::mem::transmute((base + RVA_GAME_SET_MANA) as *const c_void);
        set_fn(inst, value);
    }
    Ok(format!("已设置法力为 {value:.0}"))
}
