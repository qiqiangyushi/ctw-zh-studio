//! Standalone shelter-coverage helper DLL for **Flight Tech (`飞行科技`)**.
//!
//! - Zero D3D11 / ImGui / WndProc hooks — safe alongside any other mod.
//! - Pins its own module handle (`GET_MODULE_HANDLE_EX_FLAG_PIN`) so exit never crashes.
//! - Leaves both Flight Tech drones (`flying_turret_drone` orange heavy, `flying_tesla_drone` green)
//!   flying naturally via vanilla `AlienDroneLogic` where placed — no forced teleporting!
//! - Expands their `activity_radius` to cover the player's exact built shelter green box (+6 tiles),
//!   keeps battery infinite, blocks item pickup (`HasResourceForCollect = false`), and fires
//!   through-wall attacks (`IEnemyBase::OnAttack`) at living hostile monsters inside the shelter zone.
//! - Intercepts `Game::CastMagic` using exact `CraftResource->m_name` (`+0x5C`, verified from
//!   `CraftResource::GetName` 0x0035BA00) so **叉号 (`flight_dismiss`)** cleanly removes all Flight
//!   Tech guards within 14 tiles of the cursor (plus `F9` whole-map clear hotkey).

use std::collections::HashSet;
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
const RVA_WORLD_PTR_GLOBAL: usize = 0x00EB_2650;     // WorldInstance::m_world (World*)
const RVA_WORLD_GET_RES_PTR: usize = 0x0089_9930;     // CraftResource* __thiscall(World*, i32 res_id)
const RVA_AI_MANAGER_PTR_GLOBAL: usize = 0x00E9_054C; // AIManager*
const RVA_MONSTERS_PTR_GLOBAL: usize = 0x00E9_0D18;   // MonstersManager*
const RVA_MONSTERS_UPDATE: usize = 0x005D_EFD0;       // void __thiscall(MonstersManager*, f32 dt)
const RVA_ALIEN_DRONE_UPDATE: usize = 0x0026_30F0;    // void __thiscall(AlienDroneLogic*, f32 dt)
const RVA_DRONE_HAS_COLLECT: usize = 0x0026_8290;     // bool __thiscall(AlienDroneLogic*)
const RVA_GAME_CAST_MAGIC: usize = 0x0044_0050;       // void __thiscall(Game*, const vec2*, CraftResource*)
const RVA_TRANSFORM_GET_POS: usize = 0x007C_9770;     // const [f32;2]* __thiscall(Transform*)
const RVA_IENEMY_CHECK_ID: usize = 0x003E_9730;       // bool __thiscall(IEnemyBase*, u32 id)
const RVA_BATTLE_GET_HEALT: usize = 0x0027_1DF0;      // f32 __thiscall(IEnemyBase*)
const RVA_BATTLE_GET_HEALT_MAX: usize = 0x0027_1E00;  // f32 __thiscall(IEnemyBase*)
const RVA_CREATURE_KILL: usize = 0x0036_9E20;         // void __thiscall(Creature*)
const OFF_IENEMY_VTABLE_ON_ATTACK: usize = 0x58;      // void __thiscall(IEnemyBase*, attacker, f32 dmg, u32 flags)

const OFF_WORLD_RES_BEGIN: usize = 0x1C;
const OFF_WORLD_RES_END: usize = 0x20;
const CRAFT_RESOURCE_STRIDE: usize = 0x298;
const OFF_RES_ID: usize = 0x50;                       // i32 m_id (verified at 0x451F18)
const OFF_RES_NAME_SSO: usize = 0x5C;                 // std::string m_name (verified at CraftResource::GetName 0x35BA00)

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
const OFF_CREATURE_TRANSFORM: usize = 0x74;           // Transform* (verified at AI::SetPositionCell 0x222405)
const OFF_CREATURE_NAME_SSO: usize = 0x158;           // verified via Battle::GetName (c+0x568-0x410)
const OFF_CREATURE_BATTLE_ENTITY: usize = 0x568;

const OFF_DRONE_ENERGY: usize = 0x15C;                // f32 energy
const OFF_DRONE_ACTIVITY_RADIUS: usize = 0x170;       // i32 activity_radius
const OFF_DRONE_WEIGHT_PATROL: usize = 0x174;
const OFF_DRONE_WEIGHT_DIG: usize = 0x178;
const OFF_DRONE_WEIGHT_RETURN: usize = 0x17C;
const OFF_DRONE_WEIGHT_COLLECT: usize = 0x180;
const OFF_DRONE_WEIGHT_REPAIR: usize = 0x184;
const OFF_DRONE_WEIGHT_TREE: usize = 0x188;
const OFF_DRONE_PATROL_MIN: usize = 0x190;
const OFF_DRONE_PATROL_MAX: usize = 0x194;

const ID_CREATURE: u32 = 0x0400;
const ID_DWARF_ALLY: u32 = 0x0040;
const SIG_RADIUS_TURRET: i32 = 30;
const SIG_RADIUS_TESLA: i32 = 32;
const OUTER_PAD_TILES: f32 = 6.0;
const PX_PER_TILE: f32 = 60.0;
const ATTACK_COOLDOWN_SEC: f32 = 0.6;
const DMG_TURRET: f32 = 10.0;
const DMG_TESLA: f32 = 8.0;
const DISMISS_RADIUS_TILES: f32 = 14.0;

type WorldGetResPtrFn = unsafe extern "thiscall" fn(*const c_void, i32) -> *const c_void;
type MonstersUpdateFn = unsafe extern "thiscall" fn(*mut c_void, f32);
type DroneUpdateFn = unsafe extern "thiscall" fn(*mut c_void, f32);
type DroneHasCollectFn = unsafe extern "thiscall" fn(*mut c_void) -> bool;
type GameCastMagicFn = unsafe extern "thiscall" fn(*mut c_void, *const u8, *const c_void) -> u32;
type TransformGetPosFn = unsafe extern "thiscall" fn(*const c_void) -> *const [f32; 2];
type GetHealtFn = unsafe extern "thiscall" fn(*const c_void) -> f32;
type OnAttackFn = unsafe extern "thiscall" fn(*mut c_void, *const c_void, f32, u32);
type CheckIdFn = unsafe extern "thiscall" fn(*const c_void, u32) -> bool;
type CreatureKillFn = unsafe extern "thiscall" fn(*mut c_void);

static EXE_BASE: AtomicUsize = AtomicUsize::new(0);
static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
static CACHE_DONE: AtomicBool = AtomicBool::new(false);
static F9_HELD: AtomicBool = AtomicBool::new(false);
static DISMISS_RES_ID: AtomicI32 = AtomicI32::new(-1);

static mut ORIG_MONSTERS_UPDATE: Option<MonstersUpdateFn> = None;
static mut ORIG_DRONE_UPDATE: Option<DroneUpdateFn> = None;
static mut ORIG_DRONE_HAS_COLLECT: Option<DroneHasCollectFn> = None;
static mut ORIG_GAME_CAST_MAGIC: Option<GameCastMagicFn> = None;

struct State {
    tracked: HashSet<usize>,
    ignored: HashSet<usize>,
    attack_timer: f32,
    hit_log_count: u32,
    mm_frames: u32,
    last_logged_bbox: Option<(i32, i32, i32, i32, i32)>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static LOG_LOCK: Mutex<()> = Mutex::new(());

fn default_state() -> State {
    State {
        tracked: HashSet::new(),
        ignored: HashSet::new(),
        attack_timer: 0.0,
        hit_log_count: 0,
        mm_frames: 0,
        last_logged_bbox: None,
    }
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
        "sheep" | "yak" | "duck" | "toad" | "fish_red" | "fish_china" | "ball_fish" | "elven_mage"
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

unsafe fn creature_has_id(creature: usize, id: u32) -> bool {
    let base = exe_base();
    if base == 0 || creature < 0x10000 {
        return false;
    }
    let f: CheckIdFn = std::mem::transmute(base + RVA_IENEMY_CHECK_ID);
    f((creature + OFF_CREATURE_BATTLE_ENTITY) as *const c_void, id)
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
    on_attack(ie, std::ptr::null(), -dmg.abs(), 0x80);
}

unsafe fn is_worker_ptr(c: usize, wb: usize, wc: usize) -> bool {
    for j in 0..wc {
        if *((wb + j * 4) as *const usize) == c {
            return true;
        }
    }
    false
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
    if killed > 0 && center.is_none() {
        if let Ok(mut guard) = STATE.try_lock() {
            if let Some(st) = guard.as_mut() {
                st.tracked.clear();
            }
        }
    }
    killed
}

/// Fires through-wall attacks from every live Flight Tech drone at the nearest hostile monster
/// inside the player's built shelter green box (+6 tiles padding).
unsafe fn run_through_wall_defense(base: usize) {
    let Some((x0, y0, x1, y1, _n)) = read_shelter_bbox() else { return };
    let bx0 = (x0.min(x1) - OUTER_PAD_TILES) * PX_PER_TILE;
    let bx1 = (x0.max(x1) + OUTER_PAD_TILES) * PX_PER_TILE;
    let by0 = (y0.min(y1) - OUTER_PAD_TILES) * PX_PER_TILE;
    let by1 = (y0.max(y1) + OUTER_PAD_TILES) * PX_PER_TILE;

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

    let mut guards: Vec<(f32, f32, f32, &'static str)> = Vec::new();
    let mut enemies: Vec<(usize, f32, f32, f32, String)> = Vec::new();

    for i in 0..ccnt {
        let c = *((cb + i * 4) as *const usize);
        if c < 0x10000 || is_worker_ptr(c, wb, wc) {
            continue;
        }
        let c_tf = *((c + OFF_CREATURE_TRANSFORM) as *const usize);
        let Some((cx, cy)) = get_transform_pos(c_tf) else { continue };
        let cname = read_creature_name(c);

        if let Some(ref nm) = cname {
            if nm == "flying_turret_drone" {
                guards.push((cx, cy, DMG_TURRET, "flying_turret_drone"));
                continue;
            }
            if nm == "flying_tesla_drone" {
                guards.push((cx, cy, DMG_TESLA, "flying_tesla_drone"));
                continue;
            }
            if is_peaceful_name(nm) {
                continue;
            }
        }
        if creature_has_id(c, ID_CREATURE) || creature_has_id(c, ID_DWARF_ALLY) {
            continue;
        }
        // Only engage living enemies inside the shelter green box (+6 tiles)
        if cx < bx0 || cx > bx1 || cy < by0 || cy > by1 {
            continue;
        }
        let Some((hp, _mx)) = read_creature_hp(base, c) else { continue };
        if hp <= 0.0 {
            continue;
        }
        enemies.push((c, cx, cy, hp, cname.unwrap_or_else(|| "enemy".to_owned())));
    }

    if guards.is_empty() || enemies.is_empty() {
        return;
    }

    for (gx, gy, dmg, gname) in guards {
        let mut best: Option<(usize, f32, f32, String)> = None;
        let mut best_d2 = f32::MAX;
        for (ec, ex, ey, ehp, ename) in &enemies {
            let d2 = (ex - gx) * (ex - gx) + (ey - gy) * (ey - gy);
            if d2 < best_d2 {
                best_d2 = d2;
                best = Some((*ec, *ex, *ey, format!("{ename}:{:.1}", (*ehp - dmg).max(0.0))));
            }
        }
        if let Some((ec, ex, ey, tag)) = best {
            apply_enemy_damage(ec, dmg);
            let should_log = {
                if let Ok(mut guard) = STATE.try_lock() {
                    if let Some(st) = guard.as_mut() {
                        if st.hit_log_count < 15 {
                            st.hit_log_count += 1;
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
                    "Through-wall hit: {gname} at ({gx:.0},{gy:.0}) -> {tag} at ({ex:.0},{ey:.0}) dmg={dmg:.1}"
                ));
            }
        }
    }
}

/// Blocks our Flight Tech drones from ever picking up ground resources.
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

/// Leaves vanilla flight/hovering untouched — only expands detection radius to cover the
/// shelter green box (+6 tiles), keeps battery infinite, and disables non-combat chores.
unsafe extern "thiscall" fn hook_drone_update(this: *mut c_void, dt: f32) {
    if !this.is_null() {
        let key = this as usize;
        let is_ours = {
            if let Ok(mut guard) = STATE.try_lock() {
                let st = guard.get_or_insert_with(default_state);
                if st.tracked.contains(&key) {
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
                }
            } else {
                false
            }
        };
        if is_ours {
            *((key + OFF_DRONE_ENERGY) as *mut f32) = 999_999.0;
            *((key + OFF_DRONE_WEIGHT_PATROL) as *mut i32) = 100;
            *((key + OFF_DRONE_WEIGHT_DIG) as *mut i32) = 0;
            *((key + OFF_DRONE_WEIGHT_RETURN) as *mut i32) = 0;
            *((key + OFF_DRONE_WEIGHT_COLLECT) as *mut i32) = 0;
            *((key + OFF_DRONE_WEIGHT_REPAIR) as *mut i32) = 0;
            *((key + OFF_DRONE_WEIGHT_TREE) as *mut i32) = 0;

            if let Some((x0, y0, x1, y1, rooms)) = read_shelter_bbox() {
                let half_span = ((x1 - x0).abs().max((y1 - y0).abs()) * 0.5).ceil() as i32;
                let radius = (half_span + OUTER_PAD_TILES as i32).clamp(18, 96);
                *((key + OFF_DRONE_ACTIVITY_RADIUS) as *mut i32) = radius;
                *((key + OFF_DRONE_PATROL_MIN) as *mut i32) = 4;
                *((key + OFF_DRONE_PATROL_MAX) as *mut i32) = 10;

                if let Ok(mut guard) = STATE.try_lock() {
                    if let Some(st) = guard.as_mut() {
                        let sig = (x0 as i32, y0 as i32, x1 as i32, y1 as i32, radius);
                        if st.last_logged_bbox != Some(sig) {
                            st.last_logged_bbox = Some(sig);
                            log_line(&format!(
                                "Shelter ({rooms} rooms): X[{x0:.0}..{x1:.0}] Y[{y0:.0}..{y1:.0}] -> activity_radius={radius}, through-wall pad=+{OUTER_PAD_TILES:.0} tiles"
                            ));
                        }
                    }
                }
            }
        }
    }

    if let Some(orig) = ORIG_DRONE_UPDATE {
        orig(this, dt);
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
    let down = (GetAsyncKeyState(0x78) as u16 & 0x8000) != 0;
    if down && !F9_HELD.swap(true, Ordering::SeqCst) {
        let killed = clear_flying_guards(base, None);
        log_line(&format!("F9 hotkey pressed -> cleared {killed} flying guard(s)."));
    } else if !down {
        F9_HELD.store(false, Ordering::SeqCst);
    }

    let (frames, do_attack) = {
        let Ok(mut guard) = STATE.try_lock() else { return };
        let st = guard.get_or_insert_with(default_state);
        st.mm_frames = st.mm_frames.saturating_add(1);
        st.attack_timer += clamped_dt;
        let atk = if st.attack_timer >= ATTACK_COOLDOWN_SEC {
            st.attack_timer = 0.0;
            true
        } else {
            false
        };
        (st.mm_frames, atk)
    };

    if frames >= 25 && !CACHE_DONE.load(Ordering::Relaxed) {
        cache_dismiss_res_id(base);
    }
    if do_attack {
        run_through_wall_defense(base);
    }
}

/// Intercepts `Game::CastMagic` using exact `CraftResource->m_name` at `+0x5C`
/// so **叉号 (`flight_dismiss`)** clears all guards within 14 tiles of the cursor.
unsafe extern "thiscall" fn hook_game_cast_magic(
    this: *mut c_void,
    pos_ptr: *const u8,
    res_ptr: *const c_void,
) -> u32 {
    let base = exe_base();
    let mut is_dismiss = false;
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

        log_line(&format!(
            "Flight Tech v0.430 installed (base=0x{base:08X}, natural hover + shelter radius + through-wall attack + exact CastMagic +0x5C + F9)."
        ));
    }
}

#[no_mangle]
pub unsafe extern "C" fn luaopen_flight_tech(_l: *mut c_void) -> c_int {
    log_line("luaopen_flight_tech called (Flight Tech v0.430).");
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
