//! Smart enemy-finding engine for **ALL male/female dwarves and all 9 heroes**
//! (`worker`, `worker_female`, `hero_monkey_king`, `hero_frog`, `hero_priestess`,
//!  `hero_scientist`, `hero_dragon_mage`, `hero_barry`, `hero_magni`,
//!  `hero_girl_nature`, `hero_skjall` — all share `ai="worker"` -> `Worker::GetEnemy`).
//!
//! - Does NOT hook `MonstersManager::Update`, so it has **zero MinHook conflict** with `flight_tech.dll`.
//! - Refreshes a shared zero-churn hostile-monster snapshot lazily inside `Worker::GetEnemy`
//!   (main simulation thread only — zero cross-thread data race).
//! - Adaptive FPS governor (`HIGH / MID / LOW`) caps interval & radius automatically for low-end PCs.
//! - Respects `Worker + 0x14A` disabled flag and `Worker::CanGoOnInSiegeMode` (0x0083B5C0).
//! - Supports optional wall-ignoring 360-degree aggro OR fast top-4 lazy `Searcher::LineView`.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use hudhook::mh::{MH_CreateHook, MH_EnableHook, MH_STATUS};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleA;

// Byte-verified RVAs & offsets for CraftWorld.exe (Steam v1.11.016, PE32 x86)
const RVA_WORLD_PTR_GLOBAL: usize = 0x00EB_2650;
const RVA_AI_MANAGER_PTR_GLOBAL: usize = 0x00E9_054C;
const RVA_MONSTERS_PTR_GLOBAL: usize = 0x00E9_0D18;
const RVA_WORKER_GET_ENEMY: usize = 0x0084_A900; // IEnemyBase* __thiscall(Worker*)
const RVA_WORKER_EXCLUDE_TASK: usize = 0x0084_8080; // void __thiscall(Worker*, const Task*, f32 duration)
const RVA_WORKER_CAN_SIEGE: usize = 0x0083_B5C0; // bool __thiscall(Worker*, const [i32;2]*)
const RVA_SEARCHER_LINE_VIEW: usize = 0x006C_6B30; // bool __cdecl(World*, i32, i32, const [i32;2]*)
const RVA_TRANSFORM_GET_POS: usize = 0x007C_9770; // const [f32;2]* __thiscall(Transform*)
const RVA_IENEMY_CHECK_ID: usize = 0x003E_9730; // bool __thiscall(IEnemyBase*, u32)
const RVA_BATTLE_GET_HEALT: usize = 0x0027_1DF0; // f32 __thiscall(IEnemyBase*)
const RVA_BATTLE_GET_HEALT_MAX: usize = 0x0027_1E00; // f32 __thiscall(IEnemyBase*)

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
const OFF_CREATURE_BATTLE_ENTITY: usize = 0x568;

const OFF_WORKER_DISABLED_FLAG: usize = 0x14A; // u8, != 0 -> return null
const OFF_WORKER_WORLD: usize = 0x220; // World*
const OFF_WORKER_CELL: usize = 0x410; // [i32; 2]

// Byte-verified from StringToIdentifier (0x00671160)
const ID_MONSTER: u32 = 0x0000_8000;
const ID_WORKERS_ENEMIES: u32 = 0x0000_0800;
const ID_DWARF_ALLY: u32 = 0x0000_0040;
const ID_ANIMAL: u32 = 0x0000_4000;
const ID_FISH: u32 = 0x0000_2000;

const PX_PER_TILE: f32 = 60.0;
const CROWD_PENALTY_SQ: f32 = (12.0 * PX_PER_TILE) * (12.0 * PX_PER_TILE);
const HYSTERESIS_RATIO: f32 = 0.80;

type WorkerGetEnemyFn = unsafe extern "thiscall" fn(*mut c_void) -> *mut c_void;
type WorkerExcludeTaskFn = unsafe extern "thiscall" fn(*mut c_void, *const c_void, f32);
type WorkerCanSiegeFn = unsafe extern "thiscall" fn(*mut c_void, *const [i32; 2]) -> bool;
type LineViewFn = unsafe extern "cdecl" fn(*const c_void, i32, i32, *const [i32; 2]) -> bool;
type TransformGetPosFn = unsafe extern "thiscall" fn(*const c_void) -> *const [f32; 2];
type CheckIdFn = unsafe extern "thiscall" fn(*const c_void, u32) -> bool;
type GetHealtFn = unsafe extern "thiscall" fn(*const c_void) -> f32;

pub static SMART_AI_ENABLED: AtomicBool = AtomicBool::new(true);
pub static SMART_AI_IGNORE_WALLS: AtomicBool = AtomicBool::new(false);
pub static SMART_AI_RADIUS_TILES: AtomicI32 = AtomicI32::new(16);
pub static TASK_SHORT_EXCLUDE: AtomicBool = AtomicBool::new(true);
/// 矮人 AI 策略技能：0=默认均衡, 1=守门护家, 2=集火探索者(刷磁谐振器), 3=优先斩杀残血, 4=智能融合（推荐）
pub static AI_SKILL_POLICY: AtomicU32 = AtomicU32::new(4);
/// 低血暂避：矮人当前血量 < 30% 时不主动追击新敌人
pub static AI_SKILL_LOW_HP_RETREAT: AtomicBool = AtomicBool::new(false);
static RETREAT_SKIP_COUNT: AtomicU32 = AtomicU32::new(0);
static EXCLUDE_SHORTENED_COUNT: AtomicU32 = AtomicU32::new(0);
static SMART_AI_HOOK_OK: AtomicBool = AtomicBool::new(false);
static EMA_FPS_X10: AtomicU32 = AtomicU32::new(600);
static LAST_SCAN_US: AtomicU32 = AtomicU32::new(0);
static LAST_ENEMY_CNT: AtomicU32 = AtomicU32::new(0);
static LAST_ASSIGNED_CNT: AtomicU32 = AtomicU32::new(0);
static LOCK_COUNT: AtomicU32 = AtomicU32::new(0);
static CUR_TIER: AtomicU32 = AtomicU32::new(0); // 0=HIGH, 1=MID, 2=LOW

static mut ORIG_WORKER_GET_ENEMY: Option<WorkerGetEnemyFn> = None;
static mut ORIG_WORKER_EXCLUDE_TASK: Option<WorkerExcludeTaskFn> = None;

#[derive(Clone, Copy)]
struct EnemySnap {
    ptr: usize,
    x: f32,
    y: f32,
    cell: [i32; 2],
    in_shelter: bool,
    is_boss: bool,
    is_explorer: bool,
    hp_ratio: f32,
}

struct SmartAiState {
    enemies: Vec<EnemySnap>,
    worker_target: HashMap<usize, usize>,
    enemy_assigned: HashMap<usize, u32>,
    last_refresh: Option<Instant>,
    good_fps_since: Option<Instant>,
    tier: u32,
}

static AI_STATE: Mutex<Option<SmartAiState>> = Mutex::new(None);

fn default_state() -> SmartAiState {
    SmartAiState {
        enemies: Vec::with_capacity(128),
        worker_target: HashMap::with_capacity(64),
        enemy_assigned: HashMap::with_capacity(64),
        last_refresh: None,
        good_fps_since: None,
        tier: 0,
    }
}

pub struct SmartAiStats {
    pub fps: f32,
    pub tier_label: &'static str,
    pub scan_us: u32,
    pub enemies: u32,
    pub assigned_targets: u32,
    pub lock_count: u32,
    pub exclude_shortened: u32,
    pub retreat_skips: u32,
    pub policy_label: &'static str,
}

pub fn read_skill_policy_label() -> &'static str {
    match AI_SKILL_POLICY.load(Ordering::Relaxed) {
        1 => "守门护家",
        2 => "集火探索者（磁谐振器）",
        3 => "优先斩杀残血",
        4 => "智能融合（推荐）",
        _ => "默认均衡",
    }
}

pub fn read_stats() -> SmartAiStats {
    let tier_label = match CUR_TIER.load(Ordering::Relaxed) {
        1 => "MID",
        2 => "LOW",
        _ => "HIGH",
    };
    SmartAiStats {
        fps: EMA_FPS_X10.load(Ordering::Relaxed) as f32 / 10.0,
        tier_label,
        scan_us: LAST_SCAN_US.load(Ordering::Relaxed),
        enemies: LAST_ENEMY_CNT.load(Ordering::Relaxed),
        assigned_targets: LAST_ASSIGNED_CNT.load(Ordering::Relaxed),
        lock_count: LOCK_COUNT.load(Ordering::Relaxed),
        exclude_shortened: EXCLUDE_SHORTENED_COUNT.load(Ordering::Relaxed),
        retreat_skips: RETREAT_SKIP_COUNT.load(Ordering::Relaxed),
        policy_label: read_skill_policy_label(),
    }
}

/// Called from ImGui `render()` with `ui.io().delta_time` to drive the adaptive FPS governor.
pub fn note_frame_dt(dt: f32) {
    if !dt.is_finite() || dt <= 0.0005 || dt > 0.25 {
        return;
    }
    let inst_fps = (1.0 / dt).clamp(1.0, 240.0);
    let prev = EMA_FPS_X10.load(Ordering::Relaxed) as f32 / 10.0;
    let ema = prev * 0.94 + inst_fps * 0.06;
    EMA_FPS_X10.store((ema * 10.0) as u32, Ordering::Relaxed);
}

fn exe_base() -> usize {
    unsafe { GetModuleHandleA(std::ptr::null()) as usize }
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

unsafe fn get_transform_pos(base: usize, tf: usize) -> Option<(f32, f32)> {
    if tf < 0x10000 {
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

unsafe fn creature_has_id(base: usize, creature: usize, id: u32) -> bool {
    if creature < 0x10000 {
        return false;
    }
    let f: CheckIdFn = std::mem::transmute(base + RVA_IENEMY_CHECK_ID);
    f((creature + OFF_CREATURE_BATTLE_ENTITY) as *const c_void, id)
}

unsafe fn read_creature_hp_pair(base: usize, c: usize) -> Option<(f32, f32)> {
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

unsafe fn read_creature_hp(base: usize, c: usize) -> Option<f32> {
    read_creature_hp_pair(base, c).map(|(hp, _)| hp)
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
    found && matches!(read_creature_hp(base, target), Some(hp) if hp > 0.0)
}

unsafe fn read_shelter_px(base: usize) -> Option<(f32, f32, f32, f32)> {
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
    let mut valid = 0usize;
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
        valid += 1;
    }
    if valid == 0 {
        None
    } else {
        Some((
            (min_x - 10.0) * PX_PER_TILE,
            (min_y - 10.0) * PX_PER_TILE,
            (max_x + 10.0) * PX_PER_TILE,
            (max_y + 10.0) * PX_PER_TILE,
        ))
    }
}

fn update_tier(st: &mut SmartAiState, now: Instant) -> (u64, i32) {
    let fps = EMA_FPS_X10.load(Ordering::Relaxed) as f32 / 10.0;
    if fps < 20.0 {
        st.tier = 2;
        st.good_fps_since = None;
    } else if fps < 35.0 {
        if st.tier == 0 {
            st.tier = 1;
        }
        st.good_fps_since = None;
    } else if fps >= 45.0 {
        if st.tier != 0 {
            match st.good_fps_since {
                Some(t0) if now.duration_since(t0).as_secs_f32() >= 3.0 => {
                    st.tier = 0;
                    st.good_fps_since = None;
                }
                None => st.good_fps_since = Some(now),
                _ => {}
            }
        }
    }
    CUR_TIER.store(st.tier, Ordering::Relaxed);
    match st.tier {
        1 => (500, 14), // MID: 0.5s, cap 14t
        2 => (1000, 8), // LOW: 1.0s, cap 8t
        _ => (250, 40), // HIGH: 0.25s, cap 40t
    }
}

unsafe fn refresh_snapshot_if_stale(base: usize, st: &mut SmartAiState) -> i32 {
    let now = Instant::now();
    let (interval_ms, cap_tiles) = update_tier(st, now);
    let user_r = SMART_AI_RADIUS_TILES.load(Ordering::Relaxed).clamp(4, 40);
    let eff_r = user_r.min(cap_tiles);

    if let Some(last) = st.last_refresh {
        if now.duration_since(last).as_millis() < interval_ms as u128 {
            return eff_r;
        }
    }
    st.last_refresh = Some(now);

    let t0 = Instant::now();
    st.enemies.clear();
    let shelter = read_shelter_px(base);

    let mm = *((base + RVA_MONSTERS_PTR_GLOBAL) as *const usize);
    if mm < 0x10000 {
        LAST_SCAN_US.store(t0.elapsed().as_micros() as u32, Ordering::Relaxed);
        return eff_r;
    }
    let cb = *((mm + OFF_MM_CREATURES_BEGIN) as *const usize);
    let ce = *((mm + OFF_MM_CREATURES_END) as *const usize);
    if cb < 0x10000 || ce <= cb || (ce - cb) % 4 != 0 {
        LAST_SCAN_US.store(t0.elapsed().as_micros() as u32, Ordering::Relaxed);
        return eff_r;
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
        if c < 0x10000 {
            continue;
        }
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
        if creature_has_id(base, c, ID_DWARF_ALLY)
            || creature_has_id(base, c, ID_ANIMAL)
            || creature_has_id(base, c, ID_FISH)
        {
            continue;
        }
        if !creature_has_id(base, c, ID_MONSTER) || !creature_has_id(base, c, ID_WORKERS_ENEMIES) {
            continue;
        }
        let cname = read_creature_name(c);
        if let Some(ref nm) = cname {
            if matches!(
                nm.as_str(),
                "flying_turret_drone" | "flying_tesla_drone" | "slug" | "elven_mage"
            ) {
                continue;
            }
        }
        let c_tf = *((c + OFF_CREATURE_TRANSFORM) as *const usize);
        let Some((cx, cy)) = get_transform_pos(base, c_tf) else {
            continue;
        };
        let Some((hp, max_hp)) = read_creature_hp_pair(base, c) else {
            continue;
        };
        if hp <= 0.0 {
            continue;
        }
        let hp_ratio = (hp / max_hp).clamp(0.0, 1.0);
        let in_shelter = shelter
            .map(|(x0, y0, x1, y1)| cx >= x0 && cx <= x1 && cy >= y0 && cy <= y1)
            .unwrap_or(false);
        let is_boss = cname.as_deref().map(|n| n.contains("boss")).unwrap_or(false);
        let is_explorer = cname.as_deref().map(|n| n == "alien_explorer").unwrap_or(false);
        let cell = [(cx / PX_PER_TILE) as i32, (cy / PX_PER_TILE) as i32];
        st.enemies.push(EnemySnap {
            ptr: c,
            x: cx,
            y: cy,
            cell,
            in_shelter,
            is_boss,
            is_explorer,
            hp_ratio,
        });
    }

    if st.enemies.is_empty() {
        st.worker_target.clear();
        st.enemy_assigned.clear();
    } else {
        let live: HashSet<usize> = st.enemies.iter().map(|e| e.ptr).collect();
        st.worker_target.retain(|_, e| live.contains(e));
        st.enemy_assigned.clear();
        for &e in st.worker_target.values() {
            *st.enemy_assigned.entry(e).or_insert(0) += 1;
        }
    }

    LAST_ENEMY_CNT.store(st.enemies.len() as u32, Ordering::Relaxed);
    LAST_ASSIGNED_CNT.store(st.enemy_assigned.len() as u32, Ordering::Relaxed);
    LAST_SCAN_US.store(t0.elapsed().as_micros() as u32, Ordering::Relaxed);
    eff_r
}

unsafe fn call_orig_get_enemy(this: *mut c_void) -> *mut c_void {
    if let Some(orig) = ORIG_WORKER_GET_ENEMY {
        orig(this)
    } else {
        std::ptr::null_mut()
    }
}

/// Shortens long task-exclusion cooldowns (e.g., 5s-30s -> 1.5s) so dwarves retry
/// nearby blocked/stuck tasks quickly instead of standing idle.
unsafe extern "thiscall" fn hk_worker_exclude_task(
    this: *mut c_void,
    task: *const c_void,
    duration: f32,
) {
    let eff_dur = if TASK_SHORT_EXCLUDE.load(Ordering::Relaxed) && duration.is_finite() && duration > 1.5 {
        EXCLUDE_SHORTENED_COUNT.fetch_add(1, Ordering::Relaxed);
        1.5
    } else {
        duration
    };
    if let Some(orig) = ORIG_WORKER_EXCLUDE_TASK {
        orig(this, task, eff_dur);
    }
}

unsafe extern "thiscall" fn hk_worker_get_enemy(this: *mut c_void) -> *mut c_void {
    if this.is_null() {
        return std::ptr::null_mut();
    }
    if !SMART_AI_ENABLED.load(Ordering::Relaxed) {
        return call_orig_get_enemy(this);
    }

    let w = this as usize;
    // Exact native early exit from Worker::GetEnemy prologue
    if *((w + OFF_WORKER_DISABLED_FLAG) as *const u8) != 0 {
        return std::ptr::null_mut();
    }
    let base = exe_base();
    if base == 0 {
        return std::ptr::null_mut();
    }

    let policy_now = AI_SKILL_POLICY.load(Ordering::Relaxed);
    // 技能开关：低血暂避（HP < 30% 时不主动索敌冲锋；智能融合模式默认开启）
    if AI_SKILL_LOW_HP_RETREAT.load(Ordering::Relaxed) || policy_now == 4 {
        if let Some((hp, max_hp)) = read_creature_hp_pair(base, w) {
            if hp / max_hp < 0.30 {
                RETREAT_SKIP_COUNT.fetch_add(1, Ordering::Relaxed);
                return std::ptr::null_mut();
            }
        }
    }

    let self_cell = *((w + OFF_WORKER_CELL) as *const [i32; 2]);
    let can_siege: WorkerCanSiegeFn = std::mem::transmute(base + RVA_WORKER_CAN_SIEGE);
    if !can_siege(this, &self_cell) {
        return std::ptr::null_mut();
    }

    let w_tf = *((w + OFF_CREATURE_TRANSFORM) as *const usize);
    let Some((wx, wy)) = get_transform_pos(base, w_tf) else {
        return std::ptr::null_mut();
    };
    let world_ptr = *((w + OFF_WORKER_WORLD) as *const *const c_void);
    let ignore_walls = SMART_AI_IGNORE_WALLS.load(Ordering::Relaxed);

    let chosen = {
        let Ok(mut guard) = AI_STATE.try_lock() else {
            return call_orig_get_enemy(this);
        };
        let st = guard.get_or_insert_with(default_state);
        let eff_r = refresh_snapshot_if_stale(base, st);
        if st.enemies.is_empty() {
            return call_orig_get_enemy(this);
        }
        let max_d2 = (eff_r as f32 * PX_PER_TILE) * (eff_r as f32 * PX_PER_TILE);
        let prev = st.worker_target.get(&w).copied();
        let mut prev_score: Option<f32> = None;
        let policy = AI_SKILL_POLICY.load(Ordering::Relaxed);
        let any_in_shelter = st.enemies.iter().any(|e| e.in_shelter);

        // Gather top-4 closest scored candidates (zero sqrt)
        let mut top: [(usize, f32, [i32; 2]); 4] = [(0, f32::MAX, [0, 0]); 4];
        let mut top_len = 0usize;

        for e in &st.enemies {
            let dx = e.x - wx;
            let dy = e.y - wy;
            let d2 = dx * dx + dy * dy;
            if d2 > max_d2 {
                continue;
            }
            let is_cur = prev == Some(e.ptr);
            let assigned = st.enemy_assigned.get(&e.ptr).copied().unwrap_or(0);
            let other = if is_cur { assigned.saturating_sub(1) } else { assigned };
            let mut s = d2 + other as f32 * CROWD_PENALTY_SQ;
            if e.in_shelter {
                s *= match policy {
                    1 => 0.35,
                    4 => 0.30, // Smart Fusion: immediate home-breach priority
                    _ => 0.70,
                };
            }
            if e.is_boss {
                s *= if policy == 4 { 0.72 } else { 0.75 };
            }
            if (policy == 2 && e.is_explorer) || (policy == 4 && !any_in_shelter && e.is_explorer) {
                s *= if policy == 4 { 0.18 } else { 0.12 };
            }
            if policy == 3 {
                s *= 0.35 + 0.65 * e.hp_ratio;
            } else if policy == 4 {
                // Smart Fusion execute weighting without ignoring close threats
                s *= 0.50 + 0.50 * e.hp_ratio;
            }
            if is_cur {
                prev_score = Some(s);
            }
            if top_len < 4 || s < top[top_len - 1].1 {
                let mut idx = top_len.min(3);
                if top_len < 4 {
                    top_len += 1;
                }
                while idx > 0 && s < top[idx - 1].1 {
                    top[idx] = top[idx - 1];
                    idx -= 1;
                }
                top[idx] = (e.ptr, s, e.cell);
            }
        }

        if top_len == 0 {
            return call_orig_get_enemy(this);
        }

        // Lazy LineView: only check the top 4 closest candidates (10x faster than vanilla!)
        let line_view: LineViewFn = std::mem::transmute(base + RVA_SEARCHER_LINE_VIEW);
        let mut picked: Option<(usize, f32)> = None;
        for &(ec, sc, cell) in &top[..top_len] {
            if ignore_walls || world_ptr.is_null() || line_view(world_ptr, self_cell[0], self_cell[1], &cell) {
                picked = Some((ec, sc));
                break;
            }
        }
        let Some((mut chosen_ptr, chosen_score)) = picked else {
            return call_orig_get_enemy(this);
        };

        // Target hysteresis: keep current target unless new one is >= 20% better
        if let (Some(p), Some(ps)) = (prev, prev_score) {
            if p != chosen_ptr && chosen_score >= ps * HYSTERESIS_RATIO {
                if let Some(pe) = st.enemies.iter().find(|e| e.ptr == p) {
                    if ignore_walls || world_ptr.is_null() || line_view(world_ptr, self_cell[0], self_cell[1], &pe.cell) {
                        chosen_ptr = p;
                    }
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
            st.worker_target.insert(w, chosen_ptr);
            LAST_ASSIGNED_CNT.store(st.enemy_assigned.len() as u32, Ordering::Relaxed);
        }
        LOCK_COUNT.fetch_add(1, Ordering::Relaxed);
        chosen_ptr
    };

    if is_creature_still_live(base, chosen) {
        (chosen + OFF_CREATURE_BATTLE_ENTITY) as *mut c_void
    } else {
        call_orig_get_enemy(this)
    }
}

pub fn install_smart_ai_hook() -> Result<(), String> {
    if SMART_AI_HOOK_OK.load(Ordering::SeqCst) {
        return Ok(());
    }
    let base = exe_base();
    if base == 0 {
        return Err("无法获取主模块基址".to_string());
    }
    unsafe {
        let target = (base + RVA_WORKER_GET_ENEMY) as *mut c_void;
        let mut orig: *mut c_void = std::ptr::null_mut();
        let s1 = MH_CreateHook(target, hk_worker_get_enemy as *mut c_void, &mut orig);
        if s1 != MH_STATUS::MH_OK && s1 != MH_STATUS::MH_ERROR_ALREADY_CREATED {
            return Err(format!("Worker::GetEnemy Hook 失败: {s1:?}"));
        }
        if !orig.is_null() {
            ORIG_WORKER_GET_ENEMY = Some(std::mem::transmute::<*mut c_void, WorkerGetEnemyFn>(orig));
        }
        let e1 = MH_EnableHook(target);
        if e1 != MH_STATUS::MH_OK && e1 != MH_STATUS::MH_ERROR_ENABLED {
            return Err(format!("启用 Worker::GetEnemy Hook 失败: {e1:?}"));
        }

        let ex_target = (base + RVA_WORKER_EXCLUDE_TASK) as *mut c_void;
        let mut ex_orig: *mut c_void = std::ptr::null_mut();
        let s2 = MH_CreateHook(ex_target, hk_worker_exclude_task as *mut c_void, &mut ex_orig);
        if s2 == MH_STATUS::MH_OK || s2 == MH_STATUS::MH_ERROR_ALREADY_CREATED {
            if !ex_orig.is_null() {
                ORIG_WORKER_EXCLUDE_TASK =
                    Some(std::mem::transmute::<*mut c_void, WorkerExcludeTaskFn>(ex_orig));
            }
            let _ = MH_EnableHook(ex_target);
        }
    }
    SMART_AI_HOOK_OK.store(true, Ordering::SeqCst);
    Ok(())
}
