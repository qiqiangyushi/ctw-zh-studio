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
const RVA_WORKER_ON_ATTACK: usize = 0x0085_7960;
const RVA_BATTLE_ON_ATTACK: usize = 0x002C_4F30;
const RVA_DIG_UPDATE_BUILD: usize = 0x0039_7090;
const RVA_DIG_USE_MANA: usize = 0x0039_7490;
const RVA_WORLD_PTR_GLOBAL: usize = 0x00EB_2650; // WorldInstance::m_world (World*)
const RVA_WORLD_GET_RES_COUNT: usize = 0x0089_98E0; // int __thiscall(World*, int res_id)
const RVA_WORLD_GET_RES_PTR: usize = 0x0089_9930; // CraftResource* __thiscall(World*, int res_id)
const RVA_WORLD_CHANGE_RES_COUNT: usize = 0x0088_67B0; // bool __thiscall(World*, int res_id, int delta, u8 f1, u8 f2)
const RVA_AI_MANAGER_PTR_GLOBAL: usize = 0x00E9_054C; // AIManager* (from IInstance<AIManager>::GetInstance)

// Verified offsets inside World & CraftResource (from World::GetResourcePtr / ChangeResourceCount)
const OFF_WORLD_RES_BEGIN: usize = 0x1C;
const OFF_WORLD_RES_END: usize = 0x20;
const CRAFT_RES_STRIDE: usize = 0x298;
const OFF_RES_FLAGS: usize = 0x40;
const FLAG_RES_SKIP: u32 = 0x0200_0000;

// Verified offsets inside AIManager & Worker/BattleEntity (from GetWorkersCount / GetHealt / GetHealtMax)
const OFF_AI_WORKERS_BEGIN: usize = 0x40;
const OFF_AI_WORKERS_END: usize = 0x44;
const OFF_ENTITY_HEALT: usize = 0x68;
const OFF_ENTITY_HEALT_MAX: usize = 0x6C;

// Verified offsets inside DayTime (from DayTime::Update / SetCurrentDayTime)
const OFF_DT_CURRENT_TIME: usize = 0xC0;
const OFF_DT_STATE0_END: usize = 0xC4;
const OFF_DT_CYCLE_LEN: usize = 0xD8;
const OFF_DT_STATE_IDX: usize = 0xDC;

// Verified offsets inside DigMachineEntity (from DigMachineEntity::UpdateBuild)
const OFF_DIG_STOCK_1: usize = 0x31C;
const OFF_DIG_CAP_1: usize = 0x320;
const OFF_DIG_STOCK_2: usize = 0x324;
const OFF_DIG_CAP_2: usize = 0x328;

type GetInstanceFn = unsafe extern "C" fn() -> *mut c_void;
type SetManaFn = unsafe extern "thiscall" fn(*mut c_void, f32);
type AddExpFn = unsafe extern "thiscall" fn(*mut c_void, i32);
type DayTimeUpdateFn = unsafe extern "thiscall" fn(*mut c_void, f32);
type DayTimeSetTimeFn = unsafe extern "thiscall" fn(*mut c_void, f32);
type MPortalCloseFn = unsafe extern "thiscall" fn(*mut c_void, u32);
type OnAttackFn = unsafe extern "thiscall" fn(*mut c_void, *mut c_void, f32, u32);
type DigUpdateBuildFn = unsafe extern "thiscall" fn(*mut c_void) -> u8;
type DigUseManaFn = unsafe extern "thiscall" fn(*mut c_void);
type GetResCountFn = unsafe extern "thiscall" fn(*mut c_void, i32) -> i32;
type GetResPtrFn = unsafe extern "thiscall" fn(*mut c_void, i32) -> *mut c_void;
type ChangeResCountFn = unsafe extern "thiscall" fn(*mut c_void, i32, i32, u32, u32) -> u8;

static EXE_BASE: AtomicUsize = AtomicUsize::new(0);
static HOOKS_OK: AtomicBool = AtomicBool::new(false);

static DAYTIME_PTR: AtomicUsize = AtomicUsize::new(0);
static DAYTIME_SEEN_TICK: AtomicU32 = AtomicU32::new(0);
static RENDER_TICK: AtomicU32 = AtomicU32::new(0);

pub static FREEZE_DAYTIME: AtomicBool = AtomicBool::new(false);
pub static LOCK_PORTALS: AtomicBool = AtomicBool::new(false);
pub static PORTAL_BLOCK_COUNT: AtomicU32 = AtomicU32::new(0);
pub static GOD_MODE_DWARVES: AtomicBool = AtomicBool::new(false);
pub static GOD_BLOCK_COUNT: AtomicU32 = AtomicU32::new(0);
pub static ONE_HIT_KILL: AtomicBool = AtomicBool::new(false);
pub static OHK_HIT_COUNT: AtomicU32 = AtomicU32::new(0);
pub static FREE_DIG_MACHINE: AtomicBool = AtomicBool::new(false);
pub static DIG_MANA_BLOCK_COUNT: AtomicU32 = AtomicU32::new(0);
pub static DIG_REFILL_COUNT: AtomicU32 = AtomicU32::new(0);

static mut ORIG_DAYTIME_UPDATE: Option<DayTimeUpdateFn> = None;
static mut ORIG_MPORTAL_CLOSE: Option<MPortalCloseFn> = None;
static mut ORIG_WORKER_ON_ATTACK: Option<OnAttackFn> = None;
static mut ORIG_BATTLE_ON_ATTACK: Option<OnAttackFn> = None;
static mut ORIG_DIG_UPDATE_BUILD: Option<DigUpdateBuildFn> = None;
static mut ORIG_DIG_USE_MANA: Option<DigUseManaFn> = None;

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

unsafe extern "thiscall" fn hk_worker_on_attack(
    this: *mut c_void,
    attacker: *mut c_void,
    damage: f32,
    flags: u32,
) {
    if GOD_MODE_DWARVES.load(Ordering::Relaxed) {
        GOD_BLOCK_COUNT.fetch_add(1, Ordering::Relaxed);
        return;
    }
    if let Some(orig) = ORIG_WORKER_ON_ATTACK {
        orig(this, attacker, damage, flags);
    }
}

unsafe extern "thiscall" fn hk_battle_on_attack(
    this: *mut c_void,
    attacker: *mut c_void,
    damage: f32,
    flags: u32,
) {
    let dmg = if ONE_HIT_KILL.load(Ordering::Relaxed) && damage > 0.0 {
        OHK_HIT_COUNT.fetch_add(1, Ordering::Relaxed);
        99_999.0
    } else {
        damage
    };
    if let Some(orig) = ORIG_BATTLE_ON_ATTACK {
        orig(this, attacker, dmg, flags);
    }
}

unsafe fn refill_dig_stock(this: *mut c_void) {
    if this.is_null() {
        return;
    }
    let ptr = this as usize;
    let cap1 = *((ptr + OFF_DIG_CAP_1) as *const i32);
    if cap1 > 0 && cap1 < 100_000 {
        let s1 = (ptr + OFF_DIG_STOCK_1) as *mut i32;
        if *s1 < cap1 {
            *s1 = cap1;
        }
    }
    let cap2 = *((ptr + OFF_DIG_CAP_2) as *const i32);
    if cap2 > 0 && cap2 < 100_000 {
        let s2 = (ptr + OFF_DIG_STOCK_2) as *mut i32;
        if *s2 < cap2 {
            *s2 = cap2;
        }
    }
}

unsafe extern "thiscall" fn hk_dig_use_mana(this: *mut c_void) {
    if FREE_DIG_MACHINE.load(Ordering::Relaxed) {
        DIG_MANA_BLOCK_COUNT.fetch_add(1, Ordering::Relaxed);
        return;
    }
    if let Some(orig) = ORIG_DIG_USE_MANA {
        orig(this);
    }
}

unsafe extern "thiscall" fn hk_dig_update_build(this: *mut c_void) -> u8 {
    let free = FREE_DIG_MACHINE.load(Ordering::Relaxed);
    if free {
        refill_dig_stock(this);
    }
    let ret = if let Some(orig) = ORIG_DIG_UPDATE_BUILD {
        orig(this)
    } else {
        0
    };
    if free {
        refill_dig_stock(this);
        DIG_REFILL_COUNT.fetch_add(1, Ordering::Relaxed);
    }
    ret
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

        let wo_target = (base + RVA_WORKER_ON_ATTACK) as *mut c_void;
        let mut wo_orig: *mut c_void = std::ptr::null_mut();
        let s3 = MH_CreateHook(wo_target, hk_worker_on_attack as *mut c_void, &mut wo_orig);
        if s3 != MH_STATUS::MH_OK && s3 != MH_STATUS::MH_ERROR_ALREADY_CREATED {
            return Err(format!("Worker::OnAttack Hook 失败: {s3:?}"));
        }
        if !wo_orig.is_null() {
            ORIG_WORKER_ON_ATTACK = Some(std::mem::transmute::<*mut c_void, OnAttackFn>(wo_orig));
        }
        let e3 = MH_EnableHook(wo_target);
        if e3 != MH_STATUS::MH_OK && e3 != MH_STATUS::MH_ERROR_ENABLED {
            return Err(format!("启用 Worker::OnAttack Hook 失败: {e3:?}"));
        }

        let bo_target = (base + RVA_BATTLE_ON_ATTACK) as *mut c_void;
        let mut bo_orig: *mut c_void = std::ptr::null_mut();
        let s4 = MH_CreateHook(bo_target, hk_battle_on_attack as *mut c_void, &mut bo_orig);
        if s4 != MH_STATUS::MH_OK && s4 != MH_STATUS::MH_ERROR_ALREADY_CREATED {
            return Err(format!("BattleEntity::OnAttack Hook 失败: {s4:?}"));
        }
        if !bo_orig.is_null() {
            ORIG_BATTLE_ON_ATTACK = Some(std::mem::transmute::<*mut c_void, OnAttackFn>(bo_orig));
        }
        let e4 = MH_EnableHook(bo_target);
        if e4 != MH_STATUS::MH_OK && e4 != MH_STATUS::MH_ERROR_ENABLED {
            return Err(format!("启用 BattleEntity::OnAttack Hook 失败: {e4:?}"));
        }

        let dm_target = (base + RVA_DIG_USE_MANA) as *mut c_void;
        let mut dm_orig: *mut c_void = std::ptr::null_mut();
        let s5 = MH_CreateHook(dm_target, hk_dig_use_mana as *mut c_void, &mut dm_orig);
        if s5 != MH_STATUS::MH_OK && s5 != MH_STATUS::MH_ERROR_ALREADY_CREATED {
            return Err(format!("DigMachineEntity::UseMana Hook 失败: {s5:?}"));
        }
        if !dm_orig.is_null() {
            ORIG_DIG_USE_MANA = Some(std::mem::transmute::<*mut c_void, DigUseManaFn>(dm_orig));
        }
        let e5 = MH_EnableHook(dm_target);
        if e5 != MH_STATUS::MH_OK && e5 != MH_STATUS::MH_ERROR_ENABLED {
            return Err(format!("启用 DigMachineEntity::UseMana Hook 失败: {e5:?}"));
        }

        let db_target = (base + RVA_DIG_UPDATE_BUILD) as *mut c_void;
        let mut db_orig: *mut c_void = std::ptr::null_mut();
        let s6 = MH_CreateHook(db_target, hk_dig_update_build as *mut c_void, &mut db_orig);
        if s6 != MH_STATUS::MH_OK && s6 != MH_STATUS::MH_ERROR_ALREADY_CREATED {
            return Err(format!("DigMachineEntity::UpdateBuild Hook 失败: {s6:?}"));
        }
        if !db_orig.is_null() {
            ORIG_DIG_UPDATE_BUILD = Some(std::mem::transmute::<*mut c_void, DigUpdateBuildFn>(db_orig));
        }
        let e6 = MH_EnableHook(db_target);
        if e6 != MH_STATUS::MH_OK && e6 != MH_STATUS::MH_ERROR_ENABLED {
            return Err(format!("启用 DigMachineEntity::UpdateBuild Hook 失败: {e6:?}"));
        }
    }
    HOOKS_OK.store(true, Ordering::SeqCst);
    Ok(format!("已挂载 6 组实时 Hook（基址 0x{base:08X}）"))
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

fn live_world_ptr() -> Option<(*mut c_void, usize)> {
    let base = exe_base();
    if base == 0 {
        return None;
    }
    let world = unsafe { *((base + RVA_WORLD_PTR_GLOBAL) as *const *mut c_void) };
    if world.is_null() {
        return None;
    }
    let w = world as usize;
    let begin = unsafe { *((w + OFF_WORLD_RES_BEGIN) as *const usize) };
    let end = unsafe { *((w + OFF_WORLD_RES_END) as *const usize) };
    if begin == 0 || end < begin {
        return None;
    }
    let count = (end - begin) / CRAFT_RES_STRIDE;
    if count == 0 || count > 10_000 {
        return None;
    }
    Some((world, count))
}

/// Return `(total_slots, owned_positive_slots)` for the live warehouse, if in a save.
pub fn read_warehouse_summary() -> Option<(usize, usize)> {
    let (world, count) = live_world_ptr()?;
    let base = exe_base();
    let get_cnt: GetResCountFn =
        unsafe { std::mem::transmute((base + RVA_WORLD_GET_RES_COUNT) as *const c_void) };
    let mut owned = 0usize;
    for idx in 0..count {
        let cur = unsafe { get_cnt(world, idx as i32) };
        if cur > 0 {
            owned += 1;
        }
    }
    Some((count, owned))
}

/// Set warehouse items to `target` (using verified `World::ChangeResourceCount`).
/// When `owned_only` is true, only updates items with `current > 0`.
pub fn set_all_items_count(target: i32, owned_only: bool) -> Result<String, String> {
    if target < 0 || target > 99_999 {
        return Err("数量范围请填 0 ~ 99999".to_string());
    }
    let Some((world, count)) = live_world_ptr() else {
        return Err("未找到 World 仓库实例（请先进入存档）".to_string());
    };
    let base = exe_base();
    unsafe {
        let get_cnt: GetResCountFn =
            std::mem::transmute((base + RVA_WORLD_GET_RES_COUNT) as *const c_void);
        let get_ptr: GetResPtrFn =
            std::mem::transmute((base + RVA_WORLD_GET_RES_PTR) as *const c_void);
        let chg_cnt: ChangeResCountFn =
            std::mem::transmute((base + RVA_WORLD_CHANGE_RES_COUNT) as *const c_void);

        let mut updated = 0usize;
        for idx in 0..count {
            let cur = get_cnt(world, idx as i32);
            if cur < 0 {
                continue;
            }
            if owned_only && cur <= 0 {
                continue;
            }
            if cur == target {
                continue;
            }
            let ptr = get_ptr(world, idx as i32);
            if ptr.is_null() {
                continue;
            }
            let flags = *((ptr as usize + OFF_RES_FLAGS) as *const u32);
            if flags & FLAG_RES_SKIP != 0 {
                continue;
            }
            let delta = target - cur;
            let ok = chg_cnt(world, idx as i32, delta, 0, 0);
            if ok != 0 {
                updated += 1;
            }
        }
        let scope = if owned_only { "已有物品" } else { "全部物品" };
        Ok(format!("{scope}已设为 {target}（实际变动 {updated} 种 / 总计 {count}）"))
    }
}

fn live_workers_slice() -> Option<(*const *mut c_void, usize)> {
    let base = exe_base();
    if base == 0 {
        return None;
    }
    let ai = unsafe { *((base + RVA_AI_MANAGER_PTR_GLOBAL) as *const *mut c_void) };
    if ai.is_null() {
        return None;
    }
    let a = ai as usize;
    let begin = unsafe { *((a + OFF_AI_WORKERS_BEGIN) as *const usize) };
    let end = unsafe { *((a + OFF_AI_WORKERS_END) as *const usize) };
    if begin == 0 || end < begin {
        return None;
    }
    let count = (end - begin) / std::mem::size_of::<usize>();
    if count == 0 || count > 512 {
        return None;
    }
    Some((begin as *const *mut c_void, count))
}

/// Return `(count, avg_cur_hp, avg_max_hp)` across live dwarves/heroes in AIManager.
pub fn read_workers_hp_summary() -> Option<(usize, f32, f32)> {
    let (ptr, count) = live_workers_slice()?;
    let mut valid = 0usize;
    let mut sum_cur = 0.0_f32;
    let mut sum_max = 0.0_f32;
    for i in 0..count {
        let w = unsafe { *ptr.add(i) };
        if w.is_null() {
            continue;
        }
        let wa = w as usize;
        let cur = unsafe { *((wa + OFF_ENTITY_HEALT) as *const f32) };
        let mx = unsafe { *((wa + OFF_ENTITY_HEALT_MAX) as *const f32) };
        if cur.is_finite() && mx.is_finite() && mx > 0.1 && mx < 100_000.0 {
            valid += 1;
            sum_cur += cur;
            sum_max += mx;
        }
    }
    if valid == 0 {
        return None;
    }
    Some((valid, sum_cur / valid as f32, sum_max / valid as f32))
}

/// Set live HP (and max HP when `target_hp` is `Some`) for all dwarves/heroes in the current save.
pub fn set_all_workers_hp(target_hp: Option<f32>) -> Result<String, String> {
    if let Some(v) = target_hp {
        if !v.is_finite() || v < 1.0 || v > 99_999.0 {
            return Err("血量范围请填 1 ~ 99999".to_string());
        }
    }
    let Some((ptr, count)) = live_workers_slice() else {
        return Err("未找到 AIManager 矮人列表（请先进入存档）".to_string());
    };
    let mut updated = 0usize;
    for i in 0..count {
        let w = unsafe { *ptr.add(i) };
        if w.is_null() {
            continue;
        }
        let wa = w as usize;
        unsafe {
            let cur_p = (wa + OFF_ENTITY_HEALT) as *mut f32;
            let max_p = (wa + OFF_ENTITY_HEALT_MAX) as *mut f32;
            let mx = *max_p;
            if !mx.is_finite() || mx <= 0.1 || mx >= 100_000.0 {
                continue;
            }
            match target_hp {
                Some(v) => {
                    *max_p = v;
                    *cur_p = v;
                }
                None => {
                    *cur_p = mx;
                }
            }
            updated += 1;
        }
    }
    if updated == 0 {
        return Err("当前存档未找到可修改的矮人/英雄".to_string());
    }
    Ok(match target_hp {
        Some(v) => format!("已将 {updated} 名矮人/英雄血量与上限设为 {v:.0}"),
        None => format!("已将 {updated} 名矮人/英雄全部回满血"),
    })
}
