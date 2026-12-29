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
// Creature::OnAttack：生物伤害唯一汇聚点（Beholder/BaseMob/Animal 等子类 OnAttack 全部汇入，
// dbghelp 双通道枚举 + 反汇编核实 RVA 0x36BBB0）；基类 BattleEntity::OnAttack 仅建筑/营地/塔走。
const RVA_CREATURE_ON_ATTACK: usize = 0x0036_BBB0;
const RVA_IENEMY_CHECK_ID: usize = 0x003E_9730; // bool __thiscall(IEnemyBase*, u32)
// ID 位标志来自 StringToIdentifier (0x00671160)，与 smart_ai.rs / flight_tech 同款判定
const ID_DWARF_ALLY: u32 = 0x0000_0040;
const ID_WORKERS_ENEMIES: u32 = 0x0000_0800;
const ID_FISH: u32 = 0x0000_2000;
const ID_ANIMAL: u32 = 0x0000_4000;
const ID_MONSTER: u32 = 0x0000_8000;
const OFF_AI_NAME_HASH_STR: usize = 0x158; // AI::m_name iqHashStringBase<32> -> std::string +0x15C
const RVA_DIG_UPDATE_BUILD: usize = 0x0039_7090;
const RVA_DIG_USE_MANA: usize = 0x0039_7490;
const RVA_WORLD_PTR_GLOBAL: usize = 0x00EB_2650; // WorldInstance::m_world (World*)
const RVA_WORLD_GET_RES_COUNT: usize = 0x0089_98E0; // int __thiscall(World*, int res_id)
const RVA_WORLD_GET_RES_PTR: usize = 0x0089_9930; // CraftResource* __thiscall(World*, int res_id)
const RVA_WORLD_CHANGE_RES_COUNT: usize = 0x0088_67B0; // bool __thiscall(World*, int res_id, int delta, u8 f1, u8 f2)
const RVA_AI_MANAGER_PTR_GLOBAL: usize = 0x00E9_054C; // AIManager* (from IInstance<AIManager>::GetInstance)
const RVA_MONSTERS_PTR_GLOBAL: usize = 0x00E9_0D18; // MonstersManager* (from IInstance<MonstersManager>::GetInstance)
const RVA_CRYPTED_F32_GET: usize = 0x0021_A580; // f32 __thiscall CryptedVariable<float>::Get()
const RVA_CRYPTED_F32_SET: usize = 0x0022_1F30; // void __thiscall CryptedVariable<float>::Set(f32)

// Verified offsets inside World & CraftResource (from World::GetResourcePtr / ChangeResourceCount / SetMousePos)
const OFF_WORLD_RES_BEGIN: usize = 0x1C;
const OFF_WORLD_RES_END: usize = 0x20;
const OFF_WORLD_MOUSE_X: usize = 0x240;
const OFF_WORLD_MOUSE_Y: usize = 0x244;
// Verified offsets inside World (byte-verified in world_state.rs from World::FromViewToWorld RVA 0x00896ED0)
const OFF_WORLD_VIEW_POS_X: usize = 0x46C;
const OFF_WORLD_VIEW_POS_Y: usize = 0x470;
const OFF_WORLD_BLOCK_SIZE: usize = 0x488;
const OFF_WORLD_BLOCK_SIZE_SCALED: usize = 0x48C;
const CRAFT_RES_STRIDE: usize = 0x298;
const OFF_RES_NAME_SSO: usize = 0x5C; // PDB: CraftResource.Name(+0x58) -> BaseString(+0x04); verified 2104/2104 in CraftWorld.exe
const OFF_RES_FLAGS: usize = 0x40;
const FLAG_RES_SKIP: u32 = 0x0200_0000;

// Verified offsets inside AIManager & Worker (from GetWorkersCount / UpdateHealtSatiety / GetDamage)
const OFF_AI_WORKERS_BEGIN: usize = 0x40;
const OFF_AI_WORKERS_END: usize = 0x44;
const OFF_WORKER_ACTIVE: usize = 0x2D0;
const OFF_WORKER_HEALT_ENC: usize = 0x190;     // CryptedVariable<float>
const OFF_WORKER_SATIETY_ENC: usize = 0x1A4;   // CryptedVariable<float>
const OFF_WORKER_HEALT_MAX_ENC: usize = 0x1C0; // CryptedVariable<float>
const OFF_WORKER_BASE_DAMAGE: usize = 0x804;   // f32 (from Worker::GetDamage)

// Verified offsets inside MonstersManager & Creature. Byte-verified via Battle::GetHealt/GetHealtMax
// (0x271DF0/0x271E00) thunks: live HP/MaxHP are the CryptedVariable<f32> at Creature+0x190/+0x1C0
// (AI 共用偏移，与 Worker 一致)；旧的 +0x568+0x68/+0x6C(+0x5D0/+0x5D4) 明文偏移不是真实血量字段。
const OFF_MM_CREATURES_BEGIN: usize = 0x0C;
const OFF_MM_CREATURES_END: usize = 0x10;
const OFF_CREATURE_BATTLE_ENTITY: usize = 0x568;

// Byte-verified CharInvDialog / Worker Skills / engLayoutObject offsets (CraftWorld.exe + PDB)
const OFF_CHARINV_SEL_IDX: usize = 0x14C;       // i32 (CharInvDialog::GoTrainingCurrentWorker 0x32F070)
const OFF_CHARINV_WORKERS_BEGIN: usize = 0x15C; // Worker** begin
const OFF_CHARINV_WORKERS_END: usize = 0x160;   // Worker** end
const OFF_WORKER_SKILLS: usize = 0x880;         // Skills object (Worker::GetSkill 0x84B590)
const OFF_SKILLS_BEGIN: usize = 0x08;           // SkillItem* begin (Skills::Find 0x6DF1C0)
const OFF_SKILLS_END: usize = 0x0C;             // SkillItem* end
const SKILL_ITEM_STRIDE: usize = 0x2C;          // 44 bytes (magic 0x2E8BA2E9 >> 3)
const OFF_SKILL_DESC_NAME: usize = 0x50;        // std::string on Skill* (Skills::FindSkillByName 0x6DF0FF)
const OFF_DLG_LAYOUT_OBJ: usize = 0x118;        // Dialog base root IControl*/engLayoutObject* (0x385F13)
const OFF_DLG_LAYOUT_ALT: usize = 0x12C;        // Dialog base overlay container (0x3850BA)
const OFF_LAYOUT_VAR_NAME: usize = 0x68;        // std::string (engLayoutObject::GetVarName 0x961C40)
const OFF_LAYOUT_SIZE: usize = 0x88;            // [f32; 2] (engLayoutObject::GetSize 0x961C10)
const OFF_LAYOUT_GLOBAL_POS: usize = 0xF8;      // [f32; 2] (engLayoutObject::GetGlobalPos 0x961B30)
const OFF_LAYOUT_GLOBAL_SCALE: usize = 0x104;   // [f32; 2]
const OFF_LAYOUT_CHILDREN_BEGIN: usize = 0x258; // engLayoutObject** (GetChild 0x9618F0)
const OFF_LAYOUT_CHILDREN_END: usize = 0x25C;   // engLayoutObject** (GetChildCount 0x961910)

// Verified offsets inside DayTime (from DayTime::Update / SetCurrentDayTime)
const OFF_DT_DAY_COUNT: usize = 0xBC;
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
type CryptedGetF32Fn = unsafe extern "thiscall" fn(*const c_void) -> f32;
type CryptedSetF32Fn = unsafe extern "thiscall" fn(*mut c_void, f32);
type CheckIdFn = unsafe extern "thiscall" fn(*const c_void, u32) -> bool;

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
static mut ORIG_CREATURE_ON_ATTACK: Option<OnAttackFn> = None;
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

/// 读取 MSVC std::string（24B：inline/ptr、len +0x10、cap +0x14），失败返回 None。
unsafe fn read_entity_string(addr: usize) -> Option<String> {
    if addr < 0x10000 {
        return None;
    }
    let len = *((addr + 0x10) as *const usize);
    let cap = *((addr + 0x14) as *const usize);
    if len == 0 || len > 96 || cap < len || cap > 4096 {
        return None;
    }
    let ptr = if cap > 0x0F {
        *(addr as *const usize)
    } else {
        addr
    };
    if ptr < 0x10000 {
        return None;
    }
    let slice = std::slice::from_raw_parts(ptr as *const u8, len);
    let s = std::str::from_utf8(slice).ok()?;
    if s.bytes().all(|b| b.is_ascii_graphic() || b == b' ') {
        Some(s.to_owned())
    } else {
        None
    }
}

/// One-Hit Kill 受害者过滤（与 smart_ai.rs / flight_tech 同款判定）：
/// 仅当受击者是敌对怪物（ID_MONSTER+ID_WORKERS_ENEMIES，且非矮人友方/动物/鱼，
/// 排除两种飞行守卫等）才放大伤害。调用传入的 this 为 BattleEntity 子对象（Creature+0x568）。
unsafe fn ohk_victim_is_hostile(this: usize) -> bool {
    if this < 0x10000 {
        return false;
    }
    let creature = match this.checked_sub(OFF_CREATURE_BATTLE_ENTITY) {
        Some(v) if v >= 0x10000 => v,
        _ => return false,
    };
    // 用名字校验派生出的 Creature 指针有效性；失败一律不放大（宁可少杀不可误伤/崩溃）。
    let cname = read_entity_string(creature + OFF_AI_NAME_HASH_STR + 4)
        .or_else(|| read_entity_string(creature + OFF_AI_NAME_HASH_STR));
    let Some(ref nm) = cname else {
        return false;
    };
    if matches!(
        nm.as_str(),
        "flying_turret_drone" | "flying_tesla_drone" | "slug" | "elven_mage"
    ) {
        return false;
    }
    let f: CheckIdFn = std::mem::transmute((exe_base() + RVA_IENEMY_CHECK_ID) as *const c_void);
    let be = this as *const c_void;
    if f(be, ID_DWARF_ALLY) || f(be, ID_ANIMAL) || f(be, ID_FISH) {
        return false;
    }
    f(be, ID_MONSTER) && f(be, ID_WORKERS_ENEMIES)
}

unsafe extern "thiscall" fn hk_creature_on_attack(
    this: *mut c_void,
    attacker: *mut c_void,
    damage: f32,
    flags: u32,
) {
    let dmg = if ONE_HIT_KILL.load(Ordering::Relaxed)
        && damage > 0.0
        && ohk_victim_is_hostile(this as usize)
    {
        OHK_HIT_COUNT.fetch_add(1, Ordering::Relaxed);
        99_999.0
    } else {
        damage
    };
    if let Some(orig) = ORIG_CREATURE_ON_ATTACK {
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
    // Dynamic PDB calibration with silent fallback to byte-verified hardcoded RVAs
    let (resolved, pdb_status) = crate::pdb::resolve_rvas_from_pdb();
    let pick = |name: &str, fallback: usize| -> usize {
        resolved
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| *v)
            .unwrap_or(fallback)
    };
    let rva_dt_update = pick("DayTime::Update", RVA_DAYTIME_UPDATE);
    let rva_mp_close = pick("MPortal::Close", RVA_MPORTAL_CLOSE);
    let rva_wo_attack = pick("Worker::OnAttack", RVA_WORKER_ON_ATTACK);
    let rva_bo_attack = pick("BattleEntity::OnAttack", RVA_BATTLE_ON_ATTACK);
    let rva_co_attack = pick("Creature::OnAttack", RVA_CREATURE_ON_ATTACK);
    let rva_dig_mana = pick("DigMachineEntity::UseMana", RVA_DIG_USE_MANA);
    let rva_dig_build = pick("DigMachineEntity::UpdateBuild", RVA_DIG_UPDATE_BUILD);
    if let Some((_, rva)) = resolved.iter().find(|(k, _)| *k == "Cheat::DrawHouses") {
        RVA_CHEAT_DRAW_HOUSES_LIVE.store(*rva, Ordering::Relaxed);
    }
    unsafe {
        let dt_target = (base + rva_dt_update) as *mut c_void;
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

        let mp_target = (base + rva_mp_close) as *mut c_void;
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

        let wo_target = (base + rva_wo_attack) as *mut c_void;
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

        let bo_target = (base + rva_bo_attack) as *mut c_void;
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

        // One-Hit Kill 真正生效点：怪物/动物伤害全部汇聚在 Creature::OnAttack
        let co_target = (base + rva_co_attack) as *mut c_void;
        let mut co_orig: *mut c_void = std::ptr::null_mut();
        let s4b = MH_CreateHook(co_target, hk_creature_on_attack as *mut c_void, &mut co_orig);
        if s4b != MH_STATUS::MH_OK && s4b != MH_STATUS::MH_ERROR_ALREADY_CREATED {
            return Err(format!("Creature::OnAttack Hook 失败: {s4b:?}"));
        }
        if !co_orig.is_null() {
            ORIG_CREATURE_ON_ATTACK = Some(std::mem::transmute::<*mut c_void, OnAttackFn>(co_orig));
        }
        let e4b = MH_EnableHook(co_target);
        if e4b != MH_STATUS::MH_OK && e4b != MH_STATUS::MH_ERROR_ENABLED {
            return Err(format!("启用 Creature::OnAttack Hook 失败: {e4b:?}"));
        }

        let dm_target = (base + rva_dig_mana) as *mut c_void;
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

        let db_target = (base + rva_dig_build) as *mut c_void;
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
    Ok(format!("6组Hook就绪 | {pdb_status}（基址 0x{base:08X}）"))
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
    pub day: i32,
    pub current: f32,
    pub day_end: f32,
    pub cycle: f32,
    pub state: i32,
}

pub fn read_daytime() -> Option<DayTimeSnapshot> {
    let ptr = live_daytime_ptr()? as usize;
    unsafe {
        let day = *((ptr + OFF_DT_DAY_COUNT) as *const i32);
        let current = *((ptr + OFF_DT_CURRENT_TIME) as *const f32);
        let day_end = *((ptr + OFF_DT_STATE0_END) as *const f32);
        let cycle = *((ptr + OFF_DT_CYCLE_LEN) as *const f32);
        let state = *((ptr + OFF_DT_STATE_IDX) as *const i32);
        if !current.is_finite() || !cycle.is_finite() || cycle <= 0.0 {
            return None;
        }
        Some(DayTimeSnapshot {
            day,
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
            snap.day_end + (snap.cycle - snap.day_end) * 0.5
        } else {
            snap.cycle * 0.75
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

/// Return `(count, avg_cur_hp, avg_max_hp, avg_satiety, avg_damage)` across live dwarves/heroes.
/// Uses the game's own `CryptedVariable<float>::Get` for encrypted `healt`/`healt_max`/`satiety`.
pub fn read_workers_hp_summary() -> Option<(usize, f32, f32, f32, f32)> {
    let (ptr, count) = live_workers_slice()?;
    let base = exe_base();
    let cget: CryptedGetF32Fn =
        unsafe { std::mem::transmute((base + RVA_CRYPTED_F32_GET) as *const c_void) };
    let mut valid = 0usize;
    let (mut s_cur, mut s_max, mut s_sat, mut s_dmg) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
    for i in 0..count {
        let w = unsafe { *ptr.add(i) };
        if w.is_null() {
            continue;
        }
        let wa = w as usize;
        if unsafe { *((wa + OFF_WORKER_ACTIVE) as *const u8) } == 0 {
            continue;
        }
        let cur = unsafe { cget((wa + OFF_WORKER_HEALT_ENC) as *const c_void) };
        let mx = unsafe { cget((wa + OFF_WORKER_HEALT_MAX_ENC) as *const c_void) };
        let sat = unsafe { cget((wa + OFF_WORKER_SATIETY_ENC) as *const c_void) };
        let dmg = unsafe { *((wa + OFF_WORKER_BASE_DAMAGE) as *const f32) };
        if cur.is_finite() && mx.is_finite() && mx > 0.1 && mx < 100_000.0 {
            valid += 1;
            s_cur += cur;
            s_max += mx;
            if sat.is_finite() && sat >= 0.0 && sat < 100_000.0 {
                s_sat += sat;
            }
            if dmg.is_finite() && dmg >= 0.0 && dmg < 100_000.0 {
                s_dmg += dmg;
            }
        }
    }
    if valid == 0 {
        return None;
    }
    let n = valid as f32;
    Some((valid, s_cur / n, s_max / n, s_sat / n, s_dmg / n))
}

/// Set live HP (and max HP when `target_hp` is `Some`) using verified `CryptedVariable<float>::Set`.
pub fn set_all_workers_hp(target_hp: Option<f32>) -> Result<String, String> {
    if let Some(v) = target_hp {
        if !v.is_finite() || v < 1.0 || v > 99_999.0 {
            return Err("血量范围请填 1 ~ 99999".to_string());
        }
    }
    let Some((ptr, count)) = live_workers_slice() else {
        return Err("未找到 AIManager 矮人列表（请先进入存档）".to_string());
    };
    let base = exe_base();
    let cget: CryptedGetF32Fn =
        unsafe { std::mem::transmute((base + RVA_CRYPTED_F32_GET) as *const c_void) };
    let cset: CryptedSetF32Fn =
        unsafe { std::mem::transmute((base + RVA_CRYPTED_F32_SET) as *const c_void) };
    let mut updated = 0usize;
    let mut before_sample = 0.0_f32;
    for i in 0..count {
        let w = unsafe { *ptr.add(i) };
        if w.is_null() {
            continue;
        }
        let wa = w as usize;
        if unsafe { *((wa + OFF_WORKER_ACTIVE) as *const u8) } == 0 {
            continue;
        }
        unsafe {
            let mx = cget((wa + OFF_WORKER_HEALT_MAX_ENC) as *const c_void);
            if !mx.is_finite() || mx <= 0.1 || mx >= 100_000.0 {
                continue;
            }
            if updated == 0 {
                before_sample = cget((wa + OFF_WORKER_HEALT_ENC) as *const c_void);
            }
            match target_hp {
                Some(v) => {
                    cset((wa + OFF_WORKER_HEALT_MAX_ENC) as *mut c_void, v);
                    cset((wa + OFF_WORKER_HEALT_ENC) as *mut c_void, v);
                }
                None => {
                    cset((wa + OFF_WORKER_HEALT_ENC) as *mut c_void, mx);
                }
            }
            updated += 1;
        }
    }
    if updated == 0 {
        return Err("当前存档未找到可修改的矮人/英雄".to_string());
    }
    Ok(match target_hp {
        Some(v) => format!("已改 {updated} 人血量+上限：{before_sample:.0} → {v:.0}"),
        None => format!("已将 {updated} 名矮人/英雄全部回满血"),
    })
}

/// Refill satiety or set base attack damage across all active dwarves/heroes.
pub fn set_all_workers_satiety(val: f32) -> Result<String, String> {
    if !val.is_finite() || val < 1.0 || val > 99_999.0 {
        return Err("饱食度范围请填 1 ~ 99999".to_string());
    }
    let Some((ptr, count)) = live_workers_slice() else {
        return Err("未找到 AIManager 矮人列表（请先进入存档）".to_string());
    };
    let base = exe_base();
    let cget: CryptedGetF32Fn =
        unsafe { std::mem::transmute((base + RVA_CRYPTED_F32_GET) as *const c_void) };
    let cset: CryptedSetF32Fn =
        unsafe { std::mem::transmute((base + RVA_CRYPTED_F32_SET) as *const c_void) };
    let mut updated = 0usize;
    let mut before_sample = 0.0_f32;
    for i in 0..count {
        let w = unsafe { *ptr.add(i) };
        if w.is_null() {
            continue;
        }
        let wa = w as usize;
        if unsafe { *((wa + OFF_WORKER_ACTIVE) as *const u8) } == 0 {
            continue;
        }
        unsafe {
            let cur = cget((wa + OFF_WORKER_SATIETY_ENC) as *const c_void);
            if !cur.is_finite() || cur < 0.0 || cur >= 100_000.0 {
                continue;
            }
            if updated == 0 {
                before_sample = cur;
            }
            cset((wa + OFF_WORKER_SATIETY_ENC) as *mut c_void, val);
            updated += 1;
        }
    }
    if updated == 0 {
        return Err("未找到可修改饱食度的矮人/英雄".to_string());
    }
    Ok(format!("已改 {updated} 人饱食度：{before_sample:.1} → {val:.0}"))
}

pub fn set_all_workers_damage(val: f32) -> Result<String, String> {
    if !val.is_finite() || val < 0.1 || val > 99_999.0 {
        return Err("攻击力范围请填 0.1 ~ 99999".to_string());
    }
    let Some((ptr, count)) = live_workers_slice() else {
        return Err("未找到 AIManager 矮人列表（请先进入存档）".to_string());
    };
    let mut updated = 0usize;
    let mut before_sample = 0.0_f32;
    for i in 0..count {
        let w = unsafe { *ptr.add(i) };
        if w.is_null() {
            continue;
        }
        let wa = w as usize;
        if unsafe { *((wa + OFF_WORKER_ACTIVE) as *const u8) } == 0 {
            continue;
        }
        unsafe {
            let dp = (wa + OFF_WORKER_BASE_DAMAGE) as *mut f32;
            let cur = *dp;
            if !cur.is_finite() || cur < 0.0 || cur >= 100_000.0 {
                continue;
            }
            if updated == 0 {
                before_sample = cur;
            }
            *dp = val;
            updated += 1;
        }
    }
    if updated == 0 {
        return Err("未找到可修改攻击力的矮人/英雄".to_string());
    }
    Ok(format!("已改 {updated} 人基础攻击：{before_sample:.1} → {val:.1}"))
}

#[derive(Clone, Debug)]
pub struct ResourceItemRow {
    pub id: i32,
    pub name: String,
    pub count: i32,
}

unsafe fn read_msvc_string(addr: usize) -> Option<String> {
    let len = *((addr + 0x10) as *const usize);
    let cap = *((addr + 0x14) as *const usize);
    if len == 0 || len > 96 || cap < len || cap > 4096 {
        return None;
    }
    let ptr = if cap > 0x0F {
        *(addr as *const *const u8)
    } else {
        addr as *const u8
    };
    if ptr.is_null() {
        return None;
    }
    let slice = std::slice::from_raw_parts(ptr, len);
    Some(String::from_utf8_lossy(slice).into_owned())
}

#[derive(Clone, Debug)]
pub struct SelectedDialogItem {
    pub id: i32,
    pub name: String,
    pub zh: String,
    pub count: i32,
    pub source: &'static str,
}

/// Reads the currently selected item in `ShopDialog` (`Game+0x1C4`, `state==5`),
/// `CharInvDialog` (`Game+0x4C`, `state==10`, `res_id` at `+0x158`),
/// or `InventoryDialog` (`Game+0x1D8`, `res_id` at `+0x15C`), byte-verified via PDB.
pub fn read_selected_dialog_item() -> Option<SelectedDialogItem> {
    let base = exe_base();
    if base == 0 {
        return None;
    }
    let (world, res_count) = live_world_ptr()?;
    unsafe {
        let game = *((base + RVA_GAME_PTR_GLOBAL) as *const usize);
        if game < 0x10000 {
            return None;
        }
        let state = *((game + 0xF0) as *const i32);
        let shop = *((game + 0x1C4) as *const usize);
        let ch = *((game + 0x4C) as *const usize);
        let inv = *((game + 0x1D8) as *const usize);
        let (tbl, prod08, sel15c) = if inv >= 0x10000 {
            let t = *((inv + 0x1B8) as *const usize);
            let p = if t >= 0x10000 {
                *((t + 0x08) as *const i32)
            } else {
                -999
            };
            let s = *((inv + 0x15C) as *const i32);
            (t, p, s)
        } else {
            (0, -999, -999)
        };
        let mut found: Option<(i32, &'static str)> = None;

        // 1. ShopDialog (Game::UpdateShopDialog 0x004614ED / ShopDialog::ChangeCountSelected 0x006D0A70)
        if state == 5 && shop >= 0x10000 {
            let tab = *((shop + 0x204) as *const i32);
            let sel = *((shop + 0x210) as *const i32);
            if (0..12).contains(&tab) && sel >= 0 {
                let vb = *((shop + (tab as usize) * 24 + 0x15C) as *const usize);
                let ve = *((shop + (tab as usize) * 24 + 0x160) as *const usize);
                if vb >= 0x10000 && ve > vb {
                    let len = (ve - vb) / 4;
                    if (sel as usize) < len {
                        let rid = *((vb + (sel as usize) * 4) as *const i32);
                        if rid >= 0 && (rid as usize) < res_count {
                            found = Some((rid, "商店"));
                        }
                    }
                }
            }
        }

        // 2. CharInvDialog (装备界面: Game::ShowCharInvDialog 0x00457CEA / OnEvent 0x00331442)
        if found.is_none() && state == 0x0A && ch >= 0x10000 {
            let rid = *((ch + 0x158) as *const i32);
            if rid >= 0 && (rid as usize) < res_count {
                found = Some((rid, "装备"));
            }
        }

        // 3. InventoryDialog (Game::IsInventoryDialogOpen 0x00449770 checks only Game+0x1D8 != 0!)
        if found.is_none() && inv >= 0x10000 {
            let mut rid = -1i32;
            if prod08 >= 0 && (prod08 as usize) < res_count {
                rid = prod08;
            }
            if rid < 0 && sel15c >= 0 && (sel15c as usize) < res_count {
                rid = sel15c;
            }
            if rid >= 0 {
                found = Some((rid, "作坊/仓库"));
            }
        }

        // Change-only diagnostic log so exact live dialog state/offsets are immediately visible.
        static LAST_DIAG_HASH: std::sync::atomic::AtomicU32 =
            std::sync::atomic::AtomicU32::new(0);
        let sig = (state as u32)
            .wrapping_mul(31)
            .wrapping_add(inv as u32)
            .wrapping_mul(31)
            .wrapping_add(shop as u32)
            .wrapping_mul(31)
            .wrapping_add(ch as u32)
            .wrapping_mul(31)
            .wrapping_add(sel15c as u32)
            .wrapping_mul(31)
            .wrapping_add(prod08 as u32);
        if LAST_DIAG_HASH.swap(sig, std::sync::atomic::Ordering::Relaxed) != sig
            && (inv >= 0x10000 || state == 5 || state == 0x0A || state == 0x0B)
        {
            let ch_sel = if ch >= 0x10000 && state == 0x0A {
                *((ch + 0x158) as *const i32)
            } else {
                -999
            };
            crate::log_line(&format!(
                "DialogDiag: state=0x{state:X} inv=0x{inv:X} sel15c={sel15c} tbl=0x{tbl:X} prod08={prod08} shop=0x{shop:X} ch=0x{ch:X} ch158={ch_sel} res_cnt={res_count}"
            ));
        }

        let (res_id, source) = found?;
        let get_ptr: GetResPtrFn =
            std::mem::transmute((base + RVA_WORLD_GET_RES_PTR) as *const c_void);
        let get_cnt: GetResCountFn =
            std::mem::transmute((base + RVA_WORLD_GET_RES_COUNT) as *const c_void);
        let ptr = get_ptr(world, res_id);
        if ptr.is_null() {
            return None;
        }
        let name = read_msvc_string(ptr as usize + OFF_RES_NAME_SSO)?;
        let zh = crate::zh_names::zh_label(&name);
        let count = get_cnt(world, res_id);
        Some(SelectedDialogItem {
            id: res_id,
            name,
            zh,
            count,
            source,
        })
    }
}

/// Official Chinese skill names matching `lang/Chinese/data/skills.xml`.
pub fn skill_zh_name(raw: &str) -> &'static str {
    match raw {
        "logger" => "伐木",
        "miner" => "采矿",
        "fisher" => "钓鱼",
        "swordsman" => "战斗",
        "archer" => "射击",
        "cook" => "烹饪",
        "smith" => "锻造",
        "carpenter" => "木工",
        "mage" => "法师",
        "miller" => "碾磨",
        "hunter" => "狩猎",
        "climber" => "攀爬",
        "swimmer" => "游泳",
        "stonecutter" => "石匠",
        _ => "",
    }
}

#[derive(Clone, Debug, Default)]
pub struct DialogAnchor {
    pub state: i32,
    pub rect: Option<[f32; 4]>,      // [x0, y0, x1, y1] in ImGui viewport px
    pub info_rect: Option<[f32; 4]>, // [x0, y0, x1, y1] of info (i) button if found
}

unsafe fn layout_obj_rect(obj: usize, ds: [f32; 2]) -> Option<([f32; 4], [f32; 2], [f32; 2])> {
    if obj < 0x10000 {
        return None;
    }
    let w = *((obj + OFF_LAYOUT_SIZE) as *const f32);
    let h = *((obj + OFF_LAYOUT_SIZE + 4) as *const f32);
    let px = *((obj + OFF_LAYOUT_GLOBAL_POS) as *const f32);
    let py = *((obj + OFF_LAYOUT_GLOBAL_POS + 4) as *const f32);
    let sx = *((obj + OFF_LAYOUT_GLOBAL_SCALE) as *const f32);
    let sy = *((obj + OFF_LAYOUT_GLOBAL_SCALE + 4) as *const f32);
    if !w.is_finite() || !h.is_finite() || !px.is_finite() || !py.is_finite() {
        return None;
    }
    let eff_sx = if sx.is_finite() && sx.abs() > 0.05 && sx.abs() < 10.0 {
        sx.abs()
    } else {
        1.0
    };
    let eff_sy = if sy.is_finite() && sy.abs() > 0.05 && sy.abs() < 10.0 {
        sy.abs()
    } else {
        1.0
    };
    let rw = w.abs() * eff_sx;
    let rh = h.abs() * eff_sy;
    if rw < 1.0 || rh < 1.0 || rw > ds[0] * 1.5 || rh > ds[1] * 1.5 {
        return None;
    }
    Some(([px, py, px + rw, py + rh], [rw, rh], [eff_sx, eff_sy]))
}

unsafe fn walk_layout_tree(
    obj: usize,
    ds: [f32; 2],
    depth: u32,
    visited: &mut usize,
    best_rect: &mut Option<[f32; 4]>,
    info_rect: &mut Option<[f32; 4]>,
    diag: &mut Vec<String>,
) {
    if obj < 0x10000 || depth > 5 || *visited >= 220 {
        return;
    }
    *visited += 1;
    let name = read_msvc_string(obj + OFF_LAYOUT_VAR_NAME).unwrap_or_default();
    if let Some((rc, [rw, rh], [sx, sy])) = layout_obj_rect(obj, ds) {
        let in_vp = rc[0] >= -40.0
            && rc[1] >= -40.0
            && rc[2] <= ds[0] + 60.0
            && rc[3] <= ds[1] + 60.0;
        if in_vp && rw >= 180.0 && rh >= 180.0 && rw < ds[0] * 0.98 && rh < ds[1] * 0.98 {
            match best_rect {
                None => *best_rect = Some(rc),
                Some(prev) => {
                    let pa = (prev[2] - prev[0]) * (prev[3] - prev[1]);
                    if rw * rh > pa {
                        *best_rect = Some(rc);
                    }
                }
            }
        }
        let low = name.to_ascii_lowercase();
        // Exclude tab-bar icons (`tech_info`) and floating tooltips (`Hint`/`HelpHint`/`equipHint`).
        // The real bottom gold (i) button lives in the lower half of the dialog.
        let is_info = !low.is_empty()
            && low.contains("info")
            && !low.contains("tech")
            && !low.contains("hint")
            && !low.contains("help")
            && rc[1] >= ds[1] * 0.45
            && rw >= 24.0
            && rh >= 24.0
            && rw <= 140.0
            && rh <= 140.0
            && in_vp;
        if is_info && info_rect.is_none() {
            *info_rect = Some(rc);
        }
        if diag.len() < 14
            && (!name.is_empty() || depth <= 1)
            && (depth <= 1
                || is_info
                || low.contains("panel")
                || low.contains("back")
                || low.contains("bg")
                || low.contains("frame")
                || low.contains("main")
                || low.contains("close")
                || low.contains("right")
                || low.contains("left"))
        {
            diag.push(format!(
                "d{depth}:'{name}' [{:.0},{:.0}..{:.0},{:.0}] s=({sx:.2},{sy:.2})",
                rc[0], rc[1], rc[2], rc[3]
            ));
        }
    }
    let cb = *((obj + OFF_LAYOUT_CHILDREN_BEGIN) as *const usize);
    let ce = *((obj + OFF_LAYOUT_CHILDREN_END) as *const usize);
    if cb >= 0x10000 && ce > cb && (ce - cb) % 4 == 0 {
        let cnt = ((ce - cb) / 4).min(64);
        for i in 0..cnt {
            let child = *((cb + i * 4) as *const usize);
            walk_layout_tree(child, ds, depth + 1, visited, best_rect, info_rect, diag);
            if *visited >= 220 {
                break;
            }
        }
    }
}

/// Reads the live screen-space rectangle of the active dialog (`InventoryDialog`, `CharInvDialog`, `ShopDialog`)
/// directly from its `engLayoutObject` tree so overlay anchoring adapts to every resolution/aspect ratio/DPI.
pub fn read_active_dialog_anchor(ds: [f32; 2]) -> DialogAnchor {
    let base = exe_base();
    if base == 0 {
        return DialogAnchor::default();
    }
    unsafe {
        let game = *((base + RVA_GAME_PTR_GLOBAL) as *const usize);
        if game < 0x10000 {
            return DialogAnchor::default();
        }
        let state = *((game + 0xF0) as *const i32);
        let dlg = if state == 5 {
            *((game + 0x1C4) as *const usize)
        } else if state == 0x0A {
            *((game + 0x4C) as *const usize)
        } else {
            let inv = *((game + 0x1D8) as *const usize);
            if inv >= 0x10000 {
                inv
            } else {
                0
            }
        };
        if dlg < 0x10000 {
            return DialogAnchor {
                state,
                ..Default::default()
            };
        }
        let root = *((dlg + OFF_DLG_LAYOUT_OBJ) as *const usize);
        let alt = *((dlg + OFF_DLG_LAYOUT_ALT) as *const usize);
        let mut best_rect: Option<[f32; 4]> = None;
        let mut info_rect: Option<[f32; 4]> = None;
        let mut diag: Vec<String> = Vec::new();
        let mut visited = 0usize;
        let mut sz_dbg = [0.0f32; 2];
        let mut sc_dbg = [0.0f32; 2];

        // Byte-verified CraftWorld.exe dialog centering math (0x385F13..0x385FFB):
        //   size  = root->vtable[+0x94]()  -> &[f32; 2]
        //   scale = root->vtable[+0x84]()  -> &[f32; 2]
        //   x0 = floor(sw/2) - floor(size.x * scale.x * 0.5 + 0.5)
        //   y0 = floor(sh/2) - floor(size.y * scale.y * 0.5 + 0.5)
        type Vec2GetterFn = unsafe extern "thiscall" fn(*const c_void) -> *const [f32; 2];
        if root >= 0x10000 {
            let vtbl = *(root as *const usize);
            if vtbl >= 0x10000 {
                let get_sz_p = *((vtbl + 0x94) as *const usize);
                let get_sc_p = *((vtbl + 0x84) as *const usize);
                if get_sz_p >= 0x10000 && get_sc_p >= 0x10000 {
                    let get_sz: Vec2GetterFn = std::mem::transmute(get_sz_p as *const c_void);
                    let get_sc: Vec2GetterFn = std::mem::transmute(get_sc_p as *const c_void);
                    let szp = get_sz(root as *const c_void);
                    let scp = get_sc(root as *const c_void);
                    if !szp.is_null() && !scp.is_null() {
                        let sz = *szp;
                        let sc = *scp;
                        sz_dbg = sz;
                        sc_dbg = sc;
                        if sz[0].is_finite()
                            && sz[1].is_finite()
                            && sc[0].is_finite()
                            && sc[1].is_finite()
                        {
                            let rw = sz[0].abs() * sc[0].abs();
                            let rh = sz[1].abs() * sc[1].abs();
                            if rw >= 180.0
                                && rh >= 180.0
                                && rw <= ds[0] * 1.15
                                && rh <= ds[1] * 1.15
                            {
                                let x0 = (ds[0] * 0.5).floor() - (rw * 0.5 + 0.5).floor();
                                let y0 = (ds[1] * 0.5).floor() - (rh * 0.5 + 0.5).floor();
                                best_rect = Some([x0, y0, x0 + rw, y0 + rh]);
                            }
                        }
                    }
                }
            }
            let mut tree_rect = None;
            walk_layout_tree(root, ds, 0, &mut visited, &mut tree_rect, &mut info_rect, &mut diag);
            if best_rect.is_none() {
                best_rect = tree_rect;
            }
        }
        if best_rect.is_none() && alt >= 0x10000 {
            walk_layout_tree(alt, ds, 0, &mut visited, &mut best_rect, &mut info_rect, &mut diag);
        }
        // One-shot diagnostic log per (state, dlg) so exact live UI rects are visible.
        static LAST_LAYOUT_KEY: AtomicUsize = AtomicUsize::new(0);
        let key = dlg ^ ((state as usize) << 1) ^ ((ds[0] as usize) << 3);
        if LAST_LAYOUT_KEY.swap(key, Ordering::Relaxed) != key {
            crate::log_line(&format!(
                "UiLayoutDiag: state=0x{state:X} dlg=0x{dlg:X} root118=0x{root:X} alt12c=0x{alt:X} sz=({:.0},{:.0}) sc=({:.2},{:.2}) ds=({:.0},{:.0}) rect={:?} info={:?} nodes=[{}]",
                sz_dbg[0],
                sz_dbg[1],
                sc_dbg[0],
                sc_dbg[1],
                ds[0],
                ds[1],
                best_rect.map(|r| [r[0] as i32, r[1] as i32, r[2] as i32, r[3] as i32]),
                info_rect.map(|r| [r[0] as i32, r[1] as i32, r[2] as i32, r[3] as i32]),
                diag.join(" | ")
            ));
        }
        DialogAnchor {
            state,
            rect: best_rect,
            info_rect,
        }
    }
}

#[derive(Clone, Debug)]
pub struct WorkerSkillRow {
    pub index: usize,
    pub name: String,
    pub zh: String,
    pub value: f32,
}

#[derive(Clone, Debug)]
pub struct SelectedWorkerInfo {
    pub ptr: usize,
    pub idx: i32,
    pub total: usize,
    pub hp: f32,
    pub max_hp: f32,
    pub satiety: f32,
    pub base_dmg: f32,
    pub skills: Vec<WorkerSkillRow>,
}

fn is_valid_live_worker(ptr: usize) -> bool {
    let Some((wp, wc)) = live_workers_slice() else {
        return false;
    };
    for i in 0..wc {
        let w = unsafe { *wp.add(i) };
        if w as usize == ptr {
            return unsafe { *((ptr + OFF_WORKER_ACTIVE) as *const u8) } != 0;
        }
    }
    false
}

/// Reads the currently selected dwarf in `CharInvDialog` (`Game+0x4C`, `state==0x0A`)
/// along with live HP/MaxHP/Satiety/Damage and Skills (`Worker+0x880`).
pub fn read_selected_charinv_worker() -> Option<SelectedWorkerInfo> {
    let base = exe_base();
    if base == 0 {
        return None;
    }
    unsafe {
        let game = *((base + RVA_GAME_PTR_GLOBAL) as *const usize);
        if game < 0x10000 {
            return None;
        }
        if *((game + 0xF0) as *const i32) != 0x0A {
            return None;
        }
        let ch = *((game + 0x4C) as *const usize);
        if ch < 0x10000 {
            return None;
        }
        let idx = *((ch + OFF_CHARINV_SEL_IDX) as *const i32);
        let begin = *((ch + OFF_CHARINV_WORKERS_BEGIN) as *const usize);
        let end = *((ch + OFF_CHARINV_WORKERS_END) as *const usize);
        if begin < 0x10000 || end <= begin || (end - begin) % 4 != 0 {
            return None;
        }
        let total = (end - begin) / 4;
        if idx < 0 || (idx as usize) >= total || total > 256 {
            return None;
        }
        let wa = *((begin + (idx as usize) * 4) as *const usize);
        if wa < 0x10000 || *((wa + OFF_WORKER_ACTIVE) as *const u8) == 0 {
            return None;
        }
        let cget: CryptedGetF32Fn =
            std::mem::transmute((base + RVA_CRYPTED_F32_GET) as *const c_void);
        let hp = cget((wa + OFF_WORKER_HEALT_ENC) as *const c_void);
        let max_hp = cget((wa + OFF_WORKER_HEALT_MAX_ENC) as *const c_void);
        let satiety = cget((wa + OFF_WORKER_SATIETY_ENC) as *const c_void);
        let base_dmg = *((wa + OFF_WORKER_BASE_DAMAGE) as *const f32);
        if !hp.is_finite() || !max_hp.is_finite() || max_hp <= 0.0 || max_hp > 100_000.0 {
            return None;
        }

        let mut skills = Vec::new();
        let sb = *((wa + OFF_WORKER_SKILLS + OFF_SKILLS_BEGIN) as *const usize);
        let se = *((wa + OFF_WORKER_SKILLS + OFF_SKILLS_END) as *const usize);
        if sb >= 0x10000 && se > sb && (se - sb) % SKILL_ITEM_STRIDE == 0 {
            let scnt = ((se - sb) / SKILL_ITEM_STRIDE).min(32);
            for si in 0..scnt {
                let entry = sb + si * SKILL_ITEM_STRIDE;
                let sdesc = *(entry as *const usize);
                if sdesc < 0x10000 {
                    continue;
                }
                let raw = read_msvc_string(sdesc + OFF_SKILL_DESC_NAME).unwrap_or_default();
                let zh_s = skill_zh_name(&raw);
                let zh = if !zh_s.is_empty() {
                    zh_s.to_string()
                } else if !raw.is_empty() {
                    raw.clone()
                } else {
                    format!("技能#{si}")
                };
                let val = cget((entry + 0x04) as *const c_void);
                let clamped = if val.is_finite() { val.clamp(0.0, 999.0) } else { 0.0 };
                skills.push(WorkerSkillRow {
                    index: si,
                    name: raw,
                    zh,
                    value: clamped,
                });
            }
        }

        Some(SelectedWorkerInfo {
            ptr: wa,
            idx,
            total,
            hp,
            max_hp,
            satiety: if satiety.is_finite() { satiety } else { 0.0 },
            base_dmg: if base_dmg.is_finite() { base_dmg } else { 0.0 },
            skills,
        })
    }
}

pub fn set_worker_hp(worker_ptr: usize, target_hp: f32, also_set_max: bool) -> Result<String, String> {
    if !is_valid_live_worker(worker_ptr) {
        return Err("矮人指针已失效，请重新点选".to_string());
    }
    let val = target_hp.clamp(1.0, 9999.0);
    let base = exe_base();
    unsafe {
        let cget: CryptedGetF32Fn =
            std::mem::transmute((base + RVA_CRYPTED_F32_GET) as *const c_void);
        let cset: CryptedSetF32Fn =
            std::mem::transmute((base + RVA_CRYPTED_F32_SET) as *const c_void);
        let before = cget((worker_ptr + OFF_WORKER_HEALT_ENC) as *const c_void);
        let mx = cget((worker_ptr + OFF_WORKER_HEALT_MAX_ENC) as *const c_void);
        if also_set_max {
            cset((worker_ptr + OFF_WORKER_HEALT_MAX_ENC) as *mut c_void, val);
            cset((worker_ptr + OFF_WORKER_HEALT_ENC) as *mut c_void, val);
            Ok(format!("该角色血量+上限：{before:.0}/{mx:.0} → {val:.0}/{val:.0}"))
        } else {
            let clamped = val.min(mx.max(1.0));
            cset((worker_ptr + OFF_WORKER_HEALT_ENC) as *mut c_void, clamped);
            Ok(format!("该角色血量：{before:.0} → {clamped:.0}/{mx:.0}"))
        }
    }
}

pub fn set_worker_satiety(worker_ptr: usize, target: f32) -> Result<String, String> {
    if !is_valid_live_worker(worker_ptr) {
        return Err("矮人指针已失效，请重新点选".to_string());
    }
    let val = target.clamp(0.0, 100.0);
    let base = exe_base();
    unsafe {
        let cget: CryptedGetF32Fn =
            std::mem::transmute((base + RVA_CRYPTED_F32_GET) as *const c_void);
        let cset: CryptedSetF32Fn =
            std::mem::transmute((base + RVA_CRYPTED_F32_SET) as *const c_void);
        let before = cget((worker_ptr + OFF_WORKER_SATIETY_ENC) as *const c_void);
        cset((worker_ptr + OFF_WORKER_SATIETY_ENC) as *mut c_void, val);
        Ok(format!("该角色饥饿：{before:.0} → {val:.0}"))
    }
}

pub fn set_worker_skill(worker_ptr: usize, skill_idx: usize, target: f32) -> Result<String, String> {
    if !is_valid_live_worker(worker_ptr) {
        return Err("矮人指针已失效，请重新点选".to_string());
    }
    let val = target.clamp(0.0, 100.0);
    let base = exe_base();
    unsafe {
        let sb = *((worker_ptr + OFF_WORKER_SKILLS + OFF_SKILLS_BEGIN) as *const usize);
        let se = *((worker_ptr + OFF_WORKER_SKILLS + OFF_SKILLS_END) as *const usize);
        if sb < 0x10000 || se <= sb || (se - sb) % SKILL_ITEM_STRIDE != 0 {
            return Err("未找到该角色的技能表".to_string());
        }
        let scnt = (se - sb) / SKILL_ITEM_STRIDE;
        if skill_idx >= scnt {
            return Err("技能索引越界".to_string());
        }
        let entry = sb + skill_idx * SKILL_ITEM_STRIDE;
        let sdesc = *(entry as *const usize);
        let raw = if sdesc >= 0x10000 {
            read_msvc_string(sdesc + OFF_SKILL_DESC_NAME).unwrap_or_default()
        } else {
            String::new()
        };
        let zh = skill_zh_name(&raw);
        let label = if !zh.is_empty() { zh } else if !raw.is_empty() { raw.as_str() } else { "技能" };
        let cget: CryptedGetF32Fn =
            std::mem::transmute((base + RVA_CRYPTED_F32_GET) as *const c_void);
        let cset: CryptedSetF32Fn =
            std::mem::transmute((base + RVA_CRYPTED_F32_SET) as *const c_void);
        let before = cget((entry + 0x04) as *const c_void);
        cset((entry + 0x04) as *mut c_void, val);
        Ok(format!("{label}熟练度：{before:.0} → {val:.0}"))
    }
}

pub fn set_worker_all_skills(worker_ptr: usize, delta_or_set: Option<f32>, set_val: f32) -> Result<String, String> {
    if !is_valid_live_worker(worker_ptr) {
        return Err("矮人指针已失效，请重新点选".to_string());
    }
    let base = exe_base();
    unsafe {
        let sb = *((worker_ptr + OFF_WORKER_SKILLS + OFF_SKILLS_BEGIN) as *const usize);
        let se = *((worker_ptr + OFF_WORKER_SKILLS + OFF_SKILLS_END) as *const usize);
        if sb < 0x10000 || se <= sb || (se - sb) % SKILL_ITEM_STRIDE != 0 {
            return Err("未找到该角色的技能表".to_string());
        }
        let scnt = ((se - sb) / SKILL_ITEM_STRIDE).min(32);
        let cget: CryptedGetF32Fn =
            std::mem::transmute((base + RVA_CRYPTED_F32_GET) as *const c_void);
        let cset: CryptedSetF32Fn =
            std::mem::transmute((base + RVA_CRYPTED_F32_SET) as *const c_void);
        let mut updated = 0usize;
        for si in 0..scnt {
            let entry = sb + si * SKILL_ITEM_STRIDE;
            if *(entry as *const usize) < 0x10000 {
                continue;
            }
            let cur = cget((entry + 0x04) as *const c_void);
            let next = match delta_or_set {
                Some(d) => (cur + d).clamp(0.0, 100.0),
                None => set_val.clamp(0.0, 100.0),
            };
            cset((entry + 0x04) as *mut c_void, next);
            updated += 1;
        }
        if let Some(d) = delta_or_set {
            Ok(format!("该角色全部 {updated} 项技能已 +{d:.0}（上限 100）"))
        } else {
            Ok(format!("该角色全部 {updated} 项技能已设为 {set_val:.0}"))
        }
    }
}

pub fn search_warehouse_items(query: &str, max_results: usize) -> Vec<ResourceItemRow> {
    let Some((world, count)) = live_world_ptr() else {
        return Vec::new();
    };
    let base = exe_base();
    let get_cnt: GetResCountFn =
        unsafe { std::mem::transmute((base + RVA_WORLD_GET_RES_COUNT) as *const c_void) };
    let get_ptr: GetResPtrFn =
        unsafe { std::mem::transmute((base + RVA_WORLD_GET_RES_PTR) as *const c_void) };
    let kw = query.trim().to_lowercase();
    let mut out = Vec::new();
    for idx in 0..count {
        let ptr = unsafe { get_ptr(world, idx as i32) };
        if ptr.is_null() {
            continue;
        }
        let pa = ptr as usize;
        let flags = unsafe { *((pa + OFF_RES_FLAGS) as *const u32) };
        if flags & FLAG_RES_SKIP != 0 {
            continue;
        }
        let Some(name) = (unsafe { read_msvc_string(pa + OFF_RES_NAME_SSO) }) else {
            continue;
        };
        if !kw.is_empty() {
            let name_match = name.to_lowercase().contains(&kw);
            let zh_match = if name_match {
                false
            } else {
                crate::zh_names::zh_label(&name).to_lowercase().contains(&kw)
            };
            if !name_match && !zh_match {
                continue;
            }
        }
        let cnt = unsafe { get_cnt(world, idx as i32) };
        out.push(ResourceItemRow {
            id: idx as i32,
            name,
            count: cnt,
        });
        if out.len() >= max_results {
            break;
        }
    }
    out
}

pub fn set_single_item_count(res_id: i32, res_name: &str, target: i32) -> Result<String, String> {
    if target < 0 || target > 99_999 {
        return Err("数量范围请填 0 ~ 99999".to_string());
    }
    let Some((world, count)) = live_world_ptr() else {
        return Err("未找到 World 仓库实例（请先进入存档）".to_string());
    };
    if res_id < 0 || (res_id as usize) >= count {
        return Err(format!("无效物品 ID：{res_id}"));
    }
    let base = exe_base();
    unsafe {
        let get_cnt: GetResCountFn =
            std::mem::transmute((base + RVA_WORLD_GET_RES_COUNT) as *const c_void);
        let chg_cnt: ChangeResCountFn =
            std::mem::transmute((base + RVA_WORLD_CHANGE_RES_COUNT) as *const c_void);
        let before = get_cnt(world, res_id);
        let delta = target - before;
        if delta == 0 {
            return Ok(format!("{res_name} 已经是 {before}（未变动）"));
        }
        let ok = chg_cnt(world, res_id, delta, 0, 0);
        let after = get_cnt(world, res_id);
        if ok != 0 || after == target {
            Ok(format!("{res_name}：{before} → {after}"))
        } else {
            Err(format!("{res_name} 修改未生效（{before} → {after}）"))
        }
    }
}

pub fn read_world_mouse_pos() -> Option<(i32, i32)> {
    let (world, _) = live_world_ptr()?;
    let w = world as usize;
    unsafe {
        let x = *((w + OFF_WORLD_MOUSE_X) as *const i32);
        let y = *((w + OFF_WORLD_MOUSE_Y) as *const i32);
        Some((x, y))
    }
}

/// Byte-verified World::FromViewToWorld (RVA 0x00896ED0, same formula as world_state.rs::read_mouse_world_tile):
/// world_px = screen_pos / scale - view_pos, tile = floor(world_px / block_size).
/// The old `mouse / 60` shortcut ignored camera pan (view_pos) & zoom (scale), drifting the spawn tile
/// by dozens of blocks once the camera moved away from the world origin.
pub fn read_world_mouse_tile() -> Option<(i32, i32)> {
    let (world, _) = live_world_ptr()?;
    let w = world as usize;
    unsafe {
        let mx = *((w + OFF_WORLD_MOUSE_X) as *const i32) as f32;
        let my = *((w + OFF_WORLD_MOUSE_Y) as *const i32) as f32;
        let view_x = *((w + OFF_WORLD_VIEW_POS_X) as *const f32);
        let view_y = *((w + OFF_WORLD_VIEW_POS_Y) as *const f32);
        let bs_i = *((w + OFF_WORLD_BLOCK_SIZE) as *const i32);
        let bss = *((w + OFF_WORLD_BLOCK_SIZE_SCALED) as *const f32);
        if !view_x.is_finite() || !view_y.is_finite() || !bss.is_finite() || bs_i <= 0 {
            return None;
        }
        let bs = bs_i as f32;
        let scale = if bss > 1.0 && (bss / bs).is_finite() { bss / bs } else { 1.0 };
        let tx = ((mx / scale - view_x) / bs).floor() as i32;
        let ty = ((my / scale - view_y) / bs).floor() as i32;
        Some((tx, ty))
    }
}

fn live_creatures_slice() -> Option<(*const *mut c_void, usize)> {
    let base = exe_base();
    if base == 0 {
        return None;
    }
    let mm = unsafe { *((base + RVA_MONSTERS_PTR_GLOBAL) as *const *mut c_void) };
    if mm.is_null() {
        return None;
    }
    let m = mm as usize;
    let begin = unsafe { *((m + OFF_MM_CREATURES_BEGIN) as *const usize) };
    let end = unsafe { *((m + OFF_MM_CREATURES_END) as *const usize) };
    if begin == 0 || end < begin {
        return None;
    }
    let count = (end - begin) / std::mem::size_of::<usize>();
    if count > 4096 {
        return None;
    }
    Some((begin as *const *mut c_void, count))
}

/// Return count of non-worker living creatures in MonstersManager.
pub fn read_monsters_count() -> Option<usize> {
    let (cptr, ccnt) = live_creatures_slice()?;
    let workers = live_workers_slice();
    let base = exe_base();
    let cget: CryptedGetF32Fn =
        unsafe { std::mem::transmute((base + RVA_CRYPTED_F32_GET) as *const c_void) };
    let mut alive = 0usize;
    for i in 0..ccnt {
        let c = unsafe { *cptr.add(i) };
        if c.is_null() {
            continue;
        }
        if let Some((wp, wc)) = workers {
            let mut is_w = false;
            for j in 0..wc {
                if unsafe { *wp.add(j) } == c {
                    is_w = true;
                    break;
                }
            }
            if is_w {
                continue;
            }
        }
        let ca = c as usize;
        let hp = unsafe { cget((ca + OFF_WORKER_HEALT_ENC) as *const c_void) };
        let mx = unsafe { cget((ca + OFF_WORKER_HEALT_MAX_ENC) as *const c_void) };
        if hp.is_finite() && mx.is_finite() && hp > 0.0 && mx > 0.1 && mx < 100_000.0 {
            alive += 1;
        }
    }
    Some(alive)
}

/// Safer alternative to global One-Hit Kill: set HP of all living non-worker creatures to 1.0.
pub fn set_all_monsters_hp_one() -> Result<String, String> {
    let Some((cptr, ccnt)) = live_creatures_slice() else {
        return Err("未找到 MonstersManager 生物列表（请先进入存档）".to_string());
    };
    let workers = live_workers_slice();
    let base = exe_base();
    let cget: CryptedGetF32Fn =
        unsafe { std::mem::transmute((base + RVA_CRYPTED_F32_GET) as *const c_void) };
    let cset: CryptedSetF32Fn =
        unsafe { std::mem::transmute((base + RVA_CRYPTED_F32_SET) as *const c_void) };
    let mut hit = 0usize;
    for i in 0..ccnt {
        let c = unsafe { *cptr.add(i) };
        if c.is_null() {
            continue;
        }
        if let Some((wp, wc)) = workers {
            let mut is_w = false;
            for j in 0..wc {
                if unsafe { *wp.add(j) } == c {
                    is_w = true;
                    break;
                }
            }
            if is_w {
                continue;
            }
        }
        let ca = c as usize;
        unsafe {
            let mx = cget((ca + OFF_WORKER_HEALT_MAX_ENC) as *const c_void);
            let hp = cget((ca + OFF_WORKER_HEALT_ENC) as *const c_void);
            if hp.is_finite() && mx.is_finite() && hp > 1.0 && mx > 0.1 && mx < 100_000.0 {
                cset((ca + OFF_WORKER_HEALT_ENC) as *mut c_void, 1.0);
                hit += 1;
            }
        }
    }
    Ok(format!("已将 {hit} 只存活野怪/非矮人生物压血至 1"))
}

/// Restore HP of all living non-worker creatures back to their untouched max HP.
pub fn restore_all_monsters_hp() -> Result<String, String> {
    let Some((cptr, ccnt)) = live_creatures_slice() else {
        return Err("未找到 MonstersManager 生物列表（请先进入存档）".to_string());
    };
    let workers = live_workers_slice();
    let base = exe_base();
    let cget: CryptedGetF32Fn =
        unsafe { std::mem::transmute((base + RVA_CRYPTED_F32_GET) as *const c_void) };
    let cset: CryptedSetF32Fn =
        unsafe { std::mem::transmute((base + RVA_CRYPTED_F32_SET) as *const c_void) };
    let mut hit = 0usize;
    for i in 0..ccnt {
        let c = unsafe { *cptr.add(i) };
        if c.is_null() {
            continue;
        }
        if let Some((wp, wc)) = workers {
            let mut is_w = false;
            for j in 0..wc {
                if unsafe { *wp.add(j) } == c {
                    is_w = true;
                    break;
                }
            }
            if is_w {
                continue;
            }
        }
        let ca = c as usize;
        unsafe {
            let mx = cget((ca + OFF_WORKER_HEALT_MAX_ENC) as *const c_void);
            let hp = cget((ca + OFF_WORKER_HEALT_ENC) as *const c_void);
            if hp.is_finite() && mx.is_finite() && hp > 0.0 && hp < mx && mx > 0.1 && mx < 100_000.0 {
                cset((ca + OFF_WORKER_HEALT_ENC) as *mut c_void, mx);
                hit += 1;
            }
        }
    }
    Ok(format!("已将 {hit} 只存活野怪/非矮人生物恢复满血"))
}

// Byte-verified RVAs & offsets for speed, shelter bounds, and debug house draw
const RVA_GAME_PTR_GLOBAL: usize = 0x00E9_0560; // Game* (from FastPanelDialog::RefreshGameSpeed)
const OFF_GAME_SPEED: usize = 0x158;            // f32 Game::m_game_speed
const OFF_WORLD_HOUSES: usize = 0x1A0;          // World::m_houses (Houses*)
const OFF_HOUSES_BEGIN: usize = 0x08;           // House** begin
const OFF_HOUSES_END: usize = 0x0C;             // House** end
const OFF_HOUSE_VALID: usize = 0x14;            // u8 is_valid
const OFF_HOUSE_MIN_X: usize = 0x4C;
const OFF_HOUSE_MIN_Y: usize = 0x50;
const OFF_HOUSE_MAX_X: usize = 0x54;
const OFF_HOUSE_MAX_Y: usize = 0x58;
const RVA_CHEAT_DRAW_HOUSES: usize = 0x00E9_5A8F;

static RVA_CHEAT_DRAW_HOUSES_LIVE: AtomicUsize = AtomicUsize::new(RVA_CHEAT_DRAW_HOUSES);

#[derive(Clone, Copy, Debug)]
pub struct ShelterBounds {
    pub rooms: usize,
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

pub fn read_game_speed() -> Option<f32> {
    let base = exe_base();
    if base == 0 {
        return None;
    }
    unsafe {
        let game = *((base + RVA_GAME_PTR_GLOBAL) as *const usize);
        if game < 0x10000 {
            return None;
        }
        let sp = *((game + OFF_GAME_SPEED) as *const f32);
        if sp.is_finite() && sp >= 0.0 && sp <= 20.0 {
            Some(sp)
        } else {
            None
        }
    }
}

pub fn set_game_speed(speed: f32) -> Result<String, String> {
    if !(0.25..=10.0).contains(&speed) {
        return Err("倍速范围需在 0.25 ~ 10 之间".to_string());
    }
    let base = exe_base();
    if base == 0 {
        return Err("无法获取主模块基址".to_string());
    }
    unsafe {
        let game = *((base + RVA_GAME_PTR_GLOBAL) as *const usize);
        if game < 0x10000 {
            return Err("Game 实例尚未就绪，请先进入存档".to_string());
        }
        *((game + OFF_GAME_SPEED) as *mut f32) = speed;
    }
    Ok(format!("已设置游戏倍速为 {speed:.1}×"))
}

pub fn read_shelter_bounds() -> Option<ShelterBounds> {
    let base = exe_base();
    if base == 0 {
        return None;
    }
    unsafe {
        let world = *((base + RVA_WORLD_PTR_GLOBAL) as *const usize);
        if world < 0x10000 {
            return None;
        }
        let houses = *((world + OFF_WORLD_HOUSES) as *const usize);
        if houses < 0x10000 {
            return None;
        }
        let begin = *((houses + OFF_HOUSES_BEGIN) as *const usize);
        let end = *((houses + OFF_HOUSES_END) as *const usize);
        if begin < 0x10000 || end <= begin || (end - begin) % 4 != 0 {
            return None;
        }
        let count = (end - begin) / 4;
        if count > 512 {
            return None;
        }
        let (mut min_x, mut min_y) = (f32::MAX, f32::MAX);
        let (mut max_x, mut max_y) = (f32::MIN, f32::MIN);
        let mut rooms = 0usize;
        for i in 0..count {
            let h = *((begin + i * 4) as *const usize);
            if h < 0x10000 || *((h + OFF_HOUSE_VALID) as *const u8) == 0 {
                continue;
            }
            let x0 = *((h + OFF_HOUSE_MIN_X) as *const f32);
            let y0 = *((h + OFF_HOUSE_MIN_Y) as *const f32);
            let x1 = *((h + OFF_HOUSE_MAX_X) as *const f32);
            let y1 = *((h + OFF_HOUSE_MAX_Y) as *const f32);
            if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() || x1 <= x0 || y1 <= y0 {
                continue;
            }
            min_x = min_x.min(x0);
            min_y = min_y.min(y0);
            max_x = max_x.max(x1);
            max_y = max_y.max(y1);
            rooms += 1;
        }
        if rooms == 0 {
            None
        } else {
            Some(ShelterBounds { rooms, min_x, min_y, max_x, max_y })
        }
    }
}

pub fn set_draw_houses_debug(on: bool) -> Result<String, String> {
    let base = exe_base();
    if base == 0 {
        return Err("无法获取主模块基址".to_string());
    }
    let rva = RVA_CHEAT_DRAW_HOUSES_LIVE.load(Ordering::Relaxed);
    unsafe {
        *((base + rva) as *mut u8) = if on { 1 } else { 0 };
    }
    Ok(if on {
        "已开启原生房屋边框调试显示 (Cheat::DrawHouses)".to_string()
    } else {
        "已关闭原生房屋边框调试显示".to_string()
    })
}

const RVA_MONSTERS_ADD_CREATURE: usize = 0x005D_9BC0; // MonstersManager::AddCreature(BaseString, *const [i32;2], u32, u32) (ret 0x24)

#[repr(C)]
struct NativeBaseString {
    data: [u8; 16],
    len: usize,
    cap: usize,
}

impl NativeBaseString {
    fn from_inline(s: &str) -> Result<Self, String> {
        let bytes = s.as_bytes();
        if bytes.len() > 15 {
            return Err(format!("生物名超过 SSO 上限 (15 字节): {s}"));
        }
        let mut data = [0u8; 16];
        data[..bytes.len()].copy_from_slice(bytes);
        Ok(Self {
            data,
            len: bytes.len(),
            cap: 15,
        })
    }
}

type AddCreatureFn =
    unsafe extern "thiscall" fn(*mut c_void, NativeBaseString, *const [i32; 2], u32, u32);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SpawnMode {
    Roof = 0,
    RandomPerimeter = 1,
    Mouse = 2,
}

fn next_rand_u64() -> u64 {
    use std::sync::atomic::AtomicU64;
    use std::time::{SystemTime, UNIX_EPOCH};
    static SEED: AtomicU64 = AtomicU64::new(0);
    let mut x = SEED.load(Ordering::Relaxed);
    if x == 0 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15);
        x = nanos ^ 0xA5A5_5A5A_1234_5678;
    }
    // xorshift64*
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    SEED.store(x, Ordering::Relaxed);
    x.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

/// Spawns `count` creatures by exact XML name using the selected mode:
/// - `Roof`: right above the shelter roof center (legacy behavior)
/// - `RandomPerimeter`: randomly along the shelter perimeter (+10 tiles outside the green box)
/// - `Mouse`: at the last world tile hovered outside the ImGui window
pub fn spawn_monsters_near_shelter(
    creature_name: &str,
    count: usize,
    mode: SpawnMode,
    last_world_tile: Option<(i32, i32)>,
) -> Result<String, String> {
    let count = count.clamp(1, 20);
    // Validate SSO length before calling into game engine
    let _ = NativeBaseString::from_inline(creature_name)?;

    let base = exe_base();
    if base == 0 {
        return Err("无法获取主模块基址".to_string());
    }
    let mm = unsafe { *((base + RVA_MONSTERS_PTR_GLOBAL) as *const *mut c_void) };
    if mm.is_null() {
        return Err("MonstersManager 尚未就绪，请先进入存档".to_string());
    }

    let sb_opt = read_shelter_bounds();
    let mouse_tile = last_world_tile.or_else(|| {
        read_world_mouse_tile().map(|(tx, ty)| (tx.max(1), ty.max(1)))
    });

    // Roof / RandomPerimeter 一定要有封闭庇护所（World::m_houses 非空）。没有时不再静默退回
    // mouse_tile（那会让「随机外围/屋顶」实际变成鼠标处生成，用户以为模式没生效），而是明确报错。
    if matches!(mode, SpawnMode::Roof | SpawnMode::RandomPerimeter) && sb_opt.is_none() {
        return Err(
            "当前无封闭庇护所，未按屋顶/外围生成；请先建封闭屋子或切到「鼠标处」模式".to_string(),
        );
    }

    let add_fn: AddCreatureFn =
        unsafe { std::mem::transmute((base + RVA_MONSTERS_ADD_CREATURE) as *const c_void) };

    let mut first_cell = (0i32, 0i32);
    let src_label: &str;

    match mode {
        SpawnMode::Mouse => {
            let (bx, by) = mouse_tile.ok_or_else(|| "尚未记录鼠标游戏世界位置，请先在地图上移动鼠标".to_string())?;
            src_label = "鼠标";
            first_cell = (bx, by);
            for i in 0..count {
                let ox = (i as i32 - (count as i32) / 2) * 2;
                let cell = [(bx + ox).max(2), by.max(2)];
                let name_arg = NativeBaseString::from_inline(creature_name)?;
                unsafe { add_fn(mm, name_arg, &cell, 1, 0); }
            }
        }
        SpawnMode::RandomPerimeter => {
            let sb = sb_opt.expect("checked above: RandomPerimeter requires shelter");
            let pad = 10.0f32;
            let x0 = (sb.min_x.min(sb.max_x) - pad).max(2.0);
            let x1 = sb.min_x.max(sb.max_x) + pad;
            let y0 = (sb.min_y.min(sb.max_y) - pad).max(2.0);
            let y1 = sb.min_y.max(sb.max_y) + pad;
            src_label = "庇护所外围±10格";
            for i in 0..count {
                let r1 = next_rand_u64();
                let r2 = next_rand_u64();
                let frac = ((r2 & 0xFFFF) as f32) / 65535.0;
                let side = r1 % 4;
                let (cx, cy) = match side {
                    0 => (x0, y0 + (y1 - y0) * frac), // left
                    1 => (x1, y0 + (y1 - y0) * frac), // right
                    2 => (x0 + (x1 - x0) * frac, y0), // top
                    _ => (x0 + (x1 - x0) * frac, y1), // bottom
                };
                let cell = [cx.round().max(2.0) as i32, cy.round().max(2.0) as i32];
                if i == 0 {
                    first_cell = (cell[0], cell[1]);
                }
                let name_arg = NativeBaseString::from_inline(creature_name)?;
                unsafe { add_fn(mm, name_arg, &cell, 1, 0); }
            }
        }
        SpawnMode::Roof => {
            let sb = sb_opt.expect("checked above: Roof requires shelter");
            let bx = ((sb.min_x + sb.max_x) * 0.5).round() as i32;
            let by = (sb.min_y.min(sb.max_y) - 1.0).round().max(1.0) as i32;
            src_label = "屋顶";
            first_cell = (bx, by);
            for i in 0..count {
                let ox = (i as i32 - (count as i32) / 2) * 2;
                let cell = [(bx + ox).max(2), by.max(2)];
                let name_arg = NativeBaseString::from_inline(creature_name)?;
                unsafe { add_fn(mm, name_arg, &cell, 1, 0); }
            }
        }
    }

    let ohk_warn = if ONE_HIT_KILL.load(Ordering::Relaxed) {
        "⚠ 全局秒杀开启中：任何>0伤害都会即死（含飞行器直伤/环境伤害），观察召唤结果请先关闭 | "
    } else {
        ""
    };
    Ok(format!("{ohk_warn}已在{src_label} ({},{}) 召唤 {count} 只 {creature_name}", first_cell.0, first_cell.1))
}
