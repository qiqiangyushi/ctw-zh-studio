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
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use hudhook::mh::{MH_CreateHook, MH_EnableHook, MH_Initialize, MH_STATUS};
use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleA, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_PIN,
};
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;

// Byte-verified RVAs & offsets for CraftWorld.exe (Steam v1.11.016, PE32 x86)
const RVA_WORLD_PTR_GLOBAL: usize = 0x00EB_2650;      // WorldInstance::m_world (World*)
const RVA_AI_MANAGER_PTR_GLOBAL: usize = 0x00E9_054C; // AIManager*
const RVA_MONSTERS_PTR_GLOBAL: usize = 0x00E9_0D18;   // MonstersManager*
const RVA_ALIEN_DRONE_UPDATE: usize = 0x0026_30F0;    // void __thiscall(AlienDroneLogic*, f32 dt)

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
const OFF_CREATURE_TRANSFORM: usize = 0x28;
const OFF_CREATURE_BATTLE_ENTITY: usize = 0x568;
const OFF_BE_HEALT: usize = 0x68;
const OFF_BE_HEALT_MAX: usize = 0x6C;

const OFF_BEHAVIOUR_GO: usize = 0x10;          // GameObject*
const OFF_GO_TRANSFORM: usize = 0x04;          // Transform* (verified via AlienDroneLogic)
const OFF_TRANSFORM_POS_X: usize = 0x1C;       // f32 pixels (1 tile = 60 px)
const OFF_TRANSFORM_POS_Y: usize = 0x20;       // f32 pixels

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
const PATROL_SPEED_PX: f32 = 150.0; // 2.5 tiles/s
const ZAP_COOLDOWN_SEC: f32 = 0.6;
const ZAP_RANGE_PX: f32 = 12.0 * PX_PER_TILE;
const ZAP_DAMAGE: f32 = 6.0;

type DroneUpdateFn = unsafe extern "thiscall" fn(*mut c_void, f32);

static EXE_BASE: AtomicUsize = AtomicUsize::new(0);
static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
static mut ORIG_DRONE_UPDATE: Option<DroneUpdateFn> = None;

struct DronePatrol {
    idx: usize,
    dir: f32,
    zap_timer: f32,
    phase: f32,
    logged_pos: bool,
}

struct State {
    tracked: HashMap<usize, DronePatrol>,
    ignored: HashSet<usize>,
    next_idx: usize,
    last_logged_bbox: Option<(i32, i32, i32, i32, i32)>,
    zap_log_count: u32,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static LOG_LOCK: Mutex<()> = Mutex::new(());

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
    let go = *((logic_ptr + OFF_BEHAVIOUR_GO) as *const usize);
    if go < 0x10000 {
        return None;
    }
    let tf = *((go + OFF_GO_TRANSFORM) as *const usize);
    if tf < 0x10000 {
        return None;
    }
    let x = *((tf + OFF_TRANSFORM_POS_X) as *const f32);
    let y = *((tf + OFF_TRANSFORM_POS_Y) as *const f32);
    if x.is_finite() && y.is_finite() && x.abs() < 200_000.0 && y.abs() < 200_000.0 {
        Some(tf)
    } else {
        None
    }
}

/// Zap the nearest living non-worker monster near the drone / shelter green box.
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

    let mut best_hp_ptr: *mut f32 = std::ptr::null_mut();
    let mut best_dist = f32::MAX;
    let mut best_pos = (0.0f32, 0.0f32);
    let mut best_new_hp = 0.0f32;

    for i in 0..ccnt {
        let c = *((cb + i * 4) as *const usize);
        if c < 0x10000 {
            continue;
        }
        // Skip friendly dwarves / workers
        let mut is_worker = false;
        for j in 0..wc {
            if *((wb + j * 4) as *const usize) == c {
                is_worker = true;
                break;
            }
        }
        if is_worker {
            continue;
        }
        let c_tf = *((c + OFF_CREATURE_TRANSFORM) as *const usize);
        if c_tf < 0x10000 || c_tf == drone_tf {
            continue;
        }
        let be = c + OFF_CREATURE_BATTLE_ENTITY;
        let hp_p = (be + OFF_BE_HEALT) as *mut f32;
        let mx = *((be + OFF_BE_HEALT_MAX) as *const f32);
        let hp = *hp_p;
        if !hp.is_finite() || !mx.is_finite() || hp <= 0.0 || mx <= 0.1 || mx > 100_000.0 {
            continue;
        }
        let cx = *((c_tf + OFF_TRANSFORM_POS_X) as *const f32);
        let cy = *((c_tf + OFF_TRANSFORM_POS_Y) as *const f32);
        if !cx.is_finite() || !cy.is_finite() {
            continue;
        }
        // Target monsters inside the shelter green box (+ outer pad) OR close to the drone
        let in_zone = cx >= box_px.0 - 2.0 * PX_PER_TILE
            && cx <= box_px.2 + 2.0 * PX_PER_TILE
            && cy >= box_px.1 - 4.0 * PX_PER_TILE
            && cy <= box_px.3 + 4.0 * PX_PER_TILE;
        let dx = cx - drone_x;
        let dy = cy - drone_y;
        let dist = (dx * dx + dy * dy).sqrt();
        if (in_zone || dist <= ZAP_RANGE_PX) && dist < best_dist {
            best_dist = dist;
            best_hp_ptr = hp_p;
            best_pos = (cx, cy);
            best_new_hp = (hp - ZAP_DAMAGE).max(0.0);
        }
    }

    if !best_hp_ptr.is_null() {
        *best_hp_ptr = best_new_hp;
        Some((best_pos.0, best_pos.1, best_new_hp))
    } else {
        None
    }
}

unsafe extern "thiscall" fn hook_drone_update(this: *mut c_void, dt: f32) {
    if let Some(orig) = ORIG_DRONE_UPDATE {
        orig(this, dt);
    }
    if this.is_null() {
        return;
    }
    let key = this as usize;
    let clamped_dt = if dt.is_finite() && dt > 0.0 && dt < 0.25 { dt } else { 0.016 };

    let (is_ours, idx, dir, phase, should_zap, need_pos_log) = {
        let Ok(mut guard) = STATE.try_lock() else { return };
        let st = guard.get_or_insert_with(|| State {
            tracked: HashMap::new(),
            ignored: HashSet::new(),
            next_idx: 0,
            last_logged_bbox: None,
            zap_log_count: 0,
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
            (true, p.idx, p.dir, p.phase, z, lp)
        } else if st.ignored.contains(&key) {
            (false, 0, 1.0, 0.0, false, false)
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
                        zap_timer: (idx as f32) * 0.12,
                        phase: (idx as f32) * 1.1,
                        logged_pos: false,
                    },
                );
                (true, idx, dir, (idx as f32) * 1.1, false, true)
            } else {
                st.ignored.insert(key);
                (false, 0, 1.0, 0.0, false, false)
            }
        }
    };

    if !is_ours {
        return;
    }

    // Infinite battery & pure patrol mode
    *((key + OFF_DRONE_ENERGY) as *mut f32) = 999_999.0;
    *((key + OFF_DRONE_WEIGHT_PATROL) as *mut i32) = 100;
    *((key + OFF_DRONE_WEIGHT_DIG) as *mut i32) = 0;
    *((key + OFF_DRONE_WEIGHT_RETURN) as *mut i32) = 0;
    *((key + OFF_DRONE_WEIGHT_COLLECT) as *mut i32) = 0;
    *((key + OFF_DRONE_WEIGHT_REPAIR) as *mut i32) = 0;
    *((key + OFF_DRONE_WEIGHT_TREE) as *mut i32) = 0;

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

    let bx0 = (x0 - OUTER_PAD_TILES) * PX_PER_TILE;
    let bx1 = (x1 + OUTER_PAD_TILES) * PX_PER_TILE;
    let by0 = y0 * PX_PER_TILE;
    let by1 = y1 * PX_PER_TILE;

    if let Some(tf) = read_drone_transform(key) {
        let cur_x = *((tf + OFF_TRANSFORM_POS_X) as *const f32);
        let cur_y = *((tf + OFF_TRANSFORM_POS_Y) as *const f32);

        if need_pos_log {
            log_line(&format!(
                "Drone #{idx} attached: pos=({cur_x:.0},{cur_y:.0}) shelter_px=[{bx0:.0}..{bx1:.0}, {by0:.0}..{by1:.0}]"
            ));
        }

        // Sweep smoothly left <-> right across the exact green shelter box + 8 tiles
        let mut new_dir = dir;
        let mut next_x = cur_x + dir * PATROL_SPEED_PX * clamped_dt;
        if next_x < bx0 {
            next_x = bx0;
            new_dir = 1.0;
        } else if next_x > bx1 {
            next_x = bx1;
            new_dir = -1.0;
        }
        // Distribute drones gently vertically inside shelter band
        let band_h = (by1 - by0).max(PX_PER_TILE * 4.0);
        let lane = ((idx % 5) as f32 + 0.5) / 5.0;
        let target_y = by0 + band_h * lane + (phase * 1.8).sin() * 45.0;
        let next_y = cur_y + (target_y - cur_y) * (clamped_dt * 2.5).min(0.25);

        *((tf + OFF_TRANSFORM_POS_X) as *mut f32) = next_x;
        *((tf + OFF_TRANSFORM_POS_Y) as *mut f32) = next_y;

        if new_dir != dir {
            if let Ok(mut guard) = STATE.try_lock() {
                if let Some(st) = guard.as_mut() {
                    if let Some(p) = st.tracked.get_mut(&key) {
                        p.dir = new_dir;
                    }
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
        let target = (base + RVA_ALIEN_DRONE_UPDATE) as *mut c_void;
        let mut orig: *mut c_void = std::ptr::null_mut();
        let s1 = MH_CreateHook(target, hook_drone_update as *mut c_void, &mut orig);
        if s1 != MH_STATUS::MH_OK {
            log_line(&format!("MH_CreateHook failed: {s1:?}"));
            return;
        }
        ORIG_DRONE_UPDATE = Some(std::mem::transmute::<*mut c_void, DroneUpdateFn>(orig));
        let s2 = MH_EnableHook(target);
        if s2 != MH_STATUS::MH_OK {
            log_line(&format!("MH_EnableHook failed: {s2:?}"));
            return;
        }
        log_line(&format!(
            "Flight Tech v0.300 green-box patrol + auto-zap hook installed (base=0x{base:08X}, pad=+{OUTER_PAD_TILES:.0} tiles)."
        ));
    }
}

#[no_mangle]
pub unsafe extern "C" fn luaopen_flight_tech(_l: *mut c_void) -> c_int {
    log_line("luaopen_flight_tech called (Flight Tech v0.300).");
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
