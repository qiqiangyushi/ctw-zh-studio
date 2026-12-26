//! Standalone shelter-perimeter patrol & auto-defense DLL for **Flight Tech (`飞行科技`)**.
//!
//! - Zero D3D11 / ImGui / WndProc hooks — safe alongside any other mod.
//! - Pins its own module handle (`GET_MODULE_HANDLE_EX_FLAG_PIN`) so exit never crashes.
//! - Hooks `AlienDroneLogic::Update` (0x002630F0) and tracks only Flight Tech's own
//!   flying guardians (initial `activity_radius` == 30 or 32; never touches vanilla 20).
//! - Reads the player's real built shelter/house green box (`World->m_houses`, `+0x1A0`),
//!   keeps each guardian patrolling right across `[min_x - 8 .. max_x + 8]` around the
//!   shelter, and actively zaps living hostile monsters approaching the shelter.

use std::collections::{HashMap, HashSet};
use std::ffi::{c_int, c_void};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::Mutex;

use hudhook::mh::{MH_CreateHook, MH_EnableHook, MH_Initialize, MH_STATUS};
use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleA, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_PIN,
};
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

// Byte-verified RVAs & offsets for CraftWorld.exe (Steam v1.11.016, PE32 x86)
const RVA_WORLD_PTR_GLOBAL: usize = 0x00EB_2650;      // WorldInstance::m_world (World*)
const RVA_AI_MANAGER_PTR_GLOBAL: usize = 0x00E9_054C; // AIManager*
const RVA_MONSTERS_PTR_GLOBAL: usize = 0x00E9_0D18;   // MonstersManager*
const RVA_WORLD_GET_RES_PTR: usize = 0x0089_9930;     // CraftResource* __thiscall(World*, i32 res_id)
const RVA_MONSTERS_UPDATE: usize = 0x005D_EFD0;       // void __thiscall(MonstersManager*, f32 dt)
const RVA_ALIEN_DRONE_UPDATE: usize = 0x0026_30F0;    // void __thiscall(AlienDroneLogic*, f32 dt)
const RVA_DRONE_HAS_COLLECT: usize = 0x0026_8290;     // bool __thiscall(AlienDroneLogic*)
const RVA_GAME_CAST_MAGIC: usize = 0x0044_0050;       // void __thiscall(Game*, const vec2*, CraftResource*)
const RVA_MFIREBALL_ON_FIRED: usize = 0x005A_0FB0;    // void __thiscall(MFireball*, usize)
const RVA_TRANSFORM_GET_POS: usize = 0x007C_9770;     // const [f32;2]* __thiscall(Transform*)
const RVA_TRANSFORM_SET_POS: usize = 0x007C_9DC0;     // void __thiscall(Transform*, const [f32;2]*)
const RVA_IENEMY_CHECK_ID: usize = 0x003E_9730;       // bool __thiscall(IEnemyBase*, u32 id)
const RVA_BATTLE_GET_HEALT: usize = 0x0027_1DF0;      // f32 __thiscall(IEnemyBase*)
const RVA_BATTLE_GET_HEALT_MAX: usize = 0x0027_1E00;  // f32 __thiscall(IEnemyBase*)
const RVA_CREATURE_KILL: usize = 0x0036_9E20;         // void __thiscall(Creature*)
const OFF_IENEMY_VTABLE_ON_ATTACK: usize = 0x58;      // void __thiscall(IEnemyBase*, attacker, f32 dmg, u32 flags)

const OFF_RES_NAME_SSO: usize = 0x04;     // verified in overlay/src/game_api.rs (CraftResource*)
const OFF_CAST_PROPS_RES_ID: usize = 0x50; // verified at Game::OnMouseClick 0x451f18: push [edx+0x50]
const OFF_CREATURE_NAME_SSO: usize = 0x158; // verified via Battle::GetName (c+0x568-0x410 = c+0x158)

const PROP_HEALT: u32 = 0x16;
const PROP_RADIUS: u32 = 0x7B;
const ID_CREATURE: u32 = 0x0400;   // flying_turret_drone & flying_tesla_drone
const ID_DWARF_ALLY: u32 = 0x0040; // friendly dwarf allies

const OFF_WORLD_RES_BEGIN: usize = 0x1C;  // CraftResource* array begin (stride 0x298)
const OFF_WORLD_RES_END: usize = 0x20;    // CraftResource* array end
const CRAFT_RESOURCE_STRIDE: usize = 0x298;
const OFF_WORLD_HOUSES: usize = 0x1A0;
const OFF_HOUSES_BEGIN: usize = 0x08;
const OFF_HOUSES_END: usize = 0x0C;
const OFF_HOUSE_VALID: usize = 0x14;
const OFF_HOUSE_MIN_X: usize = 0x4C;
const OFF_HOUSE_MIN_Y: usize = 0x50;
const OFF_HOUSE_MAX_X: usize = 0x54;
const OFF_HOUSE_MAX_Y: usize = 0x58;

const OFF_AI_WORKERS_BEGIN: usize = 0x40;
const OFF_AI_WORKERS_END: usize = 0x44;
const OFF_MM_CREATURES_BEGIN: usize = 0x0C;
const OFF_MM_CREATURES_END: usize = 0x10;
const OFF_CREATURE_TRANSFORM: usize = 0x74;    // Transform* (byte-verified in AI::SetPositionCell 0x222405)
const OFF_CREATURE_DIRTY: usize = 0x400;       // u8 dirty flag
const OFF_CREATURE_CELL_X1: usize = 0x410;
const OFF_CREATURE_CELL_Y1: usize = 0x414;
const OFF_CREATURE_CELL_X2: usize = 0x418;
const OFF_CREATURE_CELL_Y2: usize = 0x41C;
const OFF_CREATURE_POS_X: usize = 0x428;       // f32 world px (verified in Battle::GetEnemyPosition)
const OFF_CREATURE_POS_Y: usize = 0x42C;       // f32 world px
const OFF_CREATURE_BATTLE_ENTITY: usize = 0x568;
const OFF_BE_HEALT: usize = 0x68;
const OFF_BE_HEALT_MAX: usize = 0x6C;

const OFF_DRONE_TRANSFORM: usize = 0x14;       // Transform* (byte-verified in AlienDroneLogic::Update)
const OFF_TRANSFORM_POS_X: usize = 0x1C;       // f32 pixels (1 tile = 60 px)
const OFF_TRANSFORM_POS_Y: usize = 0x20;       // f32 pixels

const OFF_FIREBALL_TRANSFORM: usize = 0x28;    // Transform* (byte-verified in MFireball::OnFired)
const OFF_FIREBALL_ITEM: usize = 0x164;        // Item* (byte-verified in MFireball::OnFired)
const OFF_ITEM_PROPERTIES: usize = 0x10;       // Properties subobject

const OFF_DRONE_ENERGY: usize = 0x15C;          // f32 energy
const OFF_DRONE_ACTIVITY_RADIUS: usize = 0x170; // i32 activity_radius
const OFF_DRONE_WEIGHT_PATROL: usize = 0x174;   // i32 weight_patrol
const OFF_DRONE_WEIGHT_DIG: usize = 0x178;
const OFF_DRONE_WEIGHT_RETURN: usize = 0x17C;
const OFF_DRONE_WEIGHT_COLLECT: usize = 0x180;
const OFF_DRONE_WEIGHT_REPAIR: usize = 0x184;
const OFF_DRONE_WEIGHT_TREE: usize = 0x188;
const OFF_DRONE_PATROL_MIN: usize = 0x190;
const OFF_DRONE_PATROL_MAX: usize = 0x194;

const SIG_RADIUS_TURRET: i32 = 30;
const SIG_RADIUS_TESLA: i32 = 32;
const OUTER_PAD_TILES: f32 = 8.0;
const PX_PER_TILE: f32 = 60.0;
const PATROL_SPEED_PX: f32 = 100.0; // smooth 1.67 tiles/s
const ZAP_COOLDOWN_SEC: f32 = 0.6;
const ZAP_RANGE_PX: f32 = 18.0 * PX_PER_TILE; // reaches down across roof & inside shelter
const ZAP_DAMAGE: f32 = 10.0;

type WorldGetResPtrFn = unsafe extern "thiscall" fn(*const c_void, i32) -> *const c_void;
type MonstersUpdateFn = unsafe extern "thiscall" fn(*mut c_void, f32);
type DroneUpdateFn = unsafe extern "thiscall" fn(*mut c_void, f32);
type DroneHasCollectFn = unsafe extern "thiscall" fn(*mut c_void) -> bool;
type GameCastMagicFn = unsafe extern "thiscall" fn(*mut c_void, *const u8, *const c_void) -> u32;
type FireballOnFiredFn = unsafe extern "thiscall" fn(*mut c_void, usize);
type TransformGetPosFn = unsafe extern "thiscall" fn(*const c_void) -> *const [f32; 2];
type TransformSetPosFn = unsafe extern "thiscall" fn(*mut c_void, *const [f32; 2]);
type GetHealtFn = unsafe extern "thiscall" fn(*const c_void) -> f32;
type OnAttackFn = unsafe extern "thiscall" fn(*mut c_void, *const c_void, f32, u32);
type CheckIdFn = unsafe extern "thiscall" fn(*const c_void, u32) -> bool;
type CreatureKillFn = unsafe extern "thiscall" fn(*mut c_void);

static EXE_BASE: AtomicUsize = AtomicUsize::new(0);
static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
static PURGE_CHECKED: AtomicBool = AtomicBool::new(false);
static PTERO_DIAG_DONE: AtomicBool = AtomicBool::new(false);
static F9_HELD: AtomicBool = AtomicBool::new(false);
static DRONE_Y_DIAG_DONE: AtomicBool = AtomicBool::new(false);
static ZAP_DIAG_DONE: AtomicBool = AtomicBool::new(false);
static DISMISS_RES_ID: AtomicI32 = AtomicI32::new(-1);
static DISMISS_CACHE_DONE: AtomicBool = AtomicBool::new(false);
static mut ORIG_MONSTERS_UPDATE: Option<MonstersUpdateFn> = None;
static mut ORIG_DRONE_UPDATE: Option<DroneUpdateFn> = None;
static mut ORIG_DRONE_HAS_COLLECT: Option<DroneHasCollectFn> = None;
static mut ORIG_GAME_CAST_MAGIC: Option<GameCastMagicFn> = None;
static mut ORIG_FIREBALL_ON_FIRED: Option<FireballOnFiredFn> = None;

struct DronePatrol {
    idx: usize,
    dir: f32,
    patrol_x: f32,
    patrol_init: bool,
    zap_timer: f32,
    phase: f32,
    logged_pos: bool,
    tf: usize,
}

struct State {
    tracked: HashMap<usize, DronePatrol>,
    ptero_tracked: HashMap<usize, DronePatrol>,
    ignored: HashSet<usize>,
    next_idx: usize,
    next_ptero_idx: usize,
    last_logged_bbox: Option<(i32, i32, i32, i32, i32)>,
    zap_log_count: u32,
    cast_log_count: u32,
    mm_frames: u32,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static LOG_LOCK: Mutex<()> = Mutex::new(());

fn purge_flag_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| {
            p.parent()
                .map(|d| d.join("mods").join("ctw_rail_turret_proto").join("purge_once.flag"))
        })
        .unwrap_or_else(|| PathBuf::from("purge_once.flag"))
}

fn log_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("flight_tech.log")))
        .unwrap_or_else(|| PathBuf::from("flight_tech.log"))
}

fn log_line(msg: &str) {
    let _g = LOG_LOCK.lock();
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_path()) {
        let _ = writeln!(f, "[flight_tech] {msg}");
    }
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

unsafe fn read_shelter_bbox() -> Option<(f32, f32, f32, f32, usize)> {
    let base = exe_base();
    if base == 0 {
        return None;
    }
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
    let mut valid_count = 0usize;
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
        valid_count += 1;
    }
    if valid_count == 0 {
        None
    } else {
        Some((min_x, min_y, max_x, max_y, valid_count))
    }
}

unsafe fn read_drone_transform(logic_ptr: usize) -> Option<usize> {
    let tf = *((logic_ptr + OFF_DRONE_TRANSFORM) as *const usize);
    if tf < 0x10000 {
        return None;
    }
    let (x, y) = get_transform_pos(tf)?;
    if x.is_finite() && y.is_finite() && x.abs() < 200_000.0 && y.abs() < 200_000.0 {
        Some(tf)
    } else {
        None
    }
}

unsafe fn get_transform_pos(tf: usize) -> Option<(f32, f32)> {
    let base = exe_base();
    if base == 0 || tf < 0x10000 {
        return None;
    }
    let f: TransformGetPosFn = std::mem::transmute(base + RVA_TRANSFORM_GET_POS);
    let ptr = f(tf as *const c_void);
    if ptr.is_null() {
        return None;
    }
    let pos = *ptr;
    if pos[0].is_finite() && pos[1].is_finite() {
        Some((pos[0], pos[1]))
    } else {
        None
    }
}

unsafe fn set_transform_pos(tf: usize, x: f32, y: f32) {
    let base = exe_base();
    if base == 0 || tf < 0x10000 {
        return;
    }
    let f: TransformSetPosFn = std::mem::transmute(base + RVA_TRANSFORM_SET_POS);
    let pos = [x, y];
    f(tf as *mut c_void, &pos);
}

unsafe fn creature_has_id(creature: usize, id: u32) -> bool {
    let base = exe_base();
    if base == 0 || creature < 0x10000 {
        return false;
    }
    let f: CheckIdFn = std::mem::transmute(base + RVA_IENEMY_CHECK_ID);
    f((creature + OFF_CREATURE_BATTLE_ENTITY) as *const c_void, id)
}

unsafe fn read_msvc_string(addr: usize) -> Option<String> {
    if addr < 0x10000 {
        return None;
    }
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
    if (ptr as usize) < 0x10000 {
        return None;
    }
    let slice = std::slice::from_raw_parts(ptr, len);
    let s = std::str::from_utf8(slice).ok()?;
    if s.bytes().all(|b| b.is_ascii_graphic() || b == b' ') {
        Some(s.to_owned())
    } else {
        None
    }
}

/// Sets both a Creature's Transform and its AI/Battle cached position & cell fields.
unsafe fn set_creature_pos(c: usize, c_tf: usize, x: f32, y: f32) {
    set_transform_pos(c_tf, x, y);
    if c >= 0x10000 {
        let cx = (x / PX_PER_TILE).floor() as i32;
        let cy = (y / PX_PER_TILE).floor() as i32;
        *((c + OFF_CREATURE_POS_X) as *mut f32) = x;
        *((c + OFF_CREATURE_POS_Y) as *mut f32) = y;
        *((c + OFF_CREATURE_CELL_X1) as *mut i32) = cx;
        *((c + OFF_CREATURE_CELL_Y1) as *mut i32) = cy;
        *((c + OFF_CREATURE_CELL_X2) as *mut i32) = cx;
        *((c + OFF_CREATURE_CELL_Y2) as *mut i32) = cy;
        *((c + OFF_CREATURE_DIRTY) as *mut u8) = 1;
    }
}

/// Scans `World::m_craft_resources` once to cache the exact `res_id` of `"flight_dismiss"`
/// (works on every player's PC regardless of mod load order).
unsafe fn cache_dismiss_res_id(base: usize) {
    if DISMISS_CACHE_DONE.load(Ordering::Relaxed) {
        return;
    }
    let world = *((base + RVA_WORLD_PTR_GLOBAL) as *const usize);
    if world < 0x10000 {
        return;
    }
    let begin = *((world + OFF_WORLD_RES_BEGIN) as *const usize);
    let end = *((world + OFF_WORLD_RES_END) as *const usize);
    if begin < 0x10000 || end <= begin {
        return;
    }
    let count = (end - begin) / CRAFT_RESOURCE_STRIDE;
    if count == 0 || count > 10_000 {
        return;
    }
    DISMISS_CACHE_DONE.store(true, Ordering::SeqCst);
    let get_ptr: WorldGetResPtrFn = std::mem::transmute(base + RVA_WORLD_GET_RES_PTR);
    let mut found_id: i32 = -1;
    let mut named_ok: usize = 0;
    let mut tail_names: Vec<String> = Vec::new();
    for idx in 0..count {
        let rp = get_ptr(world as *const c_void, idx as i32);
        if rp.is_null() {
            continue;
        }
        let nm = read_msvc_string(rp as usize + OFF_RES_NAME_SSO);
        if let Some(ref s) = nm {
            named_ok += 1;
            if s == "flight_dismiss" {
                found_id = idx as i32;
            }
            if idx + 8 >= count {
                tail_names.push(format!("{idx}={s}"));
            }
        } else if idx + 8 >= count {
            let b = std::slice::from_raw_parts(rp as *const u8, 28);
            let hx = b.iter().map(|v| format!("{v:02X}")).collect::<Vec<_>>().join("");
            tail_names.push(format!("{idx}=<hex:{hx}>"));
        }
    }
    let sample0 = {
        let rp = get_ptr(world as *const c_void, 0);
        if !rp.is_null() {
            let nm0 = read_msvc_string(rp as usize + OFF_RES_NAME_SSO);
            let b = std::slice::from_raw_parts(rp as *const u8, 28);
            let hx = b.iter().map(|v| format!("{v:02X}")).collect::<Vec<_>>().join("");
            format!("0={nm0:?} hex={hx}")
        } else {
            "0=null".to_owned()
        }
    };
    DISMISS_RES_ID.store(found_id, Ordering::SeqCst);
    log_line(&format!(
        "Cached flight_dismiss res_id={found_id} (named_ok={named_ok}/{count}) {sample0}"
    ));
    log_line(&format!("Tail resources: {}", tail_names.join(" | ")));
}

/// Resolves `res_ptr` passed to `Game::CastMagic` to its `CraftResource` name via `res_id` at `+0x50`
/// and `World::GetResourcePtr` (`0x0089_9930`).
unsafe fn find_resource_name_by_props(base: usize, props_ptr: usize) -> (i32, Option<String>) {
    if base == 0 || props_ptr < 0x10000 {
        return (-1, None);
    }
    cache_dismiss_res_id(base);
    let world = *((base + RVA_WORLD_PTR_GLOBAL) as *const usize);
    if world < 0x10000 {
        return (-1, None);
    }
    let res_id = *((props_ptr + OFF_CAST_PROPS_RES_ID) as *const i32);
    if (0..10_000).contains(&res_id) {
        let get_ptr: WorldGetResPtrFn = std::mem::transmute(base + RVA_WORLD_GET_RES_PTR);
        let rp = get_ptr(world as *const c_void, res_id);
        if !rp.is_null() {
            let nm = read_msvc_string(rp as usize + OFF_RES_NAME_SSO);
            if nm.is_some() {
                return (res_id, nm);
            }
        }
    }
    (res_id, None)
}

unsafe fn read_creature_name(c: usize) -> Option<String> {
    read_msvc_string(c + OFF_CREATURE_NAME_SSO)
        .or_else(|| read_msvc_string(c + OFF_CREATURE_NAME_SSO + 4))
}

fn is_flight_guard_name(name: &str) -> bool {
    name == "flying_turret_drone" || name == "flying_tesla_drone"
}

unsafe fn is_worker_ptr(c: usize, wb: usize, wc: usize) -> bool {
    for j in 0..wc {
        if *((wb + j * 4) as *const usize) == c {
            return true;
        }
    }
    false
}

/// Returns true if `creature` is a living non-worker hostile enemy (reads real CryptedVariable HP via Battle::GetHealt).
unsafe fn read_creature_hp(base: usize, c: usize) -> Option<(f32, f32)> {
    if base == 0 || c < 0x10000 {
        return None;
    }
    let be = (c + OFF_CREATURE_BATTLE_ENTITY) as *const c_void;
    let get_hp: GetHealtFn = std::mem::transmute(base + RVA_BATTLE_GET_HEALT);
    let get_mx: GetHealtFn = std::mem::transmute(base + RVA_BATTLE_GET_HEALT_MAX);
    let hp = get_hp(be);
    let mx = get_mx(be);
    if hp.is_finite() && mx.is_finite() && mx > 0.1 && mx < 100_000.0 {
        Some((hp, mx))
    } else {
        None
    }
}

/// Deals real damage to a creature via `IEnemyBase::OnAttack` (`vtable+0x58`), same call as vanilla fireball.
unsafe fn apply_enemy_damage(c: usize, dmg: f32) {
    let ie = (c + OFF_CREATURE_BATTLE_ENTITY) as *mut c_void;
    let vt = *(ie as *const usize);
    if vt < 0x10000 {
        return;
    }
    let fn_addr = *((vt + OFF_IENEMY_VTABLE_ON_ATTACK) as *const usize);
    if fn_addr < 0x10000 {
        return;
    }
    let on_attack: OnAttackFn = std::mem::transmute(fn_addr);
    on_attack(ie, std::ptr::null(), -dmg.abs(), 0x80);
}

/// Zap/attack the nearest living non-worker, non-friendly monster near the guard / shelter green box.
unsafe fn try_zap_monster(
    drone_tf: usize,
    drone_x: f32,
    drone_y: f32,
    box_px: (f32, f32, f32, f32),
) -> Option<(f32, f32, f32)> {
    let base = exe_base();
    let mm = *((base + RVA_MONSTERS_PTR_GLOBAL) as *const usize);
    if mm < 0x10000 {
        return None;
    }
    let cb = *((mm + OFF_MM_CREATURES_BEGIN) as *const usize);
    let ce = *((mm + OFF_MM_CREATURES_END) as *const usize);
    if cb < 0x10000 || ce <= cb || (ce - cb) % 4 != 0 {
        return None;
    }
    let ccnt = ((ce - cb) / 4).min(512);

    let ai = *((base + RVA_AI_MANAGER_PTR_GLOBAL) as *const usize);
    let (wb, wc) = if ai >= 0x10000 {
        let b = *((ai + OFF_AI_WORKERS_BEGIN) as *const usize);
        let e = *((ai + OFF_AI_WORKERS_END) as *const usize);
        if b >= 0x10000 && e > b && (e - b) % 4 == 0 {
            (b, ((e - b) / 4).min(128))
        } else {
            (0, 0)
        }
    } else {
        (0, 0)
    };

    let mut best_c: usize = 0;
    let mut best_dist = f32::MAX;
    let mut best_pos = (0.0f32, 0.0f32);
    let mut best_est_hp = 0.0f32;
    let do_zap_diag = !ZAP_DIAG_DONE.load(Ordering::Relaxed);
    let mut diag_sample = String::new();
    let mut diag_candidates = 0usize;
    let mut diag_skipped_id = 0usize;
    let mut diag_skipped_hp = 0usize;

    for i in 0..ccnt {
        let c = *((cb + i * 4) as *const usize);
        if c < 0x10000 || is_worker_ptr(c, wb, wc) {
            continue;
        }
        let cname = read_creature_name(c);
        if let Some(ref name) = cname {
            if is_flight_guard_name(name)
                || matches!(
                    name.as_str(),
                    "sheep" | "yak" | "duck" | "toad" | "fish_red" | "fish_china" | "ball_fish" | "elven_mage"
                )
            {
                continue;
            }
        }
        let id_c = creature_has_id(c, ID_CREATURE);
        let id_a = creature_has_id(c, ID_DWARF_ALLY);
        if id_c || id_a {
            diag_skipped_id += 1;
            continue;
        }
        let c_tf = *((c + OFF_CREATURE_TRANSFORM) as *const usize);
        if c_tf < 0x10000 || c_tf == drone_tf {
            continue;
        }
        let hp_opt = read_creature_hp(base, c);
        if do_zap_diag && diag_sample.is_empty() {
            let pos = get_transform_pos(c_tf).unwrap_or((-1.0, -1.0));
            diag_sample = format!(
                "name={:?} hp={hp_opt:?} pos=({:.0},{:.0})",
                cname, pos.0, pos.1
            );
        }
        let Some((hp, _mx)) = hp_opt else {
            diag_skipped_hp += 1;
            continue;
        };
        if hp <= 0.0 {
            continue;
        }
        diag_candidates += 1;
        let Some((cx, cy)) = get_transform_pos(c_tf) else { continue };
        // Target monsters inside the shelter green box (+ outer pad) OR close to the guard
        let in_zone = cx >= box_px.0 - OUTER_PAD_TILES * PX_PER_TILE
            && cx <= box_px.2 + OUTER_PAD_TILES * PX_PER_TILE
            && cy >= box_px.1 - 6.0 * PX_PER_TILE
            && cy <= box_px.3 + 4.0 * PX_PER_TILE;
        let dx = cx - drone_x;
        let dy = cy - drone_y;
        let dist = (dx * dx + dy * dy).sqrt();
        if (in_zone || dist <= ZAP_RANGE_PX) && dist < best_dist {
            best_dist = dist;
            best_c = c;
            best_pos = (cx, cy);
            best_est_hp = (hp - ZAP_DAMAGE).max(0.0);
        }
    }

    if do_zap_diag && (diag_candidates > 0 || !diag_sample.is_empty()) {
        ZAP_DIAG_DONE.store(true, Ordering::SeqCst);
        log_line(&format!(
            "ZAP_DIAG: ccnt={ccnt} cand={diag_candidates} skip_id={diag_skipped_id} skip_hp={diag_skipped_hp} best_c=0x{best_c:08X} sample=({diag_sample}) guard=({drone_x:.0},{drone_y:.0})"
        ));
    }

    if best_c != 0 {
        apply_enemy_damage(best_c, ZAP_DAMAGE);
        Some((best_pos.0, best_pos.1, best_est_hp))
    } else {
        None
    }
}

/// Blocks our Flight Tech alien drones from ever picking up ground resources or getting stuck at the warehouse.
unsafe extern "thiscall" fn hook_drone_has_collect(this: *mut c_void) -> bool {
    if !this.is_null() {
        let key = this as usize;
        let is_ours = {
            if let Ok(guard) = STATE.try_lock() {
                guard
                    .as_ref()
                    .map(|st| st.tracked.contains_key(&key))
                    .unwrap_or(false)
            } else {
                false
            }
        };
        if is_ours {
            return false;
        }
        let r = *((key + OFF_DRONE_ACTIVITY_RADIUS) as *const i32);
        if r == SIG_RADIUS_TURRET || r == SIG_RADIUS_TESLA {
            return false;
        }
    }
    if let Some(orig) = ORIG_DRONE_HAS_COLLECT {
        orig(this)
    } else {
        false
    }
}

unsafe extern "thiscall" fn hook_drone_update(this: *mut c_void, dt: f32) {
    if this.is_null() {
        if let Some(orig) = ORIG_DRONE_UPDATE {
            orig(this, dt);
        }
        return;
    }
    let key = this as usize;
    let clamped_dt = if dt.is_finite() && dt > 0.0 && dt < 0.25 { dt } else { 0.016 };

    let (is_ours, idx, dir, patrol_x, patrol_init, phase, should_zap, need_pos_log) = {
        let Ok(mut guard) = STATE.try_lock() else {
            if let Some(orig) = ORIG_DRONE_UPDATE {
                orig(this, dt);
            }
            return;
        };
        let st = guard.get_or_insert_with(|| State {
            tracked: HashMap::new(),
            ptero_tracked: HashMap::new(),
            ignored: HashSet::new(),
            next_idx: 0,
            next_ptero_idx: 0,
            last_logged_bbox: None,
            zap_log_count: 0,
            cast_log_count: 0,
            mm_frames: 0,
        });
        if let Some(p) = st.tracked.get_mut(&key) {
            p.phase += clamped_dt;
            p.zap_timer += clamped_dt;
            let z = p.zap_timer >= ZAP_COOLDOWN_SEC;
            if z {
                p.zap_timer = 0.0;
            }
            let lp = !p.logged_pos;
            p.logged_pos = true;
            (true, p.idx, p.dir, p.patrol_x, p.patrol_init, p.phase, z, lp)
        } else if st.ignored.contains(&key) {
            (false, 0, 1.0, 0.0, false, 0.0, false, false)
        } else {
            let r = *((key + OFF_DRONE_ACTIVITY_RADIUS) as *const i32);
            if r == SIG_RADIUS_TURRET || r == SIG_RADIUS_TESLA {
                let idx = st.next_idx;
                st.next_idx += 1;
                let dir = if idx % 2 == 0 { 1.0 } else { -1.0 };
                st.tracked.insert(
                    key,
                    DronePatrol {
                        idx,
                        dir,
                        patrol_x: 0.0,
                        patrol_init: false,
                        zap_timer: (idx as f32) * 0.12,
                        phase: (idx as f32) * 1.1,
                        logged_pos: true,
                        tf: 0,
                    },
                );
                (true, idx, dir, 0.0, false, (idx as f32) * 1.1, false, true)
            } else {
                st.ignored.insert(key);
                (false, 0, 1.0, 0.0, false, 0.0, false, false)
            }
        }
    };

    if is_ours {
        // Force pure patrol mode BEFORE orig() so drone never picks up items or drains battery
        *((key + OFF_DRONE_ENERGY) as *mut f32) = 999_999.0;
        *((key + OFF_DRONE_WEIGHT_PATROL) as *mut i32) = 100;
        *((key + OFF_DRONE_WEIGHT_DIG) as *mut i32) = 0;
        *((key + OFF_DRONE_WEIGHT_RETURN) as *mut i32) = 0;
        *((key + OFF_DRONE_WEIGHT_COLLECT) as *mut i32) = 0;
        *((key + OFF_DRONE_WEIGHT_REPAIR) as *mut i32) = 0;
        *((key + OFF_DRONE_WEIGHT_TREE) as *mut i32) = 0;
    }

    if let Some(orig) = ORIG_DRONE_UPDATE {
        orig(this, dt);
    }

    if !is_ours {
        return;
    }

    let Some((x0, y0, x1, y1, n)) = read_shelter_bbox() else { return };
    let span_x = (x1 - x0).max(0.0);
    let span_y = (y1 - y0).max(0.0);
    let half_span = (span_x.max(span_y) * 0.5).ceil() as i32;
    let target_radius = (half_span + OUTER_PAD_TILES as i32).clamp(18, 96);
    let p_max = (target_radius - 2).clamp(12, 90);
    let p_min = (target_radius / 3).clamp(6, p_max - 2);
    *((key + OFF_DRONE_ACTIVITY_RADIUS) as *mut i32) = target_radius;
    *((key + OFF_DRONE_PATROL_MIN) as *mut i32) = p_min;
    *((key + OFF_DRONE_PATROL_MAX) as *mut i32) = p_max;

    // Stay strictly INSIDE house left/right walls (never vanish into solid dirt/fog-of-war)
    // and patrol cleanly 1..4 tiles ABOVE the shelter roof in open air!
    let bx0 = (x0 + 1.0) * PX_PER_TILE;
    let bx1 = (x1 - 1.0) * PX_PER_TILE;
    let roof_y = y0.min(y1) * PX_PER_TILE;
    let by0 = roof_y - 4.0 * PX_PER_TILE;
    let by1 = roof_y - 1.0 * PX_PER_TILE;

    if let Some(tf) = read_drone_transform(key) {
        let Some((cur_x, cur_y)) = get_transform_pos(tf) else { return };

        if need_pos_log {
            log_line(&format!(
                "Drone #{idx} attached: tf=0x{tf:08X} pos=({cur_x:.0},{cur_y:.0}) roof_patrol=[{bx0:.0}..{bx1:.0}, {by0:.0}..{by1:.0}]"
            ));
        }

        let cur_x_before = cur_x;
        let cur_y_before = cur_y;

        // Advance persistent patrol_x smoothly between left and right walls of the house
        let base_x = if patrol_init { patrol_x.clamp(bx0, bx1) } else { cur_x.clamp(bx0, bx1) };
        let mut new_dir = dir;
        let mut next_x = base_x + dir * PATROL_SPEED_PX * clamped_dt;
        if next_x < bx0 {
            next_x = bx0;
            new_dir = 1.0;
        } else if next_x > bx1 {
            next_x = bx1;
            new_dir = -1.0;
        }
        // Stagger height cleanly 1..4 tiles above the house roof (open sky, fully visible)
        let span_h = (by1 - by0).max(PX_PER_TILE * 2.0);
        let lane = ((idx % 4) as f32 + 0.5) / 4.0;
        let next_y = (by0 + span_h * lane + (phase * 1.4).sin() * 18.0).clamp(by0, by1);

        set_transform_pos(tf, next_x, next_y);

        if idx == 5 && phase > 1.5 && !DRONE_Y_DIAG_DONE.swap(true, Ordering::SeqCst) {
            let after = get_transform_pos(tf).unwrap_or((-1.0, -1.0));
            log_line(&format!(
                "Y_DIAG drone #5: before=({cur_x_before:.0},{cur_y_before:.0}) set=({next_x:.0},{next_y:.0}) after=({:.0},{:.0}) box_y=[{by0:.0}..{by1:.0}]",
                after.0, after.1
            ));
        }

        if let Ok(mut guard) = STATE.try_lock() {
            if let Some(st) = guard.as_mut() {
                if let Some(p) = st.tracked.get_mut(&key) {
                    p.dir = new_dir;
                    p.patrol_x = next_x;
                    p.patrol_init = true;
                    p.tf = tf;
                }
            }
        }

        // Actively zap monsters approaching or inside the shelter zone
        if should_zap {
            if let Some((mx, my, rem_hp)) = try_zap_monster(tf, next_x, next_y, (bx0, by0, bx1, by1)) {
                if let Ok(mut guard) = STATE.try_lock() {
                    if let Some(st) = guard.as_mut() {
                        if st.zap_log_count < 20 {
                            st.zap_log_count += 1;
                            log_line(&format!(
                                "Drone #{idx} zapped enemy at ({mx:.0},{my:.0}) -> hp={rem_hp:.1}"
                            ));
                        }
                    }
                }
            }
        }
    }

    if let Ok(mut guard) = STATE.try_lock() {
        if let Some(st) = guard.as_mut() {
            let sig = (x0 as i32, y0 as i32, x1 as i32, y1 as i32, target_radius);
            if st.last_logged_bbox != Some(sig) {
                st.last_logged_bbox = Some(sig);
                log_line(&format!(
                    "Shelter green box ({n} rooms): [{:.0}..{:.0}, {:.0}..{:.0}] -> patrol X[{bx0:.0}..{bx1:.0}] px",
                    x0, x1, y0, y1
                ));
            }
        }
    }
}

/// Kills living non-worker Flight Tech flying guardians (`flying_turret_drone` / `flying_tesla_drone`)
/// matched by exact name (and fallback `ID_CREATURE`), inside an optional blast circle.
/// If `center` is `None`, clears them across the entire map.
unsafe fn clear_flying_guards(base: usize, center: Option<(f32, f32, f32)>, dump_diag: bool) -> usize {
    let mm = *((base + RVA_MONSTERS_PTR_GLOBAL) as *const usize);
    if mm < 0x10000 {
        return 0;
    }
    let cb = *((mm + OFF_MM_CREATURES_BEGIN) as *const usize);
    let ce = *((mm + OFF_MM_CREATURES_END) as *const usize);
    if cb < 0x10000 || ce <= cb || (ce - cb) % 4 != 0 {
        return 0;
    }
    let ccnt = ((ce - cb) / 4).min(1024);

    let ai = *((base + RVA_AI_MANAGER_PTR_GLOBAL) as *const usize);
    let (wb, wc) = if ai >= 0x10000 {
        let b = *((ai + OFF_AI_WORKERS_BEGIN) as *const usize);
        let e = *((ai + OFF_AI_WORKERS_END) as *const usize);
        if b >= 0x10000 && e > b && (e - b) % 4 == 0 {
            (b, ((e - b) / 4).min(128))
        } else {
            (0, 0)
        }
    } else {
        (0, 0)
    };

    if dump_diag {
        let mut counts: HashMap<String, usize> = HashMap::new();
        for i in 0..ccnt {
            let c = *((cb + i * 4) as *const usize);
            if c < 0x10000 || is_worker_ptr(c, wb, wc) {
                continue;
            }
            let nm = read_creature_name(c).unwrap_or_else(|| {
                let id_c = creature_has_id(c, ID_CREATURE);
                format!("<unknown id_creature={id_c}>")
            });
            *counts.entry(nm).or_insert(0) += 1;
        }
        let mut summary: Vec<String> = counts.into_iter().map(|(k, v)| format!("{k}:{v}")).collect();
        summary.sort();
        log_line(&format!("Creature scan (total={ccnt}, workers={wc}): {}", summary.join(", ")));
    }

    let mut targets: Vec<(usize, usize)> = Vec::new();
    let mut logged_sample = false;
    for i in 0..ccnt {
        let c = *((cb + i * 4) as *const usize);
        if c < 0x10000 || is_worker_ptr(c, wb, wc) {
            continue;
        }
        let cname = read_creature_name(c);
        let name_hit = cname
            .as_deref()
            .map(is_flight_guard_name)
            .unwrap_or(false);
        if !name_hit {
            continue;
        }
        let be = c + OFF_CREATURE_BATTLE_ENTITY;
        let hp = *((be + OFF_BE_HEALT) as *const f32);
        let mx = *((be + OFF_BE_HEALT_MAX) as *const f32);
        let hp_i = *((be + OFF_BE_HEALT) as *const u32);
        let mx_i = *((be + OFF_BE_HEALT_MAX) as *const u32);
        if dump_diag && !logged_sample {
            logged_sample = true;
            log_line(&format!(
                "Sample guard '{}' c=0x{c:08X} hp={hp} (0x{hp_i:08X}) mx={mx} (0x{mx_i:08X})",
                cname.as_deref().unwrap_or("?"),
            ));
        }
        let c_tf = *((c + OFF_CREATURE_TRANSFORM) as *const usize);
        if let Some((fx, fy, radius_px)) = center {
            let Some((cx, cy)) = get_transform_pos(c_tf) else { continue };
            let dx = cx - fx;
            let dy = cy - fy;
            if dx * dx + dy * dy > radius_px * radius_px {
                continue;
            }
        }
        targets.push((c, c_tf));
    }

    let kill_fn: CreatureKillFn = std::mem::transmute(base + RVA_CREATURE_KILL);
    let mut removed_tfs: HashSet<usize> = HashSet::new();
    let mut killed = 0usize;
    for (c, c_tf) in targets {
        let be = c + OFF_CREATURE_BATTLE_ENTITY;
        let mx = *((be + OFF_BE_HEALT_MAX) as *const f32);
        if mx.is_finite() && mx > 0.1 && mx < 100_000.0 {
            let hp_p = (be + OFF_BE_HEALT) as *mut f32;
            *hp_p = 0.0;
        }
        kill_fn(c as *mut c_void);
        removed_tfs.insert(c_tf);
        killed += 1;
    }

    if !removed_tfs.is_empty() {
        if let Ok(mut guard) = STATE.try_lock() {
            if let Some(st) = guard.as_mut() {
                if center.is_none() {
                    st.tracked.clear();
                } else {
                    st.tracked.retain(|_, p| !removed_tfs.contains(&p.tf));
                }
            }
        }
    }
    killed
}

/// Drives `flying_turret_drone` (pterodactyls) along the exact same shelter green-box patrol
/// as `flying_tesla_drone`, replacing the cramped vanilla warehouse-to-totem loop.
unsafe fn update_pterodactyl_patrol(base: usize, clamped_dt: f32) {
    let Some((x0, y0, x1, y1, _n)) = read_shelter_bbox() else { return };
    // Stay strictly INSIDE house left/right walls and patrol 1..4 tiles ABOVE the roof in open air!
    let bx0 = (x0 + 1.0) * PX_PER_TILE;
    let bx1 = (x1 - 1.0) * PX_PER_TILE;
    let roof_y = y0.min(y1) * PX_PER_TILE;
    let by0 = roof_y - 4.0 * PX_PER_TILE;
    let by1 = roof_y - 1.0 * PX_PER_TILE;
    let band_h = (by1 - by0).max(PX_PER_TILE * 2.0);

    let mm = *((base + RVA_MONSTERS_PTR_GLOBAL) as *const usize);
    if mm < 0x10000 {
        return;
    }
    let cb = *((mm + OFF_MM_CREATURES_BEGIN) as *const usize);
    let ce = *((mm + OFF_MM_CREATURES_END) as *const usize);
    if cb < 0x10000 || ce <= cb || (ce - cb) % 4 != 0 {
        return;
    }
    let ccnt = ((ce - cb) / 4).min(512);
    let do_ptero_diag = !PTERO_DIAG_DONE.swap(true, Ordering::SeqCst);
    let mut diag_ptero_seen = 0usize;
    let mut diag_ptero_tf_ok = 0usize;
    let mut diag_ptero_pos_ok = 0usize;
    let mut diag_sample_y = String::new();

    let mut live_tfs: HashSet<usize> = HashSet::new();
    let mut to_zap: Vec<(usize, f32, f32, usize)> = Vec::new();

    for i in 0..ccnt {
        let c = *((cb + i * 4) as *const usize);
        if c < 0x10000 {
            continue;
        }
        let is_ptero = read_creature_name(c)
            .map(|n| n == "flying_turret_drone")
            .unwrap_or(false);
        if !is_ptero {
            continue;
        }
        diag_ptero_seen += 1;
        let c_tf = *((c + OFF_CREATURE_TRANSFORM) as *const usize);
        if c_tf < 0x10000 {
            continue;
        }
        diag_ptero_tf_ok += 1;
        let Some((cur_x, cur_y)) = get_transform_pos(c_tf) else { continue };
        diag_ptero_pos_ok += 1;
        if diag_sample_y.is_empty() {
            diag_sample_y = format!("({cur_x:.0},{cur_y:.0})");
        }
        live_tfs.insert(c_tf);

        let (idx, dir, patrol_x, phase, should_zap) = {
            let Ok(mut guard) = STATE.try_lock() else { continue };
            let st = guard.get_or_insert_with(|| State {
                tracked: HashMap::new(),
                ptero_tracked: HashMap::new(),
                ignored: HashSet::new(),
                next_idx: 0,
                next_ptero_idx: 0,
                last_logged_bbox: None,
                zap_log_count: 0,
                cast_log_count: 0,
                mm_frames: 0,
            });
            let p = st.ptero_tracked.entry(c_tf).or_insert_with(|| {
                let idx = st.next_ptero_idx;
                st.next_ptero_idx += 1;
                let dir = if idx % 2 == 0 { 1.0 } else { -1.0 };
                log_line(&format!(
                    "Ptero #{idx} attached to green-box patrol: tf=0x{c_tf:08X} pos=({cur_x:.0},{cur_y:.0})"
                ));
                DronePatrol {
                    idx,
                    dir,
                    patrol_x: cur_x.clamp(bx0, bx1),
                    patrol_init: true,
                    zap_timer: (idx as f32) * 0.12,
                    phase: (idx as f32) * 1.1,
                    logged_pos: true,
                    tf: c_tf,
                }
            });
            p.phase += clamped_dt;
            p.zap_timer += clamped_dt;
            let z = p.zap_timer >= ZAP_COOLDOWN_SEC;
            if z {
                p.zap_timer = 0.0;
            }
            (p.idx, p.dir, p.patrol_x, p.phase, z)
        };

        // Advance persistent patrol_x independently so walls/doors/FlyMonsterBehaviour never trap pterodactyls
        let mut new_dir = dir;
        let mut next_x = patrol_x + dir * (PATROL_SPEED_PX * 1.1) * clamped_dt;
        if next_x < bx0 {
            next_x = bx0;
            new_dir = 1.0;
        } else if next_x > bx1 {
            next_x = bx1;
            new_dir = -1.0;
        }
        let lane = ((idx % 4) as f32 + 0.5) / 4.0;
        let next_y = (by0 + band_h * lane + (phase * 1.4).sin() * 18.0).clamp(by0, by1);
        set_creature_pos(c, c_tf, next_x, next_y);

        if let Ok(mut guard) = STATE.try_lock() {
            if let Some(st) = guard.as_mut() {
                if let Some(p) = st.ptero_tracked.get_mut(&c_tf) {
                    p.dir = new_dir;
                    p.patrol_x = next_x;
                    p.patrol_init = true;
                }
            }
        }
        if should_zap {
            to_zap.push((c_tf, next_x, next_y, idx));
        }
    }

    if let Ok(mut guard) = STATE.try_lock() {
        if let Some(st) = guard.as_mut() {
            st.ptero_tracked.retain(|tf, _| live_tfs.contains(tf));
        }
    }

    if do_ptero_diag {
        // Also log 1 dwarf worker position to confirm exact world Y direction
        let mut w_pos = String::from("none");
        let ai = *((base + RVA_AI_MANAGER_PTR_GLOBAL) as *const usize);
        if ai >= 0x10000 {
            let wb = *((ai + OFF_AI_WORKERS_BEGIN) as *const usize);
            let we = *((ai + OFF_AI_WORKERS_END) as *const usize);
            if wb >= 0x10000 && we > wb {
                let w = *(wb as *const usize);
                if w >= 0x10000 {
                    let w_tf = *((w + OFF_CREATURE_TRANSFORM) as *const usize);
                    if let Some((wx, wy)) = get_transform_pos(w_tf) {
                        w_pos = format!("({wx:.0},{wy:.0})");
                    }
                }
            }
        }
        log_line(&format!(
            "PTERO_DIAG: ccnt={ccnt} seen={diag_ptero_seen} tf_ok={diag_ptero_tf_ok} pos_ok={diag_ptero_pos_ok} sample_ptero={diag_sample_y} worker={w_pos} box_y=[{by0:.0}..{by1:.0}]"
        ));
    }

    for (c_tf, px, py, idx) in to_zap {
        if let Some((mx, my, rem_hp)) = try_zap_monster(c_tf, px, py, (bx0, by0, bx1, by1)) {
            if let Ok(mut guard) = STATE.try_lock() {
                if let Some(st) = guard.as_mut() {
                    if st.zap_log_count < 20 {
                        st.zap_log_count += 1;
                        log_line(&format!(
                            "Ptero #{idx} attacked enemy at ({mx:.0},{my:.0}) -> hp={rem_hp:.1}"
                        ));
                    }
                }
            }
        }
    }
}

/// Runs once per launch if `mods/ctw_rail_turret_proto/purge_once.flag` exists,
/// and continuously steers `flying_turret_drone` along the exact shelter green box.
unsafe extern "thiscall" fn hook_monsters_update(this: *mut c_void, dt: f32) {
    if let Some(orig) = ORIG_MONSTERS_UPDATE {
        orig(this, dt);
    }
    let clamped_dt = if dt.is_finite() && dt > 0.0 && dt < 0.25 { dt } else { 0.016 };
    let base = exe_base();
    if base == 0 {
        return;
    }

    if !PURGE_CHECKED.load(Ordering::Relaxed) {
        let frames = {
            let Ok(mut guard) = STATE.try_lock() else { return };
            let st = guard.get_or_insert_with(|| State {
                tracked: HashMap::new(),
                ptero_tracked: HashMap::new(),
                ignored: HashSet::new(),
                next_idx: 0,
                next_ptero_idx: 0,
                last_logged_bbox: None,
                zap_log_count: 0,
                cast_log_count: 0,
                mm_frames: 0,
            });
            st.mm_frames += 1;
            st.mm_frames
        };
        if frames >= 25 {
            let mm = *((base + RVA_MONSTERS_PTR_GLOBAL) as *const usize);
            if mm >= 0x10000 {
                let cb = *((mm + OFF_MM_CREATURES_BEGIN) as *const usize);
                let ce = *((mm + OFF_MM_CREATURES_END) as *const usize);
                if cb >= 0x10000 && ce > cb {
                    PURGE_CHECKED.store(true, Ordering::SeqCst);
                    cache_dismiss_res_id(base);
                    let flag = purge_flag_path();
                    if flag.exists() {
                        let killed = clear_flying_guards(base, None, true);
                        let _ = std::fs::remove_file(&flag);
                        log_line(&format!(
                            "PURGE ONCE complete: cleared {killed} flying guard(s) across the map and removed purge_once.flag."
                        ));
                    }
                }
            }
        }
    } else {
        // F9 instant-clear hotkey (backup while finalizing 叉号 spell)
        let down = (GetAsyncKeyState(0x78) as u16 & 0x8000) != 0; // VK_F9
        if down && !F9_HELD.swap(true, Ordering::SeqCst) {
            let killed = clear_flying_guards(base, None, true);
            log_line(&format!("F9 hotkey pressed -> cleared {killed} flying guard(s)."));
        } else if !down {
            F9_HELD.store(false, Ordering::SeqCst);
        }
        update_pterodactyl_patrol(base, clamped_dt);
    }
}

/// Intercepts `Game::CastMagic` so clicking **叉号 (`flight_dismiss`)** works directly
/// even with zero zombies nearby, while leaving vanilla `mfireball` untouched.
unsafe extern "thiscall" fn hook_game_cast_magic(
    this: *mut c_void,
    pos_ptr: *const u8,
    res_ptr: *const c_void,
) -> u32 {
    let base = exe_base();
    let (res_id, res_name_opt) = if !res_ptr.is_null() {
        find_resource_name_by_props(base, res_ptr as usize)
    } else {
        (-1, None)
    };

    let mut is_dismiss = false;
    let mut target_px: Option<(f32, f32)> = None;
    if !pos_ptr.is_null() {
        let ix = *(pos_ptr as *const i32);
        let iy = *((pos_ptr as usize + 4) as *const i32);
        if (0..=1000).contains(&ix) && (0..=1000).contains(&iy) {
            target_px = Some((ix as f32 * PX_PER_TILE + 30.0, iy as f32 * PX_PER_TILE + 30.0));
        }
    }

    let cached_id = DISMISS_RES_ID.load(Ordering::Relaxed);
    if cached_id >= 0 && res_id == cached_id {
        is_dismiss = true;
    } else if let Some(ref res_name) = res_name_opt {
        if res_name == "flight_dismiss" {
            is_dismiss = true;
        }
    }

    let should_log = {
        if let Ok(mut guard) = STATE.try_lock() {
            if let Some(st) = guard.as_mut() {
                if st.cast_log_count < 12 || is_dismiss {
                    st.cast_log_count += 1;
                    true
                } else {
                    false
                }
            } else {
                false
            }
        } else {
            false
        }
    };
    if should_log {
        log_line(&format!(
            "CastMagic: res_id={res_id} dismiss_id={cached_id} res={res_name_opt:?} is_dismiss={is_dismiss} target_px={target_px:?}"
        ));
    }

    let ret = if let Some(orig) = ORIG_GAME_CAST_MAGIC {
        orig(this, pos_ptr, res_ptr)
    } else {
        0
    };

    if is_dismiss {
        let base = exe_base();
        if base != 0 {
            let center = target_px.map(|(x, y)| (x, y, 14.0 * PX_PER_TILE));
            let killed = clear_flying_guards(base, center, false);
            log_line(&format!(
                "Dismiss spell (Game::CastMagic) center={center:?} -> cleared {killed} flying guard(s)."
            ));
        }
    }
    ret
}

/// Keeps `MFireball::OnFired` stub hook removed cleanly — unused.
unsafe extern "thiscall" fn hook_fireball_on_fired(this: *mut c_void, arg: usize) {
    if let Some(orig) = ORIG_FIREBALL_ON_FIRED {
        orig(this, arg);
    }
    let _ = this;
}

fn install_hook_once() {
    if HOOK_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let base = exe_base();
    if base == 0 {
        log_line("Failed to get CraftWorld.exe base address.");
        return;
    }
    unsafe {
        let _ = MH_Initialize();

        let mm_target = (base + RVA_MONSTERS_UPDATE) as *mut c_void;
        let mut mm_orig: *mut c_void = std::ptr::null_mut();
        if MH_CreateHook(mm_target, hook_monsters_update as *mut c_void, &mut mm_orig) == MH_STATUS::MH_OK {
            ORIG_MONSTERS_UPDATE = Some(std::mem::transmute::<*mut c_void, MonstersUpdateFn>(mm_orig));
            let s = MH_EnableHook(mm_target);
            if s != MH_STATUS::MH_OK {
                log_line(&format!("MH_EnableHook(MonstersManager::Update) failed: {s:?}"));
            }
        } else {
            log_line("MH_CreateHook(MonstersManager::Update) failed.");
        }

        let target = (base + RVA_ALIEN_DRONE_UPDATE) as *mut c_void;
        let mut orig: *mut c_void = std::ptr::null_mut();
        let s1 = MH_CreateHook(target, hook_drone_update as *mut c_void, &mut orig);
        if s1 != MH_STATUS::MH_OK {
            log_line(&format!("MH_CreateHook(AlienDroneLogic::Update) failed: {s1:?}"));
            return;
        }
        ORIG_DRONE_UPDATE = Some(std::mem::transmute::<*mut c_void, DroneUpdateFn>(orig));
        let s2 = MH_EnableHook(target);
        if s2 != MH_STATUS::MH_OK {
            log_line(&format!("MH_EnableHook(AlienDroneLogic::Update) failed: {s2:?}"));
            return;
        }

        let hc_target = (base + RVA_DRONE_HAS_COLLECT) as *mut c_void;
        let mut hc_orig: *mut c_void = std::ptr::null_mut();
        if MH_CreateHook(hc_target, hook_drone_has_collect as *mut c_void, &mut hc_orig) == MH_STATUS::MH_OK {
            ORIG_DRONE_HAS_COLLECT = Some(std::mem::transmute::<*mut c_void, DroneHasCollectFn>(hc_orig));
            let h2 = MH_EnableHook(hc_target);
            if h2 != MH_STATUS::MH_OK {
                log_line(&format!("MH_EnableHook(HasResourceForCollect) failed: {h2:?}"));
            }
        } else {
            log_line("MH_CreateHook(HasResourceForCollect) failed.");
        }

        let cm_target = (base + RVA_GAME_CAST_MAGIC) as *mut c_void;
        let mut cm_orig: *mut c_void = std::ptr::null_mut();
        if MH_CreateHook(cm_target, hook_game_cast_magic as *mut c_void, &mut cm_orig) == MH_STATUS::MH_OK {
            ORIG_GAME_CAST_MAGIC = Some(std::mem::transmute::<*mut c_void, GameCastMagicFn>(cm_orig));
            let c2 = MH_EnableHook(cm_target);
            if c2 != MH_STATUS::MH_OK {
                log_line(&format!("MH_EnableHook(Game::CastMagic) failed: {c2:?}"));
            }
        } else {
            log_line("MH_CreateHook(Game::CastMagic) failed.");
        }

        let fb_target = (base + RVA_MFIREBALL_ON_FIRED) as *mut c_void;
        let mut fb_orig: *mut c_void = std::ptr::null_mut();
        if MH_CreateHook(fb_target, hook_fireball_on_fired as *mut c_void, &mut fb_orig) == MH_STATUS::MH_OK {
            ORIG_FIREBALL_ON_FIRED = Some(std::mem::transmute::<*mut c_void, FireballOnFiredFn>(fb_orig));
            let _ = MH_EnableHook(fb_target);
        }

        log_line(&format!(
            "Flight Tech v0.420 installed (base=0x{base:08X}, dual AlienDroneLogic guards + dismiss res_id hex diag + F9)."
        ));
    }
}

#[no_mangle]
pub unsafe extern "C" fn luaopen_flight_tech(_l: *mut c_void) -> c_int {
    log_line("luaopen_flight_tech called (Flight Tech v0.420).");
    install_hook_once();
    0
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(
    hmodule: HMODULE,
    reason: u32,
    _reserved: *mut c_void,
) -> i32 {
    if reason == DLL_PROCESS_ATTACH {
        let mut pinned: HMODULE = std::ptr::null_mut();
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            hmodule as *const u16,
            &mut pinned,
        );
        log_line("DllMain attached (module pinned).");
    }
    1
}
