//! Standalone shelter-perimeter patrol DLL for the **Flight Tech (`飞行科技`)** mod.
//!
//! - Zero D3D11 / ImGui / WndProc hooks — safe alongside any other mod.
//! - Pins its own module handle (`GET_MODULE_HANDLE_EX_FLAG_PIN`) so exit never crashes.
//! - Hooks `AlienDroneLogic::Update` (0x002630F0) and tracks only Flight Tech's own
//!   flying guardians (initial `activity_radius` == 30 or 32; never touches vanilla 20).
//! - Reads real built shelter/house bounds via `World->m_houses` (`+0x1A0`) and dynamically
//!   updates `activity_radius` (`+0x170`) and `patrol_distance` (`+0x190`/`+0x194`) to
//!   cover the player's actual shelter + `OUTER_PAD` tiles around it.

use std::collections::HashSet;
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
const RVA_WORLD_PTR_GLOBAL: usize = 0x00EB_2650; // WorldInstance::m_world (World*)
const RVA_ALIEN_DRONE_UPDATE: usize = 0x0026_30F0; // void __thiscall(AlienDroneLogic*, f32 dt)

const OFF_WORLD_HOUSES: usize = 0x1A0; // World::m_houses (Houses*)
const OFF_HOUSES_BEGIN: usize = 0x08;  // House** begin
const OFF_HOUSES_END: usize = 0x0C;    // House** end

const OFF_HOUSE_VALID: usize = 0x14;   // u8 is_valid
const OFF_HOUSE_MIN_X: usize = 0x4C;   // f32 min_x (tiles)
const OFF_HOUSE_MIN_Y: usize = 0x50;   // f32 min_y (tiles)
const OFF_HOUSE_MAX_X: usize = 0x54;   // f32 max_x (tiles)
const OFF_HOUSE_MAX_Y: usize = 0x58;   // f32 max_y (tiles)

const OFF_DRONE_ENERGY: usize = 0x15C;          // f32 energy
const OFF_DRONE_ACTIVITY_RADIUS: usize = 0x170; // i32 activity_radius
const OFF_DRONE_WEIGHT_PATROL: usize = 0x174;   // i32 weight_patrol
const OFF_DRONE_WEIGHT_DIG: usize = 0x178;      // i32 weight_dig
const OFF_DRONE_WEIGHT_RETURN: usize = 0x17C;   // i32 weight_return
const OFF_DRONE_WEIGHT_COLLECT: usize = 0x180;  // i32 weight_collect
const OFF_DRONE_WEIGHT_REPAIR: usize = 0x184;   // i32 weight_repair
const OFF_DRONE_WEIGHT_TREE: usize = 0x188;     // i32 weight_tree
const OFF_DRONE_PATROL_MIN: usize = 0x190;      // i32 patrol_distance.min
const OFF_DRONE_PATROL_MAX: usize = 0x194;      // i32 patrol_distance.max

// Flight Tech signature radii from FlightTurret_Patrol.xml (30) & FlightDrone_Patrol.xml (32)
const SIG_RADIUS_TURRET: i32 = 30;
const SIG_RADIUS_TESLA: i32 = 32;
// Extra margin outside the built shelter perimeter to intercept approaching monsters
const OUTER_PAD_TILES: i32 = 8;

type DroneUpdateFn = unsafe extern "thiscall" fn(*mut c_void, f32);

static EXE_BASE: AtomicUsize = AtomicUsize::new(0);
static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
static mut ORIG_DRONE_UPDATE: Option<DroneUpdateFn> = None;

struct State {
    tracked: HashSet<usize>,
    ignored: HashSet<usize>,
    last_logged: Option<(i32, i32, i32, i32, i32)>,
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
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path())
    {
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

/// Read union bounding box of all valid player houses/shelters in tile coordinates.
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
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    let mut valid_count = 0usize;
    for i in 0..count {
        let h = *((begin + i * 4) as *const usize);
        if h < 0x10000 {
            continue;
        }
        let valid = *((h + OFF_HOUSE_VALID) as *const u8);
        if valid == 0 {
            continue;
        }
        let x0 = *((h + OFF_HOUSE_MIN_X) as *const f32);
        let y0 = *((h + OFF_HOUSE_MIN_Y) as *const f32);
        let x1 = *((h + OFF_HOUSE_MAX_X) as *const f32);
        let y1 = *((h + OFF_HOUSE_MAX_Y) as *const f32);
        if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() || x1 <= x0 || y1 <= y0 {
            continue;
        }
        if x0 < min_x { min_x = x0; }
        if y0 < min_y { min_y = y0; }
        if x1 > max_x { max_x = x1; }
        if y1 > max_y { max_y = y1; }
        valid_count += 1;
    }
    if valid_count == 0 {
        return None;
    }
    Some((min_x, min_y, max_x, max_y, valid_count))
}

unsafe extern "thiscall" fn hook_drone_update(this: *mut c_void, dt: f32) {
    if !this.is_null() {
        let key = this as usize;
        let is_ours = {
            if let Ok(mut guard) = STATE.try_lock() {
                let st = guard.get_or_insert_with(|| State {
                    tracked: HashSet::new(),
                    ignored: HashSet::new(),
                    last_logged: None,
                });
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
            // Keep our guardian on infinite battery and pure patrol mode (no digging/repair/return)
            *((key + OFF_DRONE_ENERGY) as *mut f32) = 999_999.0;
            *((key + OFF_DRONE_WEIGHT_PATROL) as *mut i32) = 100;
            *((key + OFF_DRONE_WEIGHT_DIG) as *mut i32) = 0;
            *((key + OFF_DRONE_WEIGHT_RETURN) as *mut i32) = 0;
            *((key + OFF_DRONE_WEIGHT_COLLECT) as *mut i32) = 0;
            *((key + OFF_DRONE_WEIGHT_REPAIR) as *mut i32) = 0;
            *((key + OFF_DRONE_WEIGHT_TREE) as *mut i32) = 0;

            if let Some((x0, y0, x1, y1, n)) = read_shelter_bbox() {
                let span_x = (x1 - x0).max(0.0);
                let span_y = (y1 - y0).max(0.0);
                let half_span = (span_x.max(span_y) * 0.5).ceil() as i32;
                let target_radius = (half_span + OUTER_PAD_TILES).clamp(18, 96);
                let p_max = (target_radius - 2).clamp(12, 90);
                let p_min = (target_radius / 3).clamp(6, p_max - 2);

                *((key + OFF_DRONE_ACTIVITY_RADIUS) as *mut i32) = target_radius;
                *((key + OFF_DRONE_PATROL_MIN) as *mut i32) = p_min;
                *((key + OFF_DRONE_PATROL_MAX) as *mut i32) = p_max;

                if let Ok(mut guard) = STATE.try_lock() {
                    if let Some(st) = guard.as_mut() {
                        let sig = (x0 as i32, y0 as i32, x1 as i32, y1 as i32, target_radius);
                        if st.last_logged != Some(sig) {
                            st.last_logged = Some(sig);
                            log_line(&format!(
                                "Shelter bbox updated ({n} rooms): [{:.0}..{:.0}, {:.0}..{:.0}] -> radius={target_radius}, patrol={p_min}-{p_max}",
                                x0, x1, y0, y1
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
            log_line(&format!("MH_CreateHook(AlienDroneLogic::Update) failed: {s1:?}"));
            return;
        }
        ORIG_DRONE_UPDATE = Some(std::mem::transmute::<*mut c_void, DroneUpdateFn>(orig));
        let s2 = MH_EnableHook(target);
        if s2 != MH_STATUS::MH_OK {
            log_line(&format!("MH_EnableHook(AlienDroneLogic::Update) failed: {s2:?}"));
            return;
        }
        log_line(&format!(
            "Shelter-bounds patrol hook installed (base=0x{base:08X}, outer_pad=+{OUTER_PAD_TILES} tiles)."
        ));
    }
}

#[no_mangle]
pub unsafe extern "C" fn luaopen_flight_tech(_l: *mut c_void) -> c_int {
    log_line("luaopen_flight_tech called from scripts/game.lua (Flight Tech v0.290).");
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
