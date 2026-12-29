//! Standalone RTS-squad + portal-transit + Spark VFX + role-split loot rescue DLL for **Flight Tech (`飞行科技`)** v0.710.
//!
//! - Zero D3D11 / ImGui / WndProc hooks — safe alongside any other mod.
//! - Pins its own module handle (`GET_MODULE_HANDLE_EX_FLAG_PIN`) so exit never crashes.
//! - Features:
//!   * **Positive `dmg.abs(), 0x00`** (byte-verified in `Creature::OnAttack` 0x0036BBB0).
//!   * **RTS Dynamic Reserve + Threat Matching + 1:1 Role Mixing + Hysteresis** scheduler:
//!       - Computes home threat & rally threat (boss=4.0, normal=1.0).
//!       - Reserves a small fog-of-war defense squad (20% clamped 1..8, or 35% if home threatened)
//!         plus `ceil(home_threat * 1.2)`, sends only `min(avail, max(2, ceil(rally_threat * 1.5)))`.
//!       - Interleaves orange (`flying_turret_drone`) and blue (`flying_tesla_drone`) 1:1.
//!   * **3 Expedition Triggers** (zero extra fragile hooks):
//!       - `Game::CastMagic`: War Horn (`*horn*`) & Portal Spell (`*portal*` outside shelter >20t).
//!       - `F10` hotkey: point anywhere in the world (e.g., after using a Portal Building) to rally;
//!         press `F10` again near the rally point or inside shelter to recall home.
//!       - Auto front-line follow: when >=2 dwarves fight monsters >20t outside shelter.
//!   * **Portal Entry Transit**: scans world item entities for `mportal` (portal spell) and
//!     `home` (warehouse portal). When a drone must cross >22 tiles and a portal pair links its
//!     side to the destination side, it glides into the portal center and emerges from the linked
//!     portal (+/-2t spread) instead of being teleported in place. Falls back to the direct warp
//!     when no portal route exists.
//!   * **Smart low-end-friendly targeting**: shared throttled snapshot, zero `LineView`,
//!     360-deg origin radius, anti-overkill spreading, hysteresis, FPS governor (`HIGH/MID/LOW`).
//!   * **`叉号` (`flight_dismiss`)** exact `CastMagic` `+0x5C` clear + **`F9`** whole-map clear.

mod policy;

use policy::{
    allocate_squads, can_attack_target, choose_drone_task, find_nearest_open_tile,
    in_chain_engage_zone, is_segment_clear_px, plan_portal_route, score_loot_drop,
    should_keep_zone_during_cooldown, AirPathCache, DispatchHysteresis, DroneTask, FlightConfig,
    HitLogLimiter, StallBlacklist, StuckTracker, HOME_THREAT_PAD_TILES, PORTAL_MAX_DST_DIST_TILES,
    PORTAL_MAX_SRC_DIST_TILES, PX_PER_TILE, STUCK_PIT_SEC, STUCK_PORTAL_SEC,
};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_int, c_void};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::SystemTime;

use hudhook::mh::{MH_CreateHook, MH_EnableHook, MH_Initialize, MH_STATUS};
use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleA, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_PIN,
};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

// Byte-verified RVAs & offsets for CraftWorld.exe (Steam v1.11.016, PE32 x86)
const RVA_WORLD_PTR_GLOBAL: usize = 0x00EB_2650;
const RVA_WORLD_GET_RES_PTR: usize = 0x0089_9930;
const RVA_AI_MANAGER_PTR_GLOBAL: usize = 0x00E9_054C;
const RVA_MONSTERS_PTR_GLOBAL: usize = 0x00E9_0D18;
const RVA_MONSTERS_UPDATE: usize = 0x005D_EFD0;
const RVA_ALIEN_DRONE_UPDATE: usize = 0x0026_30F0;
const RVA_ALIEN_DRONE_GET_ENEMY: usize = 0x0026_4F40;
const RVA_DRONE_HAS_COLLECT: usize = 0x0026_8290;
const RVA_DRONE_SPARK: usize = 0x0026_9190; // void __thiscall(AlienDroneLogic*, const [f32;2]*, f32 r, f32 g, f32 b) (ret 0x10)
const RVA_SEARCHER_LINE_VIEW: usize = 0x006C_6B30;
// Byte-verified in AI::UpdateCommon (0x00223F02..0x00223F22) & World::ProbeFrontExcludeT (0x008A8530, ret 0x14):
const RVA_WORLD_PROBE_FRONT: usize = 0x008A_8530;
const OFF_WORLD_WIDTH: usize = 0x47C;
const OFF_WORLD_HEIGHT: usize = 0x480; // bool __cdecl(World*, i32 x0, i32 y0, const [i32;2]* dst)
// Byte-verified in Water::IsLava (0x007F80F0), ImpPet::Update (0x004D7924..0x004D7C93):
const OFF_WORLD_LAVA_ID: usize = 0x1AC;
const OFF_WORLD_DYNAMIC_BEGIN: usize = 0x188;
const OFF_WORLD_DYNAMIC_END: usize = 0x18C;
const OFF_DE_ACTIVE: usize = 0xD4;
const OFF_DE_TASK_ATTR: usize = 0x120;
const OFF_DE_BUSY: usize = 0x160;
const OFF_DE_RES_ID: usize = 0x17C;
const RVA_WORLD_GET_FRONT_TYPE_ID: usize = 0x0089_93D0;
const RVA_WORLD_CHANGE_RES_COUNT: usize = 0x0088_67B0;
const RVA_TASK_SET_VALID: usize = 0x0072_E5C0;
const RVA_DE_SET_HIDE_TIMER: usize = 0x003B_CB10;
const RVA_GAME_CAST_MAGIC: usize = 0x0044_0050;
const RVA_TRANSFORM_GET_POS: usize = 0x007C_9770;
const RVA_TRANSFORM_SET_POS: usize = 0x007C_9E20;
const RVA_IENEMY_CHECK_ID: usize = 0x003E_9730;
const RVA_BATTLE_GET_HEALT: usize = 0x0027_1DF0;
const RVA_BATTLE_GET_HEALT_MAX: usize = 0x0027_1E00;
const RVA_CREATURE_KILL: usize = 0x0036_9E20;
const OFF_IENEMY_VTABLE_ON_ATTACK: usize = 0x58;

const OFF_WORLD_RES_BEGIN: usize = 0x1C;
const OFF_WORLD_RES_END: usize = 0x20;
const OFF_WORLD_MOUSE_X: usize = 0x240;
const OFF_WORLD_MOUSE_Y: usize = 0x244;
const CRAFT_RESOURCE_STRIDE: usize = 0x298;
const OFF_RES_ID: usize = 0x50;
const OFF_RES_NAME_SSO: usize = 0x5C;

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
const OFF_CREATURE_TRANSFORM: usize = 0x74;
const OFF_CREATURE_NAME_SSO: usize = 0x158;
const OFF_BASEMOB_RADIUS: usize = 0x1F4;
// Byte-verified in AI::UpdateCommon (0x00223EF0..0x00223F5F):
// When mob+0x27D != 0 && mob+0x4DE != 0, entering any solid front block not in mob+0x3E0
// calls this->Kill() + AI::Kill() instantly, completely ignoring healt=3000.
// Native flying/ghost entities clear this byte to 0 (e.g. 0x270A37, 0x2D0BBD, 0x6DC0A2).
const OFF_CREATURE_KILL_IN_BLOCK: usize = 0x4DE;
const OFF_CREATURE_BATTLE_ENTITY: usize = 0x568;
// Byte-verified in IEnemyBase::TargetSelect (0x003EAED0) & Monster::Kill (0x005CAFB7):
// *(u8*)(IEnemyBase + 0x08) == *(u8*)(Creature + 0x570) is the crossed-swords attack mark.
const OFF_IENEMY_TARGET_SELECTED: usize = OFF_CREATURE_BATTLE_ENTITY + 0x08;
const SELECTED_TARGET_RANGE_PX: f32 = 32.0 * PX_PER_TILE;
// AI::UpdatePosition (0x00227C00) syncs the transform from these fields every frame,
// so writing the transform alone is overwritten; the AI position is authoritative.
const OFF_CREATURE_AI_POS_X: usize = 0x428;
const OFF_CREATURE_AI_POS_Y: usize = 0x42C;
// Native flying movement (FlyAgentPathBehaviour::FixedUpdate 0x00427BE0) steers toward this cell.
const OFF_CREATURE_TARGET_CELL_X: usize = 0x360;
const OFF_CREATURE_TARGET_CELL_Y: usize = 0x364;

const OFF_DRONE_GET_ENEMY_SUB: usize = 0x148;
const OFF_DRONE_OWNER_MOB: usize = 0x168;
const OFF_DRONE_ENERGY: usize = 0x15C;
const OFF_DRONE_ACTIVITY_RADIUS: usize = 0x170;
const OFF_DRONE_WEIGHT_PATROL: usize = 0x174;
const OFF_DRONE_WEIGHT_DIG: usize = 0x178;
const OFF_DRONE_WEIGHT_RETURN: usize = 0x17C;
const OFF_DRONE_WEIGHT_COLLECT: usize = 0x180;
const OFF_DRONE_WEIGHT_REPAIR: usize = 0x184;
const OFF_DRONE_WEIGHT_TREE: usize = 0x188;
const OFF_DRONE_PATROL_MIN: usize = 0x190;
const OFF_DRONE_PATROL_MAX: usize = 0x194;

const OFF_WORLD_ITEM_ENTITIES_BEGIN: usize = 0x194;
const OFF_WORLD_ITEM_ENTITIES_END: usize = 0x198;
const OFF_ENTITY_NEED_REMOVE: usize = 0xDC;
const OFF_IE_ITEM_PTR: usize = 0x164;
const OFF_ITEM_NAME_STR: usize = 0x64;
const OFF_GO_TRANSFORM: usize = 0x28;
const OFF_TRANSFORM_POS_X: usize = 0x0C;
const OFF_TRANSFORM_POS_Y: usize = 0x10;
const OFF_TRANSFORM_LOCAL_POS_X: usize = 0x1C;
const OFF_TRANSFORM_LOCAL_POS_Y: usize = 0x20;
const OFF_TRANSFORM_CELL_X: usize = 0x24;
const OFF_TRANSFORM_CELL_Y: usize = 0x28;
const OFF_GO_BBOX_POS_X: usize = 0x38;
const OFF_GO_BBOX_POS_Y: usize = 0x3C;

// Verified from StringToIdentifier (0x00671160)
const ID_MONSTER: u32 = 0x0000_8000;
const ID_WORKERS_ENEMIES: u32 = 0x0000_0800;
const ID_DWARF_ALLY: u32 = 0x0000_0040;
const ID_ANIMAL: u32 = 0x0000_4000;
const ID_FISH: u32 = 0x0000_2000;

const SIG_RADIUS_TURRET: i32 = 30;
const SIG_RADIUS_TESLA: i32 = 32;
const DISMISS_RADIUS_TILES: f32 = 14.0;
const PORTAL_WARP_DIST_PX: f32 = 22.0 * PX_PER_TILE;
const PORTAL_ENTER_RADIUS_PX: f32 = 10.0 * PX_PER_TILE;
const PORTAL_EXIT_MATCH_PX: f32 = PORTAL_MAX_DST_DIST_TILES * PX_PER_TILE;
const PORTAL_ARRIVE_PX: f32 = 0.6 * PX_PER_TILE;
const PORTAL_GLIDE_SPEED: f32 = 300.0;
const LOOT_GLIDE_SPEED: f32 = 300.0;
const GLIDE_SPEED: f32 = 240.0;
const RALLY_OUTSIDE_MIN_PX: f32 = 20.0 * PX_PER_TILE;
const AUTO_RALLY_MIN_PX: f32 = 14.0 * PX_PER_TILE;
const CROWD_PENALTY_SQ: f32 = (18.0 * PX_PER_TILE) * (18.0 * PX_PER_TILE);
const HYSTERESIS_RATIO: f32 = 0.80;
const CFG_RELOAD_INTERVAL_SEC: f32 = 1.0;

type WorldGetResPtrFn = unsafe extern "thiscall" fn(*const c_void, i32) -> *const c_void;
type MonstersUpdateFn = unsafe extern "thiscall" fn(*mut c_void, f32);
type DroneUpdateFn = unsafe extern "thiscall" fn(*mut c_void, f32);
type DroneGetEnemyFn = unsafe extern "thiscall" fn(*mut c_void) -> *mut c_void;
type DroneHasCollectFn = unsafe extern "thiscall" fn(*mut c_void) -> bool;
type GameCastMagicFn = unsafe extern "thiscall" fn(*mut c_void, *const u8, *const c_void) -> u32;
type TransformGetPosFn = unsafe extern "thiscall" fn(*const c_void) -> *const [f32; 2];
type TransformSetPosFn = unsafe extern "thiscall" fn(*mut c_void, f32, f32);
type GetHealtFn = unsafe extern "thiscall" fn(*const c_void) -> f32;
type OnAttackFn = unsafe extern "thiscall" fn(*mut c_void, *const c_void, f32, u32);
type CheckIdFn = unsafe extern "thiscall" fn(*const c_void, u32) -> bool;
type CreatureKillFn = unsafe extern "thiscall" fn(*mut c_void);
type DroneSparkFn = unsafe extern "thiscall" fn(*mut c_void, *const [f32; 2], f32, f32, f32);
type LineViewFn = unsafe extern "cdecl" fn(*const c_void, i32, i32, *const [i32; 2]) -> bool;
type ProbeFrontExcludeTFn =
    unsafe extern "thiscall" fn(*const c_void, i32, i32, i32, i32, *const [i32; 2]) -> bool;
type GetFrontTypeIdFn = unsafe extern "thiscall" fn(*const c_void, i32, i32) -> i32;
type ChangeResCountFn = unsafe extern "thiscall" fn(*mut c_void, i32, i32, i32, i32);
type TaskSetValidFn = unsafe extern "thiscall" fn(*mut c_void, u8);
type DeSetHideTimerFn = unsafe extern "thiscall" fn(*mut c_void, f32, f32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PerfTier {
    High,
    Mid,
    Low,
}

impl PerfTier {
    fn snapshot_interval(self) -> f32 {
        match self {
            PerfTier::High => 0.25,
            PerfTier::Mid => 0.50,
            PerfTier::Low => 1.00,
        }
    }
    fn radius_cap_tiles(self) -> i32 {
        match self {
            PerfTier::High => 48,
            PerfTier::Mid => 28,
            PerfTier::Low => 16,
        }
    }
    fn label(self) -> &'static str {
        match self {
            PerfTier::High => "HIGH",
            PerfTier::Mid => "MID",
            PerfTier::Low => "LOW",
        }
    }
}

#[derive(Clone)]
struct GuardSnap {
    ptr: usize,
    x: f32,
    y: f32,
    dmg: f32,
    name: &'static str,
}

#[derive(Clone)]
struct LootSnap {
    de_ptr: usize,
    res_id: i32,
    x: f32,
    y: f32,
    near_lava: bool,
    name: String,
}

#[derive(Clone)]
struct EnemySnap {
    ptr: usize,
    x: f32,
    y: f32,
    hp: f32,
    in_shelter: bool,
    is_boss: bool,
    is_selected: bool,
    name: String,
}

#[derive(Clone)]
struct RallyPoint {
    x: f32,
    y: f32,
    idle_sec: f32,
    max_idle_sec: f32,
    manual: bool,
    source: &'static str,
}

#[derive(Clone, Copy)]
struct PortalSnap {
    kind: u8,
    x: f32,
    y: f32,
}

#[derive(Clone, Copy)]
struct PortalTransit {
    src_x: f32,
    src_y: f32,
    dst_x: f32,
    dst_y: f32,
}

struct State {
    tracked: HashSet<usize>,
    ignored: HashSet<usize>,
    guards: Vec<GuardSnap>,
    enemies: Vec<EnemySnap>,
    loot: Vec<LootSnap>,
    drone_target: HashMap<usize, usize>,
    drone_loot: HashMap<usize, usize>,
    mob_to_drone: HashMap<usize, usize>,
    enemy_assigned: HashMap<usize, u32>,
    loot_assigned: HashMap<usize, u32>,
    stall_bl: StallBlacklist,
    stuck_tracker: StuckTracker,
    air_path_cache: AirPathCache,
    rally_squad: HashSet<usize>,
    secondary_squad: HashSet<usize>,
    rally: Option<RallyPoint>,
    rally_prev: Option<RallyPoint>,
    last_selected_ptrs: HashSet<usize>,
    portals: Vec<PortalSnap>,
    portal_transit: HashMap<usize, PortalTransit>,
    portal_cooldown: HashMap<usize, f32>,
    shelter_bbox: Option<(f32, f32, f32, f32, usize)>,
    active_radius: i32,
    ema_dt: f32,
    tier: PerfTier,
    good_fps_sec: f32,
    snap_timer: f32,
    attack_timer: f32,
    perf_log_timer: f32,
    cfg_check_timer: f32,
    cfg_last_mtime: Option<SystemTime>,
    cfg: FlightConfig,
    dispatch_hyst: DispatchHysteresis,
    hit_log_limiter: HitLogLimiter,
    last_scan_us: u64,
    lock_log_count: u32,
    mm_frames: u32,
    last_logged_bbox: Option<(i32, i32, i32, i32, i32)>,
    last_logged_portals: Option<Vec<(u8, i32, i32)>>,
}

static EXE_BASE: AtomicUsize = AtomicUsize::new(0);
static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
static CACHE_DONE: AtomicBool = AtomicBool::new(false);
static F9_HELD: AtomicBool = AtomicBool::new(false);
static F10_HELD: AtomicBool = AtomicBool::new(false);
static DISMISS_RES_ID: AtomicI32 = AtomicI32::new(-1);
static QPC_FREQ: AtomicUsize = AtomicUsize::new(0);

static mut ORIG_MONSTERS_UPDATE: Option<MonstersUpdateFn> = None;
static mut ORIG_DRONE_UPDATE: Option<DroneUpdateFn> = None;
static mut ORIG_DRONE_GET_ENEMY: Option<DroneGetEnemyFn> = None;
static mut ORIG_DRONE_HAS_COLLECT: Option<DroneHasCollectFn> = None;
static mut ORIG_GAME_CAST_MAGIC: Option<GameCastMagicFn> = None;

static STATE: Mutex<Option<State>> = Mutex::new(None);
static LOG_LOCK: Mutex<()> = Mutex::new(());

fn default_state() -> State {
    State {
        tracked: HashSet::new(),
        ignored: HashSet::new(),
        guards: Vec::with_capacity(64),
        enemies: Vec::with_capacity(128),
        loot: Vec::with_capacity(128),
        drone_target: HashMap::with_capacity(64),
        drone_loot: HashMap::with_capacity(64),
        mob_to_drone: HashMap::with_capacity(64),
        enemy_assigned: HashMap::with_capacity(64),
        loot_assigned: HashMap::with_capacity(64),
        stall_bl: StallBlacklist::default(),
        stuck_tracker: StuckTracker::default(),
        air_path_cache: AirPathCache::default(),
        rally_squad: HashSet::with_capacity(64),
        secondary_squad: HashSet::with_capacity(32),
        rally: None,
        rally_prev: None,
        last_selected_ptrs: HashSet::new(),
        portals: Vec::new(),
        portal_transit: HashMap::new(),
        portal_cooldown: HashMap::new(),
        shelter_bbox: None,
        active_radius: 40,
        ema_dt: 1.0 / 60.0,
        tier: PerfTier::High,
        good_fps_sec: 0.0,
        snap_timer: 0.25,
        attack_timer: 0.0,
        perf_log_timer: 0.0,
        cfg_check_timer: 0.0,
        cfg_last_mtime: None,
        cfg: FlightConfig::default(),
        dispatch_hyst: DispatchHysteresis::default(),
        hit_log_limiter: HitLogLimiter::default(),
        last_scan_us: 0,
        lock_log_count: 0,
        mm_frames: 0,
        last_logged_bbox: None,
        last_logged_portals: None,
    }
}

fn qpc_now() -> i64 {
    let mut v: i64 = 0;
    unsafe {
        QueryPerformanceCounter(&mut v);
    }
    v
}

fn qpc_elapsed_us(start: i64, end: i64) -> u64 {
    let mut freq = QPC_FREQ.load(Ordering::Relaxed) as i64;
    if freq <= 0 {
        let mut f: i64 = 0;
        unsafe {
            QueryPerformanceFrequency(&mut f);
        }
        if f > 0 {
            QPC_FREQ.store(f as usize, Ordering::Relaxed);
            freq = f;
        } else {
            return 0;
        }
    }
    let delta = (end - start).max(0) as u128;
    ((delta * 1_000_000) / freq as u128) as u64
}

fn log_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("flight_tech.log")))
        .unwrap_or_else(|| PathBuf::from("flight_tech.log"))
}

fn cfg_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("flight_tech.cfg")))
        .unwrap_or_else(|| PathBuf::from("flight_tech.cfg"))
}

fn maybe_reload_cfg(st: &mut State, create_if_missing: bool) -> Option<String> {
    let path = cfg_path();
    if !path.exists() {
        if create_if_missing {
            let def = FlightConfig::default();
            if std::fs::write(&path, def.to_cfg_string()).is_ok() {
                st.cfg_last_mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
                st.cfg = def;
                return Some(format!("Config created: {} ({})", path.display(), st.cfg.summary()));
            }
        }
        return None;
    }
    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    if !create_if_missing && mtime.is_some() && mtime == st.cfg_last_mtime {
        return None;
    }
    let Ok(text) = std::fs::read_to_string(&path) else {
        return None;
    };
    let (new_cfg, applied) = FlightConfig::parse(&text);
    st.cfg_last_mtime = mtime;
    if new_cfg != st.cfg || create_if_missing {
        st.cfg = new_cfg;
        Some(format!("Config reloaded ({applied} keys): {}", st.cfg.summary()))
    } else {
        None
    }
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

unsafe fn read_world_mouse_px(base: usize) -> Option<(f32, f32)> {
    let world = *((base + RVA_WORLD_PTR_GLOBAL) as *const usize);
    if world < 0x10000 {
        return None;
    }
    let mx = *((world + OFF_WORLD_MOUSE_X) as *const i32);
    let my = *((world + OFF_WORLD_MOUSE_Y) as *const i32);
    if mx > 0 && my > 0 && mx < 100_000 && my < 100_000 {
        Some((mx as f32, my as f32))
    } else {
        None
    }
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

unsafe fn read_creature_name(c: usize) -> Option<String> {
    read_msvc_string(c + OFF_CREATURE_NAME_SSO)
        .or_else(|| read_msvc_string(c + OFF_CREATURE_NAME_SSO + 4))
}

fn is_flight_guard_name(name: &str) -> bool {
    name == "flying_turret_drone" || name == "flying_tesla_drone"
}

fn is_peaceful_name(name: &str) -> bool {
    matches!(
        name,
        "sheep" | "yak" | "duck" | "toad" | "fish_red" | "fish_china" | "ball_fish" | "elven_mage" | "slug"
    )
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
    if base == 0 || tf < 0x10000 || !x.is_finite() || !y.is_finite() {
        return;
    }
    let f: TransformSetPosFn = std::mem::transmute(base + RVA_TRANSFORM_SET_POS);
    f(tf as *mut c_void, x, y);
}

unsafe fn get_creature_pos(c: usize, tf: usize) -> Option<(f32, f32)> {
    if c >= 0x10000 {
        let px = *((c + OFF_CREATURE_AI_POS_X) as *const f32);
        let py = *((c + OFF_CREATURE_AI_POS_Y) as *const f32);
        if px.is_finite() && py.is_finite() && (px.abs() > 1.0 || py.abs() > 1.0) {
            return Some((px, py));
        }
    }
    get_transform_pos(tf)
}

unsafe fn set_creature_pos(c: usize, tf: usize, x: f32, y: f32) {
    if !x.is_finite() || !y.is_finite() {
        return;
    }
    if c >= 0x10000 {
        *((c + OFF_CREATURE_AI_POS_X) as *mut f32) = x;
        *((c + OFF_CREATURE_AI_POS_Y) as *mut f32) = y;
    }
    set_transform_pos(tf, x, y);
}

unsafe fn set_creature_target_cell(c: usize, x: f32, y: f32) {
    if c < 0x10000 || !x.is_finite() || !y.is_finite() {
        return;
    }
    *((c + OFF_CREATURE_TARGET_CELL_X) as *mut i32) = (x / PX_PER_TILE).floor() as i32;
    *((c + OFF_CREATURE_TARGET_CELL_Y) as *mut i32) = (y / PX_PER_TILE).floor() as i32;
}

unsafe fn creature_has_id(creature: usize, id: u32) -> bool {
    let base = exe_base();
    if base == 0 || creature < 0x10000 {
        return false;
    }
    let f: CheckIdFn = std::mem::transmute(base + RVA_IENEMY_CHECK_ID);
    f((creature + OFF_CREATURE_BATTLE_ENTITY) as *const c_void, id)
}

unsafe fn is_target_selected(c: usize) -> bool {
    c >= 0x10000 && *((c + OFF_IENEMY_TARGET_SELECTED) as *const u8) != 0
}

unsafe fn is_attackable_enemy(c: usize, cname: Option<&str>, selected: bool) -> bool {
    if let Some(nm) = cname {
        if is_flight_guard_name(nm) || nm == "flight_dummy" {
            return false;
        }
        if !selected && is_peaceful_name(nm) {
            return false;
        }
    }
    if creature_has_id(c, ID_DWARF_ALLY) {
        return false;
    }
    if selected {
        return true;
    }
    if creature_has_id(c, ID_ANIMAL) || creature_has_id(c, ID_FISH) {
        return false;
    }
    creature_has_id(c, ID_MONSTER) && creature_has_id(c, ID_WORKERS_ENEMIES)
}

unsafe fn read_creature_hp(base: usize, c: usize) -> Option<(f32, f32)> {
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
    // Byte-verified in Creature::OnAttack (0x0036BBB0 +0x0DF) & BattleEntity::OnAttack (0x002C4F30):
    // HP = HP - dmg, so POSITIVE dmg deals damage (negative dmg HEALS!).
    on_attack(ie, std::ptr::null(), dmg.abs(), 0x00);
}

unsafe fn is_worker_ptr(c: usize, wb: usize, wc: usize) -> bool {
    for j in 0..wc {
        if *((wb + j * 4) as *const usize) == c {
            return true;
        }
    }
    false
}

unsafe fn is_creature_still_live(base: usize, target: usize) -> bool {
    if target < 0x10000 {
        return false;
    }
    let mm = *((base + RVA_MONSTERS_PTR_GLOBAL) as *const usize);
    if mm < 0x10000 {
        return false;
    }
    let cb = *((mm + OFF_MM_CREATURES_BEGIN) as *const usize);
    let ce = *((mm + OFF_MM_CREATURES_END) as *const usize);
    if cb < 0x10000 || ce <= cb || (ce - cb) % 4 != 0 {
        return false;
    }
    let ccnt = ((ce - cb) / 4).min(1024);
    let mut found = false;
    for i in 0..ccnt {
        if *((cb + i * 4) as *const usize) == target {
            found = true;
            break;
        }
    }
    found && matches!(read_creature_hp(base, target), Some((hp, _)) if hp > 0.0)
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
    let count = ((end - begin) / 4).min(512);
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

fn shelter_center_px(bbox: Option<(f32, f32, f32, f32, usize)>) -> Option<(f32, f32)> {
    bbox.map(|(x0, y0, x1, y1, _)| ((x0 + x1) * 0.5 * PX_PER_TILE, (y0 + y1) * 0.5 * PX_PER_TILE))
}

unsafe fn read_item_entity_pos(ie: usize) -> Option<(f32, f32)> {
    let tf = *((ie + OFF_GO_TRANSFORM) as *const usize);
    if tf >= 0x10000 {
        let px = *((tf + OFF_TRANSFORM_POS_X) as *const f32);
        let py = *((tf + OFF_TRANSFORM_POS_Y) as *const f32);
        if px.is_finite() && py.is_finite() && (px.abs() > 1.0 || py.abs() > 1.0) {
            return Some((px, py));
        }
        let cx = *((tf + OFF_TRANSFORM_CELL_X) as *const i32);
        let cy = *((tf + OFF_TRANSFORM_CELL_Y) as *const i32);
        if cx > 0 && cy > 0 && cx < 2000 && cy < 2000 {
            return Some((
                cx as f32 * PX_PER_TILE + PX_PER_TILE * 0.5,
                cy as f32 * PX_PER_TILE + PX_PER_TILE * 0.5,
            ));
        }
        let lx = *((tf + OFF_TRANSFORM_LOCAL_POS_X) as *const f32);
        let ly = *((tf + OFF_TRANSFORM_LOCAL_POS_Y) as *const f32);
        if lx.is_finite() && ly.is_finite() && (lx.abs() > 1.0 || ly.abs() > 1.0) {
            return Some((lx, ly));
        }
    }
    let bx = *((ie + OFF_GO_BBOX_POS_X) as *const f32);
    let by = *((ie + OFF_GO_BBOX_POS_Y) as *const f32);
    if bx.is_finite() && by.is_finite() && (bx.abs() > 1.0 || by.abs() > 1.0) {
        return Some((bx, by));
    }
    None
}

unsafe fn scan_portals(base: usize) -> Vec<PortalSnap> {
    let mut out = Vec::new();
    let world = *((base + RVA_WORLD_PTR_GLOBAL) as *const usize);
    if world < 0x10000 {
        return out;
    }
    let begin = *((world + OFF_WORLD_ITEM_ENTITIES_BEGIN) as *const usize);
    let end = *((world + OFF_WORLD_ITEM_ENTITIES_END) as *const usize);
    if begin < 0x10000 || end <= begin || (end - begin) % 4 != 0 {
        return out;
    }
    let count = ((end - begin) / 4).min(512);
    for i in 0..count {
        let ie = *((begin + i * 4) as *const usize);
        if ie < 0x10000 || *((ie + OFF_ENTITY_NEED_REMOVE) as *const u8) != 0 {
            continue;
        }
        let item = *((ie + OFF_IE_ITEM_PTR) as *const usize);
        if item < 0x10000 {
            continue;
        }
        let Some(name) = read_msvc_string(item + OFF_ITEM_NAME_STR) else { continue };
        let kind = match name.as_str() {
            "mportal" => 0u8,
            "home" => 1u8,
            _ => continue,
        };
        if let Some((x, y)) = read_item_entity_pos(ie) {
            out.push(PortalSnap { kind, x, y });
        }
    }
    out
}

/// Assign cost-planned portal-entry transits for drones heading to a locked target (including
/// crossed-swords `TargetSelect` enemies), rally point, or home shelter. Handles both long map
/// jumps AND short wall-blocked hops (e.g. Portal #3 -> Portal #1 around solid dirt).
unsafe fn assign_portal_transits(base: usize, st: &mut State) {
    if st.guards.is_empty() {
        return;
    }
    let home = shelter_center_px(st.shelter_bbox);
    let rally = st.rally.as_ref().map(|r| (r.x, r.y));
    let rally_prev = st.rally_prev.as_ref().map(|r| (r.x, r.y));
    let live: HashSet<usize> = st.guards.iter().map(|g| g.ptr).collect();
    st.portal_transit.retain(|k, _| live.contains(k));
    st.portal_cooldown.retain(|k, _| live.contains(k));
    if st.portals.len() < 2 {
        return;
    }

    let portal_coords: Vec<(f32, f32)> = st.portals.iter().map(|p| (p.x, p.y)).collect();
    let mut cancel: Vec<usize> = Vec::new();
    let mut add: Vec<(usize, PortalTransit, String)> = Vec::new();
    for g in &st.guards {
        // Priority 1: rally point if far from new rally (abandon stale enclosed dungeon targets!).
        // Priority 2: locked enemy target (incl. player-clicked crossed-swords target).
        // Priority 3: home shelter center.
        let rally_far = if st.rally_squad.contains(&g.ptr) {
            rally.filter(|&(rx, ry)| (rx - g.x).hypot(ry - g.y) > 14.0 * PX_PER_TILE)
        } else {
            None
        };
        let target_dest = if rally_far.is_some() {
            None
        } else {
            st.drone_target.get(&g.ptr).and_then(|&ec| {
                st.enemies.iter().find(|e| e.ptr == ec && e.hp > 0.0).map(|e| (e.x, e.y))
            })
        };
        let dest = if let Some(rf) = rally_far {
            rf
        } else if let Some(td) = target_dest {
            td
        } else if st.rally_squad.contains(&g.ptr) {
            match rally {
                Some(r) => r,
                None => continue,
            }
        } else if st.secondary_squad.contains(&g.ptr) {
            match rally_prev {
                Some(r) => r,
                None => continue,
            }
        } else {
            match home {
                Some(h) => h,
                None => continue,
            }
        };
        let d_dest = (dest.0 - g.x).hypot(dest.1 - g.y);
        if let Some(tr) = st.portal_transit.get(&g.ptr) {
            let dst_ok = (tr.dst_x - dest.0).hypot(tr.dst_y - dest.1) <= PORTAL_EXIT_MATCH_PX;
            let src_alive = st
                .portals
                .iter()
                .any(|p| (p.x - tr.src_x).hypot(p.y - tr.src_y) <= 2.0 * PX_PER_TILE);
            let src_gone = !src_alive
                || (tr.src_x - g.x).hypot(tr.src_y - g.y)
                    > (PORTAL_MAX_SRC_DIST_TILES + 10.0) * PX_PER_TILE;
            let close_with_los = d_dest <= st.cfg.attack_range_tiles * PX_PER_TILE
                && has_line_of_sight(base, g.x, g.y, dest.0, dest.1);
            if close_with_los || !dst_ok || src_gone {
                cancel.push(g.ptr);
            }
            continue;
        }
        if st.portal_cooldown.get(&g.ptr).copied().unwrap_or(0.0) > 0.0 {
            // Allow immediate return-portal escape when stranded far from dest (>14t) without LOS
            // inside an enclosed pocket (e.g. underground lava cave after enemies died).
            let stranded_far = d_dest > 14.0 * PX_PER_TILE
                && target_dest.is_none()
                && !has_line_of_sight(base, g.x, g.y, dest.0, dest.1);
            if !stranded_far {
                continue;
            }
        }
        if let Some((si, di, best_c, direct_c)) = plan_portal_route(
            g.x,
            g.y,
            dest.0,
            dest.1,
            &portal_coords,
            |ax, ay, bx, by| has_line_of_sight(base, ax, ay, bx, by),
        ) {
            let (px, py) = portal_coords[si];
            let (qx, qy) = portal_coords[di];
            let msg = format!(
                "Portal plan: drone ({:.1},{:.1}) -> in({:.1},{:.1}) -> out({:.1},{:.1}) -> dest({:.1},{:.1}) [cost={best_c:.1}t vs direct={direct_c:.1}t]",
                g.x / PX_PER_TILE,
                g.y / PX_PER_TILE,
                px / PX_PER_TILE,
                py / PX_PER_TILE,
                qx / PX_PER_TILE,
                qy / PX_PER_TILE,
                dest.0 / PX_PER_TILE,
                dest.1 / PX_PER_TILE,
            );
            add.push((g.ptr, PortalTransit { src_x: px, src_y: py, dst_x: qx, dst_y: qy }, msg));
        }
    }
    for ptr in cancel {
        st.portal_transit.remove(&ptr);
    }
    for (ptr, tr, msg) in add {
        log_line(&msg);
        st.portal_transit.insert(ptr, tr);
    }
}

unsafe fn warp_squad_via_portal(
    base: usize,
    targets: &[(usize, f32, f32)],
    dest_x: f32,
    dest_y: f32,
    tag: &str,
    force: bool,
) {
    let mut warped = 0usize;
    for (idx, &(c, gx, gy)) in targets.iter().enumerate() {
        let d = (dest_x - gx).hypot(dest_y - gy);
        if d <= PORTAL_WARP_DIST_PX {
            continue;
        }
        let blocked = {
            if let Ok(guard) = STATE.try_lock() {
                guard
                    .as_ref()
                    .map(|st| {
                        st.portal_transit.contains_key(&c)
                            || (!force && st.portal_cooldown.get(&c).copied().unwrap_or(0.0) > 0.0)
                    })
                    .unwrap_or(false)
            } else {
                false
            }
        };
        if blocked {
            continue;
        }
        if !is_creature_still_live(base, c) {
            continue;
        }
        let tf = *((c + OFF_CREATURE_TRANSFORM) as *const usize);
        let ox = ((idx as i32 % 5) - 2) as f32 * 48.0;
        let oy = (((idx as i32 / 5) % 3) - 1) as f32 * 44.0 - 30.0;
        let nx = (dest_x + ox).max(60.0);
        let ny = (dest_y + oy).max(60.0);
        set_creature_pos(c, tf, nx, ny);
        set_creature_target_cell(c, dest_x, dest_y);
        if let Ok(mut guard) = STATE.try_lock() {
            if let Some(st) = guard.as_mut() {
                let cd = st.cfg.portal_cooldown_sec;
                st.portal_cooldown.insert(c, cd);
                clear_drone_target(st, c);
            }
        }
        warped += 1;
    }
    if warped > 0 {
        log_line(&format!(
            "Portal transit ({tag}): {warped} drone(s) warped to ({dest_x:.0},{dest_y:.0})"
        ));
    }
}

/// RTS Dual-Zone allocator: New/Primary rally gets main force, Old/Secondary rally keeps
/// 0..=3 lean rearguard drones scaled to remaining threat (never starves the new rally!).
/// Returns `(to_rally, to_home)` warp lists for drones switching zones.
fn rebalance_squads(st: &mut State, force: bool) -> (Vec<(usize, f32, f32)>, Vec<(usize, f32, f32)>) {
    let n = st.guards.len();
    if n == 0 {
        st.rally_squad.clear();
        st.secondary_squad.clear();
        return (Vec::new(), Vec::new());
    }
    if st.rally.is_none() && st.rally_prev.is_none() {
        st.dispatch_hyst.reset();
        let mut new_squad: HashSet<usize> = HashSet::new();
        let mut new_sec: HashSet<usize> = HashSet::new();
        let mut home_list: Vec<(usize, f32, f32)> = Vec::new();
        for g in &st.guards {
            let cooling = !force && st.portal_cooldown.get(&g.ptr).copied().unwrap_or(0.0) > 0.0;
            if st.rally_squad.contains(&g.ptr) {
                if cooling {
                    new_squad.insert(g.ptr);
                } else {
                    home_list.push((g.ptr, g.x, g.y));
                }
            } else if st.secondary_squad.contains(&g.ptr) {
                if cooling {
                    new_sec.insert(g.ptr);
                } else {
                    home_list.push((g.ptr, g.x, g.y));
                }
            }
        }
        st.rally_squad = new_squad;
        st.secondary_squad = new_sec;
        return (Vec::new(), home_list);
    }

    let r_rad_sq = (st.cfg.rally_engage_radius_tiles * PX_PER_TILE).powi(2);
    let pri_pos = st.rally.as_ref().map(|r| (r.x, r.y));
    let sec_pos = st.rally_prev.as_ref().map(|r| (r.x, r.y));

    let mut home_threat = 0.0f32;
    let mut pri_threat = 0.0f32;
    let mut sec_threat = 0.0f32;
    for e in &st.enemies {
        let w = if e.is_boss { 4.0 } else { 1.0 };
        if e.in_shelter {
            home_threat += w;
        }
        if let Some((px, py)) = pri_pos {
            let dx = e.x - px;
            let dy = e.y - py;
            if dx * dx + dy * dy <= r_rad_sq {
                pri_threat += w;
            }
        }
        if let Some((sx, sy)) = sec_pos {
            let dx = e.x - sx;
            let dy = e.y - sy;
            if dx * dx + dy * dy <= r_rad_sq {
                sec_threat += w;
            }
        }
    }

    let manual_pri = st.rally.as_ref().map(|r| r.manual).unwrap_or(false);
    let (reserve, raw_pri, raw_sec) = allocate_squads(
        n,
        home_threat,
        pri_threat,
        sec_threat,
        pri_pos.is_some(),
        sec_pos.is_some(),
        manual_pri,
    );
    let avail = n.saturating_sub(reserve);
    let sec_count = raw_sec.min(avail);
    let pri_cap = avail.saturating_sub(sec_count);
    let pri_count = if pri_pos.is_some() {
        st.dispatch_hyst.resolve(raw_pri, pri_cap, force, st.cfg.dispatch_hold_sec)
    } else {
        st.dispatch_hyst.reset();
        0
    };

    // 1:1 alternating role mixing (stable sorted by pointer)
    let mut turrets: Vec<&GuardSnap> = st
        .guards
        .iter()
        .filter(|g| g.name == "flying_turret_drone")
        .collect();
    let mut teslas: Vec<&GuardSnap> = st
        .guards
        .iter()
        .filter(|g| g.name == "flying_tesla_drone")
        .collect();
    turrets.sort_by_key(|g| g.ptr);
    teslas.sort_by_key(|g| g.ptr);

    let mut ordered: Vec<usize> = Vec::with_capacity(n);
    let (mut ti, mut si) = (0usize, 0usize);
    while ti < turrets.len() || si < teslas.len() {
        if ti < turrets.len() {
            ordered.push(turrets[ti].ptr);
            ti += 1;
        }
        if si < teslas.len() {
            ordered.push(teslas[si].ptr);
            si += 1;
        }
    }

    // Assign primary (new rally) first, then lean secondary (old rally) rearguard.
    let desired_pri: HashSet<usize> = ordered.iter().copied().take(pri_count).collect();
    let desired_sec: HashSet<usize> = ordered
        .iter()
        .copied()
        .skip(pri_count)
        .take(sec_count)
        .collect();

    let mut new_pri: HashSet<usize> = HashSet::with_capacity(desired_pri.len());
    let mut new_sec: HashSet<usize> = HashSet::with_capacity(desired_sec.len());
    for g in &st.guards {
        let was_pri = st.rally_squad.contains(&g.ptr);
        let was_sec = st.secondary_squad.contains(&g.ptr);
        let want_pri = desired_pri.contains(&g.ptr);
        let want_sec = desired_sec.contains(&g.ptr);
        let cooling = !force && st.portal_cooldown.get(&g.ptr).copied().unwrap_or(0.0) > 0.0;
        let final_pri = should_keep_zone_during_cooldown(was_pri, want_pri, cooling);
        if final_pri {
            new_pri.insert(g.ptr);
        } else if should_keep_zone_during_cooldown(was_sec, want_sec, cooling) {
            new_sec.insert(g.ptr);
        }
    }

    let to_rally: Vec<(usize, f32, f32)> = st
        .guards
        .iter()
        .filter(|g| new_pri.contains(&g.ptr) && !st.rally_squad.contains(&g.ptr))
        .map(|g| (g.ptr, g.x, g.y))
        .collect();
    let to_home: Vec<(usize, f32, f32)> = st
        .guards
        .iter()
        .filter(|g| {
            (st.rally_squad.contains(&g.ptr) || st.secondary_squad.contains(&g.ptr))
                && !new_pri.contains(&g.ptr)
                && !new_sec.contains(&g.ptr)
        })
        .map(|g| (g.ptr, g.x, g.y))
        .collect();

    if st.rally_squad.len() != new_pri.len()
        || st.secondary_squad.len() != new_sec.len()
        || !to_rally.is_empty()
        || !to_home.is_empty()
    {
        let tag = st
            .rally
            .as_ref()
            .map(|r| r.source)
            .or_else(|| st.rally_prev.as_ref().map(|r| r.source))
            .unwrap_or("home");
        log_line(&format!(
            "Squad ({tag}): total={n} home={reserve} new={} old={} (homeT={home_threat:.0}, newT={pri_threat:.0}, oldT={sec_threat:.0})",
            new_pri.len(),
            new_sec.len()
        ));
    }
    st.rally_squad = new_pri;
    st.secondary_squad = new_sec;
    (to_rally, to_home)
}

fn set_rally_point(st: &mut State, x: f32, y: f32, manual: bool, source: &'static str) {
    let max_idle = if manual { 60.0 } else { 30.0 };
    if let Some(old) = st.rally.take() {
        let moved = (old.x - x).hypot(old.y - y);
        if moved >= 12.0 * PX_PER_TILE {
            // Clear stale dungeon targets & portal cooldowns on manual redirect so trapped drones exit immediately!
            if manual {
                st.drone_target.clear();
                st.enemy_assigned.clear();
                st.portal_cooldown.clear();
                st.portal_transit.clear();
            }
            let r_rad_sq = (st.cfg.rally_engage_radius_tiles * PX_PER_TILE).powi(2);
            let old_has_enemy = st
                .enemies
                .iter()
                .any(|e| (e.x - old.x).powi(2) + (e.y - old.y).powi(2) <= r_rad_sq);
            if old_has_enemy {
                let mut demoted = old;
                demoted.idle_sec = 0.0;
                demoted.max_idle_sec = 20.0;
                demoted.manual = false;
                log_line(&format!(
                    "Rally DEMOTED (old): ({:.0},{:.0}) kept with 0..3 rearguard",
                    demoted.x, demoted.y
                ));
                st.rally_prev = Some(demoted);
            } else {
                st.rally_prev = None;
            }
        }
    }
    st.rally = Some(RallyPoint {
        x,
        y,
        idle_sec: 0.0,
        max_idle_sec: max_idle,
        manual,
        source,
    });
    log_line(&format!("Rally SET ({source}): ({x:.0},{y:.0}) idle_limit={max_idle:.0}s"));
}

unsafe fn cache_dismiss_res_id(base: usize) {
    if CACHE_DONE.load(Ordering::Relaxed) {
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
    CACHE_DONE.store(true, Ordering::SeqCst);
    let get_ptr: WorldGetResPtrFn = std::mem::transmute(base + RVA_WORLD_GET_RES_PTR);
    let mut found_id: i32 = -1;
    let mut named_ok = 0usize;
    for idx in 0..count {
        let rp = get_ptr(world as *const c_void, idx as i32);
        if rp.is_null() {
            continue;
        }
        if let Some(nm) = read_msvc_string(rp as usize + OFF_RES_NAME_SSO) {
            named_ok += 1;
            if nm == "flight_dismiss" {
                found_id = idx as i32;
            }
        }
    }
    DISMISS_RES_ID.store(found_id, Ordering::SeqCst);
    log_line(&format!(
        "Cached flight_dismiss res_id={found_id} (named_ok={named_ok}/{count}, name_off=+0x{OFF_RES_NAME_SSO:X})"
    ));
}

unsafe fn clear_flying_guards(base: usize, center: Option<(f32, f32, f32)>) -> usize {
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

    let mut targets: Vec<usize> = Vec::new();
    for i in 0..ccnt {
        let c = *((cb + i * 4) as *const usize);
        if c < 0x10000 || is_worker_ptr(c, wb, wc) {
            continue;
        }
        let name_hit = read_creature_name(c)
            .map(|n| is_flight_guard_name(&n))
            .unwrap_or(false);
        if !name_hit {
            continue;
        }
        if let Some((fx, fy, radius_px)) = center {
            let c_tf = *((c + OFF_CREATURE_TRANSFORM) as *const usize);
            let Some((cx, cy)) = get_transform_pos(c_tf) else { continue };
            let dx = cx - fx;
            let dy = cy - fy;
            if dx * dx + dy * dy > radius_px * radius_px {
                continue;
            }
        }
        targets.push(c);
    }

    let kill_fn: CreatureKillFn = std::mem::transmute(base + RVA_CREATURE_KILL);
    let mut killed = 0usize;
    for c in targets {
        kill_fn(c as *mut c_void);
        killed += 1;
    }
    if killed > 0 {
        if let Ok(mut guard) = STATE.try_lock() {
            if let Some(st) = guard.as_mut() {
                st.guards.clear();
                st.enemies.clear();
                st.drone_target.clear();
                st.enemy_assigned.clear();
                st.rally_squad.clear();
                st.secondary_squad.clear();
                st.portal_transit.clear();
                st.portal_cooldown.clear();
                if center.is_none() {
                    st.tracked.clear();
                }
            }
        }
    }
    killed
}

unsafe fn refresh_snapshot(base: usize, st: &mut State, dt_since_last: f32) -> (Option<(f32, f32)>, Vec<(usize, f32, f32)>, Vec<(usize, f32, f32)>) {
    let t0 = qpc_now();
    st.guards.clear();
    st.enemies.clear();
    st.shelter_bbox = read_shelter_bbox();
    let portals = scan_portals(base);
    let psig: Vec<(u8, i32, i32)> = portals
        .iter()
        .map(|p| (p.kind, (p.x / PX_PER_TILE) as i32, (p.y / PX_PER_TILE) as i32))
        .collect();
    if st.last_logged_portals.as_ref() != Some(&psig) {
        st.last_logged_portals = Some(psig);
        if portals.is_empty() {
            log_line("Portals: none");
        } else {
            let desc: Vec<String> = portals
                .iter()
                .map(|p| {
                    format!(
                        "{}({:.0},{:.0})",
                        if p.kind == 0 { "mportal" } else { "home" },
                        p.x,
                        p.y
                    )
                })
                .collect();
            log_line(&format!("Portals: {}", desc.join(", ")));
        }
    }
    st.portals = portals;

    let (bx0, by0, bx1, by1) = if let Some((x0, y0, x1, y1, rooms)) = st.shelter_bbox {
        let pad = st.cfg.outer_pad_tiles;
        let half_span = ((x1 - x0).abs().max((y1 - y0).abs()) * 0.5).ceil() as i32;
        let radius = (half_span + pad as i32).clamp(16, st.tier.radius_cap_tiles());
        st.active_radius = radius;
        let sig = (x0 as i32, y0 as i32, x1 as i32, y1 as i32, radius);
        if st.last_logged_bbox != Some(sig) {
            st.last_logged_bbox = Some(sig);
            log_line(&format!(
                "Shelter ({rooms} rooms): X[{x0:.0}..{x1:.0}] Y[{y0:.0}..{y1:.0}] -> radius={radius} (tier={}, pad=+{pad:.0})",
                st.tier.label()
            ));
        }
        (
            (x0.min(x1) - HOME_THREAT_PAD_TILES) * PX_PER_TILE,
            (y0.min(y1) - HOME_THREAT_PAD_TILES) * PX_PER_TILE,
            (x0.max(x1) + HOME_THREAT_PAD_TILES) * PX_PER_TILE,
            (y0.max(y1) + HOME_THREAT_PAD_TILES) * PX_PER_TILE,
        )
    } else {
        st.active_radius = 24.min(st.tier.radius_cap_tiles());
        (f32::MAX, f32::MAX, f32::MIN, f32::MIN)
    };

    let mm = *((base + RVA_MONSTERS_PTR_GLOBAL) as *const usize);
    if mm < 0x10000 {
        st.last_scan_us = qpc_elapsed_us(t0, qpc_now());
        return (None, Vec::new(), Vec::new());
    }
    let cb = *((mm + OFF_MM_CREATURES_BEGIN) as *const usize);
    let ce = *((mm + OFF_MM_CREATURES_END) as *const usize);
    if cb < 0x10000 || ce <= cb || (ce - cb) % 4 != 0 {
        st.last_scan_us = qpc_elapsed_us(t0, qpc_now());
        return (None, Vec::new(), Vec::new());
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

    for i in 0..ccnt {
        let c = *((cb + i * 4) as *const usize);
        if c < 0x10000 || is_worker_ptr(c, wb, wc) {
            continue;
        }
        let c_tf = *((c + OFF_CREATURE_TRANSFORM) as *const usize);
        let cname = read_creature_name(c);

        if let Some(ref nm) = cname {
            if nm == "flying_turret_drone" || nm == "flying_tesla_drone" {
                let Some((cx, cy)) = get_creature_pos(c, c_tf) else { continue };
                if nm == "flying_turret_drone" {
                    st.guards.push(GuardSnap { ptr: c, x: cx, y: cy, dmg: st.cfg.dmg_turret, name: "flying_turret_drone" });
                } else {
                    st.guards.push(GuardSnap { ptr: c, x: cx, y: cy, dmg: st.cfg.dmg_tesla, name: "flying_tesla_drone" });
                }
                continue;
            }
        }
        let Some((cx, cy)) = get_transform_pos(c_tf) else { continue };

        let selected = is_target_selected(c);
        if !is_attackable_enemy(c, cname.as_deref(), selected) {
            continue;
        }
        let Some((hp, _mx)) = read_creature_hp(base, c) else { continue };
        if hp <= 0.0 {
            continue;
        }
        let in_shelter = cx >= bx0 && cx <= bx1 && cy >= by0 && cy <= by1;
        let nm = cname.unwrap_or_else(|| "enemy".to_owned());
        let is_boss = nm.contains("boss");
        st.enemies.push(EnemySnap { ptr: c, x: cx, y: cy, hp, in_shelter, is_boss, is_selected: selected, name: nm });
    }

    // Player crossed-swords ("发起进攻") auto-rally:
    // Clicking Attack on ANY enemy outside shelter immediately rallies the squad there
    // (even 80+ tiles away with no dwarfs nearby or no portal nearby!).
    let sel_outside: Vec<(usize, f32, f32)> = st
        .enemies
        .iter()
        .filter(|e| e.is_selected && !e.in_shelter)
        .map(|e| (e.ptr, e.x, e.y))
        .collect();
    if !sel_outside.is_empty() {
        let newest = sel_outside
            .iter()
            .copied()
            .find(|(p, _, _)| !st.last_selected_ptrs.contains(p));
        let trigger_pos = newest.map(|(_, x, y)| (x, y)).or_else(|| {
            if st.rally.is_none() {
                Some((sel_outside[0].1, sel_outside[0].2))
            } else {
                None
            }
        });
        if let Some((tx, ty)) = trigger_pos {
            let cluster_r = 25.0 * PX_PER_TILE;
            let (mut sx, mut sy, mut cnt) = (0.0f32, 0.0f32, 0usize);
            for &(_, ex, ey) in &sel_outside {
                if (ex - tx).hypot(ey - ty) <= cluster_r {
                    sx += ex;
                    sy += ey;
                    cnt += 1;
                }
            }
            if cnt > 0 {
                let cx = sx / cnt as f32;
                let cy = sy / cnt as f32;
                let should_set = match st.rally.as_ref() {
                    Some(r) if r.source == "attack" => {
                        (r.x - cx).hypot(r.y - cy) > 8.0 * PX_PER_TILE
                    }
                    _ => true,
                };
                if should_set {
                    set_rally_point(st, cx, cy, true, "attack");
                }
            }
        }
    }
    st.last_selected_ptrs = sel_outside.iter().map(|(p, _, _)| *p).collect();

    // Auto front-line follow: when no manual rally is active, detect dwarves fighting outside shelter
    if st.rally.as_ref().map(|r| !r.manual).unwrap_or(true) && !st.enemies.is_empty() && wc >= 1 {
        if let Some((sx, sy)) = shelter_center_px(st.shelter_bbox) {
            let mut sum_x = 0.0f32;
            let mut sum_y = 0.0f32;
            let mut fighters = 0usize;
            for j in 0..wc {
                let w = *((wb + j * 4) as *const usize);
                if w < 0x10000 {
                    continue;
                }
                let wtf = *((w + OFF_CREATURE_TRANSFORM) as *const usize);
                let Some((wx, wy)) = get_transform_pos(wtf) else { continue };
                if (wx - sx).hypot(wy - sy) < AUTO_RALLY_MIN_PX {
                    continue;
                }
                let near_enemy = st
                    .enemies
                    .iter()
                    .any(|e| !e.in_shelter && (e.x - wx).hypot(e.y - wy) <= 15.0 * PX_PER_TILE);
                if near_enemy {
                    sum_x += wx;
                    sum_y += wy;
                    fighters += 1;
                }
            }
            if fighters >= 1 {
                let fx = sum_x / fighters as f32;
                let fy = sum_y / fighters as f32;
                let update_auto = st
                    .rally
                    .as_ref()
                    .map(|r| (r.x - fx).hypot(r.y - fy) > 10.0 * PX_PER_TILE)
                    .unwrap_or(true);
                if update_auto {
                    set_rally_point(st, fx, fy, false, "dwarfs");
                } else if let Some(ref mut r) = st.rally {
                    r.idle_sec = 0.0;
                }
            }
        }
    }

    // Update primary & secondary rally idle expiration (auto-return home when cleared)
    let r_rad_sq = (st.cfg.rally_engage_radius_tiles * PX_PER_TILE).powi(2);
    let mut recall_now = false;
    if let Some(ref mut r) = st.rally {
        let has_enemy = st
            .enemies
            .iter()
            .any(|e| (e.x - r.x).powi(2) + (e.y - r.y).powi(2) <= r_rad_sq);
        if has_enemy {
            r.idle_sec = 0.0;
        } else {
            r.idle_sec += dt_since_last;
            if r.idle_sec >= r.max_idle_sec {
                recall_now = true;
            }
        }
    }
    if recall_now {
        if let Some(promoted) = st.rally_prev.take() {
            log_line("Rally CLEARED (idle) -> promoting old rally to primary.");
            st.rally = Some(promoted);
        } else {
            log_line("Rally CLEARED (idle timeout) -> returning home via portal.");
            st.rally = None;
        }
    }
    let mut clear_prev = false;
    if let Some(ref mut r) = st.rally_prev {
        let has_enemy = st
            .enemies
            .iter()
            .any(|e| (e.x - r.x).powi(2) + (e.y - r.y).powi(2) <= r_rad_sq);
        if has_enemy {
            r.idle_sec = 0.0;
        } else {
            r.idle_sec += dt_since_last;
            if r.idle_sec >= r.max_idle_sec {
                clear_prev = true;
            }
        }
    }
    if clear_prev {
        log_line("Old rally CLEARED (empty) -> merging all drones to new rally / home.");
        st.rally_prev = None;
    }

    // Prune stale drone assignments & stall blacklist
    if st.enemies.is_empty() {
        st.drone_target.clear();
        st.enemy_assigned.clear();
        let empty = HashSet::new();
        st.stall_bl.retain_live(&empty);
    } else {
        let live: HashSet<usize> = st.enemies.iter().map(|e| e.ptr).collect();
        st.stall_bl.retain_live(&live);
        st.drone_target.retain(|_, e| live.contains(e) && !st.stall_bl.is_blocked(*e));
        st.enemy_assigned.clear();
        for &e in st.drone_target.values() {
            *st.enemy_assigned.entry(e).or_insert(0) += 1;
        }
    }
    let live_guards: HashSet<usize> = st.guards.iter().map(|g| g.ptr).collect();
    st.mob_to_drone.retain(|m, _| live_guards.contains(m));
    st.stuck_tracker.retain_live(&live_guards);
    st.air_path_cache.retain_live(&live_guards);

    // Scan dropped loot (DynamicEntity vector at world+0x188) for orange/blue loot rescue.
    st.loot.clear();
    if st.cfg.loot_enabled {
        let world = *((base + RVA_WORLD_PTR_GLOBAL) as *const usize);
        if world >= 0x10000 {
            scan_world_loot(base, world, st);
        }
    }
    if st.loot.is_empty() {
        st.drone_loot.clear();
        st.loot_assigned.clear();
    } else {
        let live_loot: HashSet<usize> = st.loot.iter().map(|l| l.de_ptr).collect();
        st.drone_loot.retain(|m, de| live_guards.contains(m) && live_loot.contains(de));
        st.loot_assigned.clear();
        for &de in st.drone_loot.values() {
            *st.loot_assigned.entry(de).or_insert(0) += 1;
        }
    }

    let rally_pos = st.rally.as_ref().map(|r| (r.x, r.y));
    let (to_rally, to_home) = rebalance_squads(st, false);
    assign_portal_transits(base, st);
    st.last_scan_us = qpc_elapsed_us(t0, qpc_now());
    (rally_pos, to_rally, to_home)
}

fn score_enemy(gx: f32, gy: f32, e: &EnemySnap, assigned: u32, is_current: bool) -> f32 {
    let dx = e.x - gx;
    let dy = e.y - gy;
    let mut s = dx * dx + dy * dy;
    let other = if is_current { assigned.saturating_sub(1) } else { assigned };
    s += other as f32 * CROWD_PENALTY_SQ;
    if e.in_shelter {
        s *= 0.70;
    }
    if e.is_boss {
        s *= 0.75;
    }
    if e.is_selected {
        s *= 0.15;
    }
    s
}

fn clear_drone_target(st: &mut State, drone_key: usize) {
    if let Some(old) = st.drone_target.remove(&drone_key) {
        if let Some(cnt) = st.enemy_assigned.get_mut(&old) {
            *cnt = cnt.saturating_sub(1);
        }
    }
}

fn pick_smart_target(
    st: &mut State,
    drone_key: usize,
    gx: f32,
    gy: f32,
    ax: f32,
    ay: f32,
    radius_px: f32,
    skip_lethal: bool,
) -> Option<(usize, f32, f32, f32, String)> {
    if st.enemies.is_empty() {
        clear_drone_target(st, drone_key);
        return None;
    }
    let chain_r = st.cfg.chain_aggro_radius_tiles * PX_PER_TILE;
    let leash_r = radius_px.max(40.0 * PX_PER_TILE);
    let prev = st.drone_target.get(&drone_key).copied();
    let mut prev_score: Option<f32> = None;
    let mut best: Option<(usize, f32, f32, f32, String, f32)> = None;

    for e in &st.enemies {
        if skip_lethal && e.hp <= 0.0 {
            continue;
        }
        if st.stall_bl.is_blocked(e.ptr) {
            continue;
        }
        if e.is_selected {
            let gdx = e.x - gx;
            let gdy = e.y - gy;
            let adx = e.x - ax;
            let ady = e.y - ay;
            let near_drone = gdx * gdx + gdy * gdy <= SELECTED_TARGET_RANGE_PX * SELECTED_TARGET_RANGE_PX;
            let in_rally_zone = adx * adx + ady * ady <= leash_r * leash_r;
            if !near_drone && !in_rally_zone {
                continue;
            }
        } else if !in_chain_engage_zone(e.x, e.y, ax, ay, radius_px, gx, gy, chain_r, leash_r) {
            continue;
        }
        let is_cur = prev == Some(e.ptr);
        let assigned = st.enemy_assigned.get(&e.ptr).copied().unwrap_or(0);
        let s = score_enemy(gx, gy, e, assigned, is_cur);
        if is_cur {
            prev_score = Some(s);
        }
        if best.as_ref().map(|b| s < b.5).unwrap_or(true) {
            best = Some((e.ptr, e.x, e.y, e.hp, e.name.clone(), s));
        }
    }

    let Some((mut chosen_ptr, mut cx, mut cy, mut chp, mut cname, chosen_score)) = best else {
        clear_drone_target(st, drone_key);
        return None;
    };

    if let (Some(p), Some(ps)) = (prev, prev_score) {
        if p != chosen_ptr && chosen_score >= ps * HYSTERESIS_RATIO {
            if let Some(pe) = st.enemies.iter().find(|e| e.ptr == p) {
                chosen_ptr = pe.ptr;
                cx = pe.x;
                cy = pe.y;
                chp = pe.hp;
                cname = pe.name.clone();
            }
        }
    }

    if prev != Some(chosen_ptr) {
        if let Some(old) = prev {
            if let Some(cnt) = st.enemy_assigned.get_mut(&old) {
                *cnt = cnt.saturating_sub(1);
            }
        }
        *st.enemy_assigned.entry(chosen_ptr).or_insert(0) += 1;
        st.drone_target.insert(drone_key, chosen_ptr);
    }

    Some((chosen_ptr, cx, cy, chp, cname))
}

unsafe fn trigger_drone_spark(base: usize, drone_ptr: usize, ex: f32, ey: f32, is_tesla: bool) {
    if base == 0 || drone_ptr < 0x10000 {
        return;
    }
    let spark_fn: DroneSparkFn = std::mem::transmute(base + RVA_DRONE_SPARK);
    let pos = [ex, ey];
    let (r, g, b) = if is_tesla {
        (0.18f32, 0.78f32, 1.0f32) // electric sapphire-cyan
    } else {
        (1.0f32, 0.55f32, 0.12f32) // molten orange turret
    };
    spark_fn(drone_ptr as *mut c_void, &pos, r, g, b);
}

unsafe fn is_tile_near_lava(base: usize, world: *const c_void, cx: i32, cy: i32) -> bool {
    let lava_id = *((world as usize + OFF_WORLD_LAVA_ID) as *const i32);
    if lava_id < 0 {
        return false;
    }
    let get_type: GetFrontTypeIdFn = std::mem::transmute(base + RVA_WORLD_GET_FRONT_TYPE_ID);
    for dy in -1..=6 {
        for dx in -1..=1 {
            if get_type(world, cx + dx, cy + dy) == lava_id {
                return true;
            }
        }
    }
    false
}

unsafe fn scan_world_loot(base: usize, world: usize, st: &mut State) {
    let res_begin = *((world + OFF_WORLD_RES_BEGIN) as *const usize);
    let res_end = *((world + OFF_WORLD_RES_END) as *const usize);
    if res_begin < 0x10000 || res_end <= res_begin {
        return;
    }
    let res_cnt = (res_end - res_begin) / CRAFT_RESOURCE_STRIDE;
    if res_cnt == 0 || res_cnt > 8192 {
        return;
    }
    let begin = *((world + OFF_WORLD_DYNAMIC_BEGIN) as *const usize);
    let end = *((world + OFF_WORLD_DYNAMIC_END) as *const usize);
    if begin < 0x10000 || end <= begin {
        return;
    }
    let total = (end - begin) / 4;
    let cnt = total.min(2048);
    // Iterate newest-first (tail of DynamicEntity vector) so fresh dragon drops near lava are never skipped!
    for rev in 0..cnt {
        let i = total - 1 - rev;
        let de = *((begin + i * 4) as *const usize);
        if de < 0x10000 {
            continue;
        }
        if *((de + OFF_DE_ACTIVE) as *const u8) == 0 {
            continue;
        }
        if *((de + OFF_DE_BUSY) as *const i32) != 0 {
            continue;
        }
        let res_id = *((de + OFF_DE_RES_ID) as *const i32);
        if res_id < 0 || res_id as usize >= res_cnt {
            continue;
        }
        let tf = *((de + OFF_GO_TRANSFORM) as *const usize);
        let Some((px, py)) = get_transform_pos(tf) else { continue };
        let res_row = res_begin + res_id as usize * CRAFT_RESOURCE_STRIDE;
        let name = read_msvc_string(res_row + OFF_RES_NAME_SSO).unwrap_or_default();
        if name.is_empty()
            || name.eq_ignore_ascii_case("water")
            || name.eq_ignore_ascii_case("sea_water")
            || name.eq_ignore_ascii_case("lava")
        {
            continue;
        }
        let cx = (px / PX_PER_TILE).floor() as i32;
        let cy = (py / PX_PER_TILE).floor() as i32;
        let near_lava = is_tile_near_lava(base, world as *const c_void, cx, cy);
        st.loot.push(LootSnap {
            de_ptr: de,
            res_id,
            x: px,
            y: py,
            near_lava,
            name,
        });
    }
}

fn pick_smart_loot(
    st: &mut State,
    drone_key: usize,
    gx: f32,
    gy: f32,
    ax: f32,
    ay: f32,
    anchor_r: f32,
) -> Option<(usize, f32, f32, bool, String)> {
    let local_r = 20.0 * PX_PER_TILE;
    let prev = st.drone_loot.get(&drone_key).copied();
    let mut best: Option<(usize, f32, f32, bool, String, f32)> = None;
    for l in &st.loot {
        let dist_anchor = (l.x - ax).hypot(l.y - ay);
        let dist_drone = (l.x - gx).hypot(l.y - gy);
        if dist_anchor > anchor_r && dist_drone > local_r {
            continue;
        }
        let assigned = st.loot_assigned.get(&l.de_ptr).copied().unwrap_or(0);
        let claimed_other = if prev == Some(l.de_ptr) {
            assigned > 1
        } else {
            assigned > 0
        };
        let sc = score_loot_drop(dist_drone * dist_drone, l.near_lava, claimed_other);
        if best.as_ref().map(|b| sc < b.5).unwrap_or(true) {
            best = Some((l.de_ptr, l.x, l.y, l.near_lava, l.name.clone(), sc));
        }
    }
    let (de, lx, ly, nl, nm, _) = best?;
    if prev != Some(de) {
        if let Some(old) = prev {
            if let Some(c) = st.loot_assigned.get_mut(&old) {
                *c = c.saturating_sub(1);
            }
        }
        *st.loot_assigned.entry(de).or_insert(0) += 1;
        st.drone_loot.insert(drone_key, de);
    }
    Some((de, lx, ly, nl, nm))
}

unsafe fn run_loot_rescue(base: usize) {
    let (pickups, logs) = {
        let Ok(mut guard) = STATE.try_lock() else { return };
        let Some(st) = guard.as_mut() else { return };
        if !st.cfg.loot_enabled || st.guards.is_empty() || st.loot.is_empty() {
            return;
        }
        let pickup_px = st.cfg.loot_pickup_radius_tiles * PX_PER_TILE;
        let scan_r = st.cfg.loot_scan_radius_tiles * PX_PER_TILE;
        let rally_pos = st.rally.as_ref().map(|r| (r.x, r.y));
        let prev_pos = st.rally_prev.as_ref().map(|r| (r.x, r.y));
        let home_pos = shelter_center_px(st.shelter_bbox);
        let radius_px = st.active_radius as f32 * PX_PER_TILE;
        let guards = st.guards.clone();
        let mut pickups: Vec<(usize, usize, i32, f32, f32, bool, bool, String)> = Vec::new();
        let mut claimed_now: HashSet<usize> = HashSet::new();
        let logs: Vec<String> = Vec::new();

        for g in guards {
            let is_tesla = g.name == "flying_tesla_drone";
            let in_rally = st.rally_squad.contains(&g.ptr);
            let in_sec = st.secondary_squad.contains(&g.ptr);
            let (ax, ay, ar) = if in_rally {
                match rally_pos {
                    Some((rx, ry)) => (rx, ry, st.cfg.rally_engage_radius_tiles * PX_PER_TILE),
                    None => (g.x, g.y, radius_px),
                }
            } else if in_sec {
                match prev_pos {
                    Some((rx, ry)) => (rx, ry, st.cfg.rally_engage_radius_tiles * PX_PER_TILE),
                    None => (g.x, g.y, radius_px),
                }
            } else {
                match home_pos {
                    Some((hx, hy)) => (hx, hy, radius_px),
                    None => (g.x, g.y, radius_px),
                }
            };
            let local_combat_r = 14.0 * PX_PER_TILE;
            let has_enemy = if is_tesla {
                let locked_live = st
                    .drone_target
                    .get(&g.ptr)
                    .map(|&ec| {
                        !st.stall_bl.is_blocked(ec)
                            && st.enemies.iter().any(|e| {
                                e.ptr == ec
                                    && e.hp > 0.0
                                    && ((e.x - g.x).hypot(e.y - g.y) <= local_combat_r
                                        || (e.x - ax).hypot(e.y - ay) <= ar.min(local_combat_r))
                            })
                    })
                    .unwrap_or(false);
                locked_live
                    || st.enemies.iter().any(|e| {
                        e.hp > 0.0
                            && !st.stall_bl.is_blocked(e.ptr)
                            && ((e.x - g.x).hypot(e.y - g.y) <= local_combat_r
                                || (e.is_selected && (e.x - ax).hypot(e.y - ay) <= ar))
                    })
            } else {
                st.enemies.iter().any(|e| {
                    e.hp > 0.0
                        && !st.stall_bl.is_blocked(e.ptr)
                        && ((e.x - g.x).hypot(e.y - g.y) <= local_combat_r
                            || (e.x - ax).hypot(e.y - ay) <= ar)
                })
            };
            let picked = pick_smart_loot(st, g.ptr, g.x, g.y, ax, ay, scan_r);
            let has_loot = picked.is_some();
            let urgent_lava = picked.as_ref().map(|p| p.3).unwrap_or(false);
            if !urgent_lava && choose_drone_task(is_tesla, has_enemy, has_loot) != DroneTask::Loot {
                // Clear stale loot claim if drone switched back to combat.
                if let Some(old) = st.drone_loot.remove(&g.ptr) {
                    if let Some(c) = st.loot_assigned.get_mut(&old) {
                        *c = c.saturating_sub(1);
                    }
                }
                continue;
            }
            let Some((de_ptr, lx, ly, near_lava, lname)) = picked else { continue };
            if claimed_now.contains(&de_ptr) {
                continue;
            }
            // Vacuum multi-scoop: collect ALL unclaimed active drops within pickup_radius in one tick!
            if (lx - g.x).hypot(ly - g.y) <= pickup_px {
                let drone_ptr = st.mob_to_drone.get(&g.ptr).copied().unwrap_or(0);
                for ls in &st.loot {
                    if claimed_now.contains(&ls.de_ptr) {
                        continue;
                    }
                    if (ls.x - g.x).hypot(ls.y - g.y) <= pickup_px {
                        claimed_now.insert(ls.de_ptr);
                        pickups.push((
                            ls.de_ptr,
                            drone_ptr,
                            ls.res_id,
                            ls.x,
                            ls.y,
                            is_tesla,
                            ls.near_lava,
                            ls.name.clone(),
                        ));
                    }
                }
                let _ = (de_ptr, near_lava, lname);
            }
        }
        // Drop collected items immediately from cached snapshot.
        if !claimed_now.is_empty() {
            st.loot.retain(|l| !claimed_now.contains(&l.de_ptr));
            st.drone_loot.retain(|_, de| !claimed_now.contains(de));
            for de in &claimed_now {
                st.loot_assigned.remove(de);
            }
        }
        (pickups, logs)
    };

    if pickups.is_empty() {
        return;
    }
    let world = *((base + RVA_WORLD_PTR_GLOBAL) as *const usize);
    if world < 0x10000 {
        return;
    }
    let res_begin = *((world + OFF_WORLD_RES_BEGIN) as *const usize);
    let res_end = *((world + OFF_WORLD_RES_END) as *const usize);
    if res_begin < 0x10000 || res_end <= res_begin {
        return;
    }
    let res_cnt = (res_end - res_begin) / CRAFT_RESOURCE_STRIDE;

    let change_res: ChangeResCountFn = std::mem::transmute(base + RVA_WORLD_CHANGE_RES_COUNT);
    let task_valid: TaskSetValidFn = std::mem::transmute(base + RVA_TASK_SET_VALID);
    let set_hide: DeSetHideTimerFn = std::mem::transmute(base + RVA_DE_SET_HIDE_TIMER);
    let mut emitted = logs;

    for (de_ptr, drone_ptr, res_id, lx, ly, is_tesla, near_lava, lname) in pickups {
        if de_ptr < 0x10000 || res_id < 0 || res_id as usize >= res_cnt {
            continue;
        }
        if *((de_ptr + OFF_DE_ACTIVE) as *const u8) == 0 {
            continue;
        }
        if *((de_ptr + OFF_DE_BUSY) as *const i32) != 0 {
            continue;
        }
        // Mark busy FIRST so no dwarf, imp, or second drone can double-collect.
        *((de_ptr + OFF_DE_BUSY) as *mut i32) = 3;
        task_valid((de_ptr + OFF_DE_TASK_ATTR) as *mut c_void, 0);
        change_res(world as *mut c_void, res_id, 1, 1, 0);
        set_hide(de_ptr as *mut c_void, 0.25, 0.0);
        if drone_ptr >= 0x10000 {
            trigger_drone_spark(base, drone_ptr, lx, ly, is_tesla);
        }
        let role = if is_tesla { "tesla" } else { "turret" };
        let tag = if near_lava { "/LAVA!" } else { "" };
        emitted.push(format!(
            "Loot rescue [{role}{tag}]: {lname} ({:.1},{:.1}) -> warehouse",
            lx / PX_PER_TILE,
            ly / PX_PER_TILE
        ));
    }
    for m in emitted {
        log_line(&m);
    }
}

unsafe fn world_dims(base: usize) -> Option<(*const c_void, i32, i32)> {
    if base == 0 {
        return None;
    }
    let world = *((base + RVA_WORLD_PTR_GLOBAL) as *const *const c_void);
    if world.is_null() {
        return None;
    }
    let w = *((world as usize + OFF_WORLD_WIDTH) as *const i32);
    let h = *((world as usize + OFF_WORLD_HEIGHT) as *const i32);
    if w > 0 && h > 0 && w < 4096 && h < 4096 {
        Some((world, w, h))
    } else {
        None
    }
}

unsafe fn is_tile_solid(base: usize, world: *const c_void, w: i32, h: i32, cx: i32, cy: i32) -> bool {
    if cx < 0 || cy < 0 || cx >= w || cy >= h {
        return true;
    }
    let probe: ProbeFrontExcludeTFn = std::mem::transmute(base + RVA_WORLD_PROBE_FRONT);
    let ignore: [i32; 2] = [-1, -1];
    probe(world, cx, cy, 1, 0, &ignore)
}

unsafe fn has_line_of_sight(base: usize, gx: f32, gy: f32, ex: f32, ey: f32) -> bool {
    let world = *((base + RVA_WORLD_PTR_GLOBAL) as *const *const c_void);
    if world.is_null() {
        return false;
    }
    let line_view: LineViewFn = std::mem::transmute(base + RVA_SEARCHER_LINE_VIEW);
    let sx = (gx / PX_PER_TILE).floor() as i32;
    let sy = (gy / PX_PER_TILE).floor() as i32;
    let dst = [(ex / PX_PER_TILE).floor() as i32, (ey / PX_PER_TILE).floor() as i32];
    line_view(world, sx, sy, &dst)
}

unsafe fn run_through_wall_defense(base: usize) {
    let (actions, logs) = {
        let Ok(mut guard) = STATE.try_lock() else { return };
        let Some(st) = guard.as_mut() else { return };
        if st.guards.is_empty() || st.enemies.is_empty() {
            return;
        }
        let radius_px = st.active_radius as f32 * PX_PER_TILE;
        let rally_pos = st.rally.as_ref().map(|r| (r.x, r.y));
        let prev_pos = st.rally_prev.as_ref().map(|r| (r.x, r.y));
        let home_pos = shelter_center_px(st.shelter_bbox);
        let guards = st.guards.clone();
        let mut actions: Vec<(usize, usize, usize, f32, f32, f32, bool)> = Vec::new();
        let mut logs: Vec<String> = Vec::new();
        let mut killed_any = false;
        for g in guards {
            let is_tesla = g.name == "flying_tesla_drone";
            // Orange turret prioritizes loot rescue over combat when loot is waiting.
            if !is_tesla && st.cfg.loot_enabled && st.drone_loot.contains_key(&g.ptr) {
                continue;
            }
            let in_rally = st.rally_squad.contains(&g.ptr);
            let in_sec = st.secondary_squad.contains(&g.ptr);
            let (ax, ay, ar) = if in_rally {
                match rally_pos {
                    Some((rx, ry)) => (rx, ry, st.cfg.rally_engage_radius_tiles * PX_PER_TILE),
                    None => (g.x, g.y, radius_px),
                }
            } else if in_sec {
                match prev_pos {
                    Some((rx, ry)) => (rx, ry, st.cfg.rally_engage_radius_tiles * PX_PER_TILE),
                    None => (g.x, g.y, radius_px),
                }
            } else {
                match home_pos {
                    Some((hx, hy)) => (hx, hy, radius_px),
                    None => (g.x, g.y, radius_px),
                }
            };
            if let Some((ec, ex, ey, ehp, ename)) = pick_smart_target(st, g.ptr, g.x, g.y, ax, ay, ar, true) {
                let dist_px = (ex - g.x).hypot(ey - g.y);
                let los = has_line_of_sight(base, g.x, g.y, ex, ey);
                let close_pocket = dist_px <= 2.4 * PX_PER_TILE;
                if !close_pocket && !can_attack_target(dist_px, los, radius_px, &st.cfg) {
                    continue;
                }
                let live_hp = read_creature_hp(base, ec).map(|(h, _)| h).unwrap_or(ehp);
                let newly_blocked = st.stall_bl.observe_hit(ec, live_hp);
                if newly_blocked {
                    clear_drone_target(st, g.ptr);
                    logs.push(format!(
                        "Stall blacklist: {ename} ({:.1},{:.1}) hp={live_hp:.1} unchanged after 3 hits -> skip 10s",
                        ex / PX_PER_TILE,
                        ey / PX_PER_TILE
                    ));
                    continue;
                }
                let mut should_hit = false;
                if let Some(en) = st.enemies.iter_mut().find(|e| e.ptr == ec) {
                    if en.hp > 0.0 {
                        en.hp = (en.hp - g.dmg).max(0.0);
                        if en.hp <= 0.0 {
                            killed_any = true;
                        }
                        should_hit = true;
                    }
                }
                if should_hit {
                    let drone_ptr = st.mob_to_drone.get(&g.ptr).copied().unwrap_or(0);
                    let is_tesla = g.name == "flying_tesla_drone";
                    actions.push((g.ptr, ec, drone_ptr, ex, ey, g.dmg, is_tesla));
                    if let Some(suppressed) = st.hit_log_limiter.allow(st.cfg.hit_log_enabled, st.cfg.hit_log_interval_sec) {
                        let dist_t = dist_px / PX_PER_TILE;
                        let sq = if in_rally { "new" } else if in_sec { "old" } else { "home" };
                        let kind = if los { "LOS" } else { "WALL" };
                        logs.push(format!(
                            "Attack [{sq}/{kind}]: {} ({:.1},{:.1}) -> {}:{:.1} ({:.1},{:.1}) d={dist_t:.1}t dmg={:.1} atk_r={:.1}t wall_r={:.1}t suppressed={suppressed}",
                            g.name,
                            g.x / PX_PER_TILE,
                            g.y / PX_PER_TILE,
                            ename,
                            (ehp - g.dmg).max(0.0),
                            ex / PX_PER_TILE,
                            ey / PX_PER_TILE,
                            g.dmg,
                            st.cfg.attack_range_tiles,
                            st.cfg.through_wall_radius_tiles
                        ));
                    }
                }
            }
        }
        // Trigger immediate loot snapshot on next frame when a kill happens (instant orange rescue!).
        if killed_any && st.cfg.loot_enabled {
            st.snap_timer = 99.0;
        }
        (actions, logs)
    };

    for (mob, ec, drone_ptr, ex, ey, dmg, is_tesla) in actions {
        if is_creature_still_live(base, ec) {
            if drone_ptr >= 0x10000 && is_creature_still_live(base, mob) {
                trigger_drone_spark(base, drone_ptr, ex, ey, is_tesla);
            }
            apply_enemy_damage(ec, dmg);
        }
    }
    for msg in logs {
        log_line(&msg);
    }
}

unsafe extern "thiscall" fn hook_drone_has_collect(this: *mut c_void) -> bool {
    if !this.is_null() {
        let key = this as usize;
        let is_ours = {
            if let Ok(guard) = STATE.try_lock() {
                guard.as_ref().map(|st| st.tracked.contains(&key)).unwrap_or(false)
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

unsafe extern "thiscall" fn hook_drone_get_enemy(this: *mut c_void) -> *mut c_void {
    if !this.is_null() {
        let sub_ptr = this as usize;
        let drone_ptr = sub_ptr.wrapping_sub(OFF_DRONE_GET_ENEMY_SUB);
        let is_ours = {
            if let Ok(guard) = STATE.try_lock() {
                guard.as_ref().map(|st| st.tracked.contains(&drone_ptr)).unwrap_or(false)
            } else {
                false
            }
        };
        if is_ours {
            let base = exe_base();
            let mob = *((drone_ptr + OFF_DRONE_OWNER_MOB) as *const usize);
            if base == 0 || mob < 0x10000 {
                return std::ptr::null_mut();
            }
            let c_tf = *((mob + OFF_CREATURE_TRANSFORM) as *const usize);
            let Some((gx, gy)) = get_creature_pos(mob, c_tf) else {
                return std::ptr::null_mut();
            };

            let picked = {
                let Ok(mut guard) = STATE.try_lock() else {
                    return std::ptr::null_mut();
                };
                let Some(st) = guard.as_mut() else {
                    return std::ptr::null_mut();
                };
                let radius_px = st.active_radius as f32 * PX_PER_TILE;
                let (ax, ay, ar) = if st.rally_squad.contains(&mob) {
                    match st.rally.as_ref().map(|r| (r.x, r.y)) {
                        Some((rx, ry)) => (rx, ry, st.cfg.rally_engage_radius_tiles * PX_PER_TILE),
                        None => (gx, gy, radius_px),
                    }
                } else if st.secondary_squad.contains(&mob) {
                    match st.rally_prev.as_ref().map(|r| (r.x, r.y)) {
                        Some((rx, ry)) => (rx, ry, st.cfg.rally_engage_radius_tiles * PX_PER_TILE),
                        None => (gx, gy, radius_px),
                    }
                } else {
                    match shelter_center_px(st.shelter_bbox) {
                        Some((hx, hy)) => (hx, hy, radius_px),
                        None => (gx, gy, radius_px),
                    }
                };
                let res = pick_smart_target(st, mob, gx, gy, ax, ay, ar, true);
                let log_msg = if st.lock_log_count < 16 {
                    res.as_ref().map(|(_, ex, ey, _, en)| {
                        st.lock_log_count += 1;
                        let gnm = read_creature_name(mob).unwrap_or_else(|| "drone".to_owned());
                        let dist_t = ((ex - gx).hypot(ey - gy)) / PX_PER_TILE;
                        format!(
                            "Smart lock: {gnm} ({gx:.0},{gy:.0}) -> {en} ({ex:.0},{ey:.0}) d={dist_t:.1}t r={} tier={}",
                            st.active_radius,
                            st.tier.label()
                        )
                    })
                } else {
                    None
                };
                (res.map(|r| r.0), log_msg)
            };

            if let Some(msg) = picked.1 {
                log_line(&msg);
            }
            if let Some(ec) = picked.0 {
                if is_creature_still_live(base, ec) {
                    return (ec + OFF_CREATURE_BATTLE_ENTITY) as *mut c_void;
                }
            }
            return std::ptr::null_mut();
        }
    }

    if let Some(orig) = ORIG_DRONE_GET_ENEMY {
        orig(this)
    } else {
        std::ptr::null_mut()
    }
}

unsafe extern "thiscall" fn hook_drone_update(this: *mut c_void, dt: f32) {
    let mut glide_goal: Option<(usize, usize, f32, f32, f32, f32)> = None;
    let mut transit_goal: Option<(usize, usize, f32, f32, f32, f32)> = None;
    if !this.is_null() {
        let key = this as usize;
        let (is_ours, radius, target_pos, lpos, rally_pos, home_pos, in_rally, is_tesla, shelter_top_px, transit) = {
            if let Ok(mut guard) = STATE.try_lock() {
                let st = guard.get_or_insert_with(default_state);
                let ours = if st.tracked.contains(&key) {
                    true
                } else if st.ignored.contains(&key) {
                    false
                } else {
                    let r = *((key + OFF_DRONE_ACTIVITY_RADIUS) as *const i32);
                    if r == SIG_RADIUS_TURRET || r == SIG_RADIUS_TESLA {
                        st.tracked.insert(key);
                        true
                    } else {
                        st.ignored.insert(key);
                        false
                    }
                };
                let (tpos, lpos, rpos, hpos, in_rally, is_tesla, tr) = if ours {
                    let mob = *((key + OFF_DRONE_OWNER_MOB) as *const usize);
                    if mob >= 0x10000 {
                        st.mob_to_drone.insert(mob, key);
                    }
                    let is_tesla = st
                        .guards
                        .iter()
                        .find(|g| g.ptr == mob)
                        .map(|g| g.name == "flying_tesla_drone")
                        .unwrap_or(false);
                    let in_rally = st.rally_squad.contains(&mob);
                    let in_sec = st.secondary_squad.contains(&mob);
                    let rpos = if in_sec {
                        st.rally_prev.as_ref().map(|r| (r.x, r.y))
                    } else {
                        st.rally.as_ref().map(|r| (r.x, r.y))
                    };
                    let hpos = shelter_center_px(st.shelter_bbox);
                    let (ax, ay, ar) = if in_rally || in_sec {
                        match rpos {
                            Some((rx, ry)) => (rx, ry, st.cfg.rally_engage_radius_tiles * PX_PER_TILE),
                            None => (0.0, 0.0, -1.0),
                        }
                    } else {
                        match hpos {
                            Some((hx, hy)) => (hx, hy, st.active_radius as f32 * PX_PER_TILE),
                            None => (0.0, 0.0, -1.0),
                        }
                    };
                    let chain_r = st.cfg.chain_aggro_radius_tiles * PX_PER_TILE;
                    let leash_r = ar.max(40.0 * PX_PER_TILE);
                    let cur_g = st.guards.iter().find(|g| g.ptr == mob).map(|g| (g.x, g.y));
                    let tp = st.drone_target.get(&mob).and_then(|&ec| {
                        if st.stall_bl.is_blocked(ec) {
                            return None;
                        }
                        st.enemies.iter().find(|e| e.ptr == ec && e.hp > 0.0).and_then(|e| {
                            if e.is_selected || ar < 0.0 {
                                Some((e.x, e.y))
                            } else if let Some((gx, gy)) = cur_g {
                                if in_chain_engage_zone(e.x, e.y, ax, ay, ar, gx, gy, chain_r, leash_r) {
                                    Some((e.x, e.y))
                                } else {
                                    None
                                }
                            } else if (e.x - ax).hypot(e.y - ay) <= ar {
                                Some((e.x, e.y))
                            } else {
                                None
                            }
                        })
                    });
                    let lp = if st.cfg.loot_enabled {
                        st.drone_loot
                            .get(&mob)
                            .and_then(|&de| st.loot.iter().find(|l| l.de_ptr == de))
                            .map(|l| (l.x, l.y))
                    } else {
                        None
                    };
                    let tr = st.portal_transit.get(&mob).copied();
                    (tp, lp, rpos, hpos, in_rally || in_sec, is_tesla, tr)
                } else {
                    (None, None, None, None, false, false, None)
                };
                let stop = st.shelter_bbox.map(|(_, y0, _, y1, _)| y0.min(y1) * PX_PER_TILE);
                (ours, st.active_radius, tpos, lpos, rpos, hpos, in_rally, is_tesla, stop, tr)
            } else {
                (false, 24, None, None, None, None, false, false, None, None)
            }
        };
        if is_ours {
            *((key + OFF_DRONE_ENERGY) as *mut f32) = 999_999.0;
            // Disable vanilla random left-right patrol so idle drones hover calmly instead of oscillating!
            *((key + OFF_DRONE_WEIGHT_PATROL) as *mut i32) = 0;
            *((key + OFF_DRONE_WEIGHT_DIG) as *mut i32) = 0;
            *((key + OFF_DRONE_WEIGHT_RETURN) as *mut i32) = 0;
            *((key + OFF_DRONE_WEIGHT_COLLECT) as *mut i32) = 0;
            *((key + OFF_DRONE_WEIGHT_REPAIR) as *mut i32) = 0;
            *((key + OFF_DRONE_WEIGHT_TREE) as *mut i32) = 0;
            *((key + OFF_DRONE_ACTIVITY_RADIUS) as *mut i32) = radius;
            *((key + OFF_DRONE_PATROL_MIN) as *mut i32) = 4;
            *((key + OFF_DRONE_PATROL_MAX) as *mut i32) = 10;

            let mob = *((key + OFF_DRONE_OWNER_MOB) as *const usize);
            if mob >= 0x10000 {
                *((mob + OFF_BASEMOB_RADIUS) as *mut i32) = radius;
                let kill_in_block = (mob + OFF_CREATURE_KILL_IN_BLOCK) as *mut u8;
                if *kill_in_block != 0 {
                    *kill_in_block = 0;
                    log_line("Cleared kill-in-block flag (mob+0x4DE: 1 -> 0) on drone.");
                }
                let tf = *((mob + OFF_CREATURE_TRANSFORM) as *const usize);
                if let Some(tr) = transit {
                    transit_goal = Some((mob, tf, tr.src_x, tr.src_y, tr.dst_x, tr.dst_y));
                    glide_goal = Some((mob, tf, tr.src_x, tr.src_y, PORTAL_GLIDE_SPEED, 0.15 * PX_PER_TILE));
                } else {
                    match choose_drone_task(is_tesla, target_pos.is_some(), lpos.is_some()) {
                        DroneTask::Loot => {
                            if let Some((lx, ly)) = lpos {
                                glide_goal = Some((mob, tf, lx, ly, LOOT_GLIDE_SPEED, 1.4 * PX_PER_TILE));
                            }
                        }
                        DroneTask::Combat => {
                            if let Some((tx, ty)) = target_pos {
                                glide_goal = Some((mob, tf, tx, ty, GLIDE_SPEED, 2.2 * PX_PER_TILE));
                            }
                        }
                        DroneTask::Idle => {
                            if in_rally {
                                if let Some((rx, ry)) = rally_pos {
                                    glide_goal = Some((mob, tf, rx, ry, GLIDE_SPEED, 2.8 * PX_PER_TILE));
                                }
                            } else if let Some((hx, hy)) = home_pos {
                                let cur = get_creature_pos(mob, tf);
                                let far_home = cur
                                    .map(|(gx, gy)| (gx - hx).hypot(gy - hy) > 8.0 * PX_PER_TILE)
                                    .unwrap_or(false);
                                if far_home {
                                    glide_goal = Some((mob, tf, hx, hy, GLIDE_SPEED, 3.0 * PX_PER_TILE));
                                } else if let Some(top_y) = shelter_top_px {
                                    let max_sky_y = top_y - 10.0 * PX_PER_TILE;
                                    if let Some((gx, gy)) = cur {
                                        if gy < max_sky_y {
                                            glide_goal = Some((mob, tf, gx, top_y - 6.0 * PX_PER_TILE, 80.0, 0.5 * PX_PER_TILE));
                                        } else {
                                            // Calm hover lock: prevent vanilla patrol tug-of-war left/right jitter.
                                            set_creature_target_cell(mob, gx, gy);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if let Some(orig) = ORIG_DRONE_UPDATE {
        orig(this, dt);
    }

    let clamped_dt = if dt.is_finite() && dt > 0.0 && dt < 0.08 { dt } else { 0.016 };
    if let Some((mob, tf, tx, ty, speed, stop_ring)) = glide_goal {
        if let Some((gx, gy)) = get_creature_pos(mob, tf) {
            let dist_goal = (tx - gx).hypot(ty - gy);
            if dist_goal < 400.0 * PX_PER_TILE {
                let base = exe_base();
                if let Some((world, mw, mh)) = world_dims(base) {
                    let is_solid = |cx: i32, cy: i32| is_tile_solid(base, world, mw, mh, cx, cy);
                    let cur_tx = (gx / PX_PER_TILE).floor() as i32;
                    let cur_ty = (gy / PX_PER_TILE).floor() as i32;

                    // If already inside a solid block, gently step to the nearest open air tile.
                    if is_solid(cur_tx, cur_ty) {
                        if let Some((ox, oy)) = find_nearest_open_tile(cur_tx, cur_ty, mw, mh, 3, &is_solid) {
                            let fx = (ox as f32 + 0.5) * PX_PER_TILE;
                            let fy = (oy as f32 + 0.5) * PX_PER_TILE;
                            set_creature_target_cell(mob, fx, fy);
                            set_creature_pos(mob, tf, fx, fy);
                        }
                    } else if dist_goal > stop_ring {
                        // Pick open-air waypoint: straight line if clear, otherwise cached corner-safe A*
                        // (climbs over stone mountains, exits shelter doorways, escapes pits without clipping).
                        let wp = if is_segment_clear_px(gx, gy, tx, ty, &is_solid) {
                            if let Ok(mut guard) = STATE.try_lock() {
                                if let Some(st) = guard.as_mut() {
                                    st.air_path_cache.reset(mob);
                                }
                            }
                            Some((tx, ty))
                        } else if let Ok(mut guard) = STATE.try_lock() {
                            guard.as_mut().and_then(|st| {
                                st.air_path_cache
                                    .next_waypoint_px(mob, gx, gy, tx, ty, clamped_dt, mw, mh, &is_solid)
                            })
                        } else {
                            None
                        };

                        if let Some((wx, wy)) = wp {
                            set_creature_target_cell(mob, wx, wy);
                            let dx = wx - gx;
                            let dy = wy - gy;
                            let wdist = dx.hypot(dy);
                            if wdist > 1.0 {
                                let step = (speed * clamped_dt).min(wdist);
                                let nx = (gx + dx / wdist * step).max(60.0);
                                let ny = (gy + dy / wdist * step).max(60.0);
                                let ntx = (nx / PX_PER_TILE).floor() as i32;
                                let nty = (ny / PX_PER_TILE).floor() as i32;
                                if !is_solid(ntx, nty) {
                                    set_creature_pos(mob, tf, nx, ny);
                                } else if !is_solid(cur_tx, (ny / PX_PER_TILE).floor() as i32) {
                                    set_creature_pos(mob, tf, gx, ny);
                                } else if !is_solid((nx / PX_PER_TILE).floor() as i32, cur_ty) {
                                    set_creature_pos(mob, tf, nx, gy);
                                }
                            }
                        } else {
                            // Totally sealed (no open path): hover calmly right here instead of
                            // feeding unreachable coordinates that make native flying AI oscillate!
                            set_creature_target_cell(mob, gx, gy);
                        }
                    } else {
                        set_creature_target_cell(mob, gx, gy);
                    }
                } else if dist_goal > stop_ring {
                    set_creature_target_cell(mob, tx, ty);
                }
            }
        }
    }

    if let Some((mob, tf, sx, sy, dx, dy)) = transit_goal {
        if let Some((gx, gy)) = get_creature_pos(mob, tf) {
            let dist_src = (sx - gx).hypot(sy - gy);
            let arrived = dist_src <= PORTAL_ARRIVE_PX;
            let near_portal = dist_src <= PORTAL_ENTER_RADIUS_PX;
            let stuck_warp = !arrived && near_portal && {
                if let Ok(mut guard) = STATE.try_lock() {
                    guard
                        .as_mut()
                        .map(|st| st.stuck_tracker.update(mob, gx, gy, clamped_dt, STUCK_PORTAL_SEC))
                        .unwrap_or(false)
                } else {
                    false
                }
            };
            // If far from entrance portal and A* found no open path, drop transit so drone stops stalling.
            if !arrived && !near_portal {
                let mut drop_unreachable = false;
                if let Ok(mut guard) = STATE.try_lock() {
                    if let Some(st) = guard.as_mut() {
                        if st.air_path_cache.is_unreachable(mob) {
                            st.portal_transit.remove(&mob);
                            st.stuck_tracker.reset(mob);
                            drop_unreachable = true;
                        }
                    }
                }
                if drop_unreachable {
                    log_line(&format!(
                        "Portal cancel (unreachable): drone ({:.1},{:.1}) cannot reach portal ({:.1},{:.1})",
                        gx / PX_PER_TILE,
                        gy / PX_PER_TILE,
                        sx / PX_PER_TILE,
                        sy / PX_PER_TILE
                    ));
                }
            }
            if arrived || stuck_warp {
                let ox = (((mob as i32 / 4) % 5) - 2) as f32 * 40.0;
                let ex = (dx + ox).max(60.0);
                let ey = (dy - 40.0).max(60.0);
                set_creature_pos(mob, tf, ex, ey);
                set_creature_target_cell(mob, dx, dy);
                if let Ok(mut guard) = STATE.try_lock() {
                    if let Some(st) = guard.as_mut() {
                        let cd = st.cfg.portal_cooldown_sec;
                        st.portal_transit.remove(&mob);
                        st.portal_cooldown.insert(mob, cd);
                        st.stuck_tracker.reset(mob);
                        st.air_path_cache.reset(mob);
                    }
                }
                let reason = if arrived { "Portal exit" } else { "Portal exit (unstuck)" };
                log_line(&format!(
                    "{reason}: drone emerged at ({ex:.0},{ey:.0}) from portal ({dx:.0},{dy:.0})"
                ));
            }
        }
    } else if let Some((mob, tf, tx, ty, _, _)) = glide_goal {
        if let Some((gx, gy)) = get_creature_pos(mob, tf) {
            let dist = (tx - gx).hypot(ty - gy);
            if dist > 4.0 * PX_PER_TILE {
                let base = exe_base();
                if base == 0 || has_line_of_sight(base, gx, gy, tx, ty) {
                    return;
                }
                let (escaped, should_log) = {
                    if let Ok(mut guard) = STATE.try_lock() {
                        if let Some(st) = guard.as_mut() {
                            if st.air_path_cache.is_unreachable(mob) {
                                st.stuck_tracker.reset(mob);
                                (false, false)
                            } else {
                                let esc = st.stuck_tracker.update(mob, gx, gy, clamped_dt, STUCK_PIT_SEC);
                                let lg = esc && st.hit_log_limiter.allow(st.cfg.hit_log_enabled, 5.0).is_some();
                                (esc, lg)
                            }
                        } else {
                            (false, false)
                        }
                    } else {
                        (false, false)
                    }
                };
                if escaped {
                    let base = exe_base();
                    let cur_tx = (gx / PX_PER_TILE).floor() as i32;
                    let cur_ty = (gy / PX_PER_TILE).floor() as i32;
                    if let Some((world, mw, mh)) = world_dims(base) {
                        let is_solid = |cx: i32, cy: i32| is_tile_solid(base, world, mw, mh, cx, cy);
                        let hdir = if tx >= gx { 1 } else { -1 };
                        let candidates = [
                            (cur_tx + hdir, (cur_ty - 1).max(1)),
                            (cur_tx, (cur_ty - 2).max(1)),
                            (cur_tx + hdir, (cur_ty - 2).max(1)),
                            (cur_tx, (cur_ty - 1).max(1)),
                            (cur_tx + hdir, cur_ty),
                            (cur_tx - hdir, (cur_ty - 1).max(1)),
                            (cur_tx + hdir * 2, cur_ty),
                            (cur_tx - hdir, cur_ty),
                        ];
                        if let Some(&(ox, oy)) = candidates.iter().find(|&&(cx, cy)| cx >= 0 && cy >= 0 && cx < mw && cy < mh && !is_solid(cx, cy)) {
                            let nx = (ox as f32 + 0.5) * PX_PER_TILE;
                            let ny = (oy as f32 + 0.5) * PX_PER_TILE;
                            set_creature_pos(mob, tf, nx, ny);
                            if let Ok(mut guard) = STATE.try_lock() {
                                if let Some(st) = guard.as_mut() {
                                    st.air_path_cache.reset(mob);
                                }
                            }
                            if should_log {
                                log_line(&format!(
                                    "Pit escape (open-air): drone hopped ({:.1},{:.1}) -> ({:.1},{:.1})",
                                    gx / PX_PER_TILE,
                                    gy / PX_PER_TILE,
                                    nx / PX_PER_TILE,
                                    ny / PX_PER_TILE
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
}

unsafe extern "thiscall" fn hook_monsters_update(this: *mut c_void, dt: f32) {
    if let Some(orig) = ORIG_MONSTERS_UPDATE {
        orig(this, dt);
    }
    let base = exe_base();
    if base == 0 {
        return;
    }
    let clamped_dt = if dt.is_finite() && dt > 0.0 && dt < 0.25 { dt } else { 0.016 };

    // F9 whole-map instant-clear hotkey
    let f9 = (GetAsyncKeyState(0x78) as u16 & 0x8000) != 0;
    if f9 && !F9_HELD.swap(true, Ordering::SeqCst) {
        let killed = clear_flying_guards(base, None);
        log_line(&format!("F9 hotkey pressed -> cleared {killed} flying guard(s)."));
    } else if !f9 {
        F9_HELD.store(false, Ordering::SeqCst);
    }

    // F10 rally/recall hotkey (uses live world mouse position)
    let f10 = (GetAsyncKeyState(0x79) as u16 & 0x8000) != 0;
    if f10 && !F10_HELD.swap(true, Ordering::SeqCst) {
        let mpos = read_world_mouse_px(base);
        let warp_info = {
            if let Ok(mut guard) = STATE.try_lock() {
                let st = guard.get_or_insert_with(default_state);
                if let Some((mx, my)) = mpos {
                    let near_cur = st
                        .rally
                        .as_ref()
                        .map(|r| (r.x - mx).hypot(r.y - my) < 12.0 * PX_PER_TILE)
                        .unwrap_or(false);
                    let in_home = st
                        .shelter_bbox
                        .map(|(x0, y0, x1, y1, _)| {
                            mx >= (x0 - 6.0) * PX_PER_TILE
                                && mx <= (x1 + 6.0) * PX_PER_TILE
                                && my >= (y0 - 6.0) * PX_PER_TILE
                                && my <= (y1 + 6.0) * PX_PER_TILE
                        })
                        .unwrap_or(false);
                    if (st.rally.is_some() || st.rally_prev.is_some()) && (near_cur || in_home) {
                        log_line("F10 hotkey -> RECALL all squads home via portal.");
                        st.rally = None;
                        st.rally_prev = None;
                    } else {
                        set_rally_point(st, mx, my, true, "F10");
                    }
                    let (tr, th) = rebalance_squads(st, true);
                    assign_portal_transits(base, st);
                    Some((st.rally.as_ref().map(|r| (r.x, r.y)), tr, th, shelter_center_px(st.shelter_bbox)))
                } else {
                    None
                }
            } else {
                None
            }
        };
        // No direct cross-map teleport: drones either enter a real cost-planned portal via
        // `assign_portal_transits` or smoothly glide over terrain via corner-safe 8-dir A*.
        let _ = warp_info;
    } else if !f10 {
        F10_HELD.store(false, Ordering::SeqCst);
    }

    let (frames, do_attack, cfg_msg, tier_msg, perf_msg, warp_data) = {
        let Ok(mut guard) = STATE.try_lock() else { return };
        let st = guard.get_or_insert_with(default_state);
        st.mm_frames = st.mm_frames.saturating_add(1);
        st.dispatch_hyst.tick(clamped_dt);
        st.hit_log_limiter.tick(clamped_dt);
        st.stall_bl.tick(clamped_dt);

        st.cfg_check_timer += clamped_dt;
        let cfg_msg = if st.cfg_check_timer >= CFG_RELOAD_INTERVAL_SEC {
            st.cfg_check_timer = 0.0;
            maybe_reload_cfg(st, false)
        } else {
            None
        };

        if !st.portal_cooldown.is_empty() {
            st.portal_cooldown.retain(|_, v| {
                *v -= clamped_dt;
                *v > 0.0
            });
        }

        st.ema_dt = st.ema_dt * 0.96 + clamped_dt * 0.04;
        let fps = if st.ema_dt > 0.001 { 1.0 / st.ema_dt } else { 60.0 };
        let old_tier = st.tier;
        if fps < 20.0 {
            st.tier = PerfTier::Low;
            st.good_fps_sec = 0.0;
        } else if fps < 35.0 {
            if st.tier == PerfTier::High {
                st.tier = PerfTier::Mid;
            }
            st.good_fps_sec = 0.0;
        } else if fps >= 45.0 {
            st.good_fps_sec += clamped_dt;
            if st.tier != PerfTier::High && st.good_fps_sec >= 3.0 {
                st.tier = PerfTier::High;
                st.good_fps_sec = 0.0;
            }
        }
        let tier_msg = if st.tier != old_tier {
            Some(format!(
                "PerfGovernor tier {} -> {} (fps={fps:.1}, scan={}us, interval={:.2}s, cap={}t)",
                old_tier.label(),
                st.tier.label(),
                st.last_scan_us,
                st.tier.snapshot_interval(),
                st.tier.radius_cap_tiles()
            ))
        } else {
            None
        };

        st.snap_timer += clamped_dt;
        let warp_data = if st.snap_timer >= st.tier.snapshot_interval() {
            let elapsed = st.snap_timer;
            st.snap_timer = 0.0;
            let (rp, tr, th) = refresh_snapshot(base, st, elapsed);
            Some((rp, tr, th, shelter_center_px(st.shelter_bbox)))
        } else {
            None
        };

        st.attack_timer += clamped_dt;
        let atk = if st.attack_timer >= st.cfg.attack_cooldown_sec {
            st.attack_timer = 0.0;
            true
        } else {
            false
        };

        st.perf_log_timer += clamped_dt;
        let perf_msg = if st.perf_log_timer >= 15.0 && !st.guards.is_empty() {
            st.perf_log_timer = 0.0;
            let rtag = st
                .rally
                .as_ref()
                .map(|r| {
                    if let Some(ref p) = st.rally_prev {
                        format!(
                            "new={}:{:.0},{:.0}(sq={}) old={}:{:.0},{:.0}(sq={})",
                            r.source, r.x, r.y, st.rally_squad.len(),
                            p.source, p.x, p.y, st.secondary_squad.len()
                        )
                    } else {
                        format!("{}({:.0},{:.0},sq={})", r.source, r.x, r.y, st.rally_squad.len())
                    }
                })
                .unwrap_or_else(|| "home".to_owned());
            Some(format!(
                "Perf: fps={fps:.1} tier={} scan={}us guards={} enemies={} shelter={} radius={} mode={rtag}",
                st.tier.label(),
                st.last_scan_us,
                st.guards.len(),
                st.enemies.len(),
                st.enemies.iter().filter(|e| e.in_shelter).count(),
                st.active_radius
            ))
        } else {
            None
        };

        (st.mm_frames, atk, cfg_msg, tier_msg, perf_msg, warp_data)
    };

    if let Some(msg) = cfg_msg {
        log_line(&msg);
    }

    let did_snap = warp_data.is_some();
    let _ = warp_data;
    if let Some(msg) = tier_msg {
        log_line(&msg);
    }
    if let Some(msg) = perf_msg {
        log_line(&msg);
    }
    if frames >= 25 && !CACHE_DONE.load(Ordering::Relaxed) {
        cache_dismiss_res_id(base);
    }
    if did_snap {
        run_loot_rescue(base);
    }
    if do_attack {
        run_through_wall_defense(base);
    }
}

unsafe extern "thiscall" fn hook_game_cast_magic(
    this: *mut c_void,
    pos_ptr: *const u8,
    res_ptr: *const c_void,
) -> u32 {
    let base = exe_base();
    let mut is_dismiss = false;
    let mut rally_req: Option<(&'static str, f32, f32)> = None;
    let mut target_px: Option<(f32, f32)> = None;

    if !pos_ptr.is_null() {
        let ix = *(pos_ptr as *const i32);
        let iy = *((pos_ptr as usize + 4) as *const i32);
        if (0..=1000).contains(&ix) && (0..=1000).contains(&iy) {
            target_px = Some((ix as f32 * PX_PER_TILE + 30.0, iy as f32 * PX_PER_TILE + 30.0));
        }
    }

    if !res_ptr.is_null() {
        let rp = res_ptr as usize;
        let res_id = *((rp + OFF_RES_ID) as *const i32);
        let res_name = read_msvc_string(rp + OFF_RES_NAME_SSO);
        let cached = DISMISS_RES_ID.load(Ordering::Relaxed);
        if (cached >= 0 && res_id == cached) || res_name.as_deref() == Some("flight_dismiss") {
            is_dismiss = true;
            log_line(&format!(
                "CastMagic MATCH flight_dismiss: res_id={res_id} name={res_name:?} target_px={target_px:?}"
            ));
        } else if let (Some(ref nm), Some((tx, ty))) = (&res_name, target_px) {
            let low = nm.to_ascii_lowercase();
            if low.contains("horn") {
                rally_req = Some(("horn", tx, ty));
            } else if low.contains("portal") {
                rally_req = Some(("portal", tx, ty));
            }
        }
    }

    let ret = if let Some(orig) = ORIG_GAME_CAST_MAGIC {
        orig(this, pos_ptr, res_ptr)
    } else {
        0
    };

    if is_dismiss && base != 0 {
        let center = target_px.map(|(x, y)| (x, y, DISMISS_RADIUS_TILES * PX_PER_TILE));
        let killed = clear_flying_guards(base, center);
        log_line(&format!(
            "Dismiss spell cleared {killed} flying guard(s) within {DISMISS_RADIUS_TILES:.0} tiles."
        ));
    } else if let Some((src, tx, ty)) = rally_req {
        let warp_info = {
            if let Ok(mut guard) = STATE.try_lock() {
                let st = guard.get_or_insert_with(default_state);
                let far = shelter_center_px(st.shelter_bbox)
                    .map(|(sx, sy)| (tx - sx).hypot(ty - sy) >= RALLY_OUTSIDE_MIN_PX)
                    .unwrap_or(true);
                if src == "horn" || far {
                    set_rally_point(st, tx, ty, true, src);
                    if src == "portal" && base != 0 {
                        st.portals = scan_portals(base);
                    }
                    let (tr, th) = rebalance_squads(st, true);
                    assign_portal_transits(base, st);
                    Some((tr, th, shelter_center_px(st.shelter_bbox)))
                } else {
                    None
                }
            } else {
                None
            }
        };
        let _ = warp_info;
    }
    ret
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

        for (name, rva, detour, slot) in [
            (
                "MonstersManager::Update",
                RVA_MONSTERS_UPDATE,
                hook_monsters_update as *mut c_void,
                &raw mut ORIG_MONSTERS_UPDATE as *mut *mut c_void,
            ),
            (
                "AlienDroneLogic::Update",
                RVA_ALIEN_DRONE_UPDATE,
                hook_drone_update as *mut c_void,
                &raw mut ORIG_DRONE_UPDATE as *mut *mut c_void,
            ),
            (
                "AlienDroneLogic::GetEnemy",
                RVA_ALIEN_DRONE_GET_ENEMY,
                hook_drone_get_enemy as *mut c_void,
                &raw mut ORIG_DRONE_GET_ENEMY as *mut *mut c_void,
            ),
            (
                "AlienDroneLogic::HasResourceForCollect",
                RVA_DRONE_HAS_COLLECT,
                hook_drone_has_collect as *mut c_void,
                &raw mut ORIG_DRONE_HAS_COLLECT as *mut *mut c_void,
            ),
            (
                "Game::CastMagic",
                RVA_GAME_CAST_MAGIC,
                hook_game_cast_magic as *mut c_void,
                &raw mut ORIG_GAME_CAST_MAGIC as *mut *mut c_void,
            ),
        ] {
            let mut orig: *mut c_void = std::ptr::null_mut();
            let s1 = MH_CreateHook((base + rva) as *mut c_void, detour, &mut orig);
            if s1 == MH_STATUS::MH_OK {
                *slot = orig;
                let s2 = MH_EnableHook((base + rva) as *mut c_void);
                if s2 != MH_STATUS::MH_OK {
                    log_line(&format!("MH_EnableHook({name}) failed: {s2:?}"));
                }
            } else {
                log_line(&format!("MH_CreateHook({name}) failed: {s1:?}"));
            }
        }

        if let Ok(mut guard) = STATE.try_lock() {
            let st = guard.get_or_insert_with(default_state);
            if let Some(msg) = maybe_reload_cfg(st, true) {
                log_line(&msg);
            }
        }
        log_line(&format!(
            "Flight Tech v0.710 installed (base=0x{base:08X}, blue drones collect loot after local clear instead of global selected block)."
        ));
    }
}

#[no_mangle]
pub unsafe extern "C" fn luaopen_flight_tech(_l: *mut c_void) -> c_int {
    log_line("luaopen_flight_tech called (Flight Tech v0.710).");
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
