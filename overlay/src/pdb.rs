use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use windows_sys::Win32::System::Diagnostics::Debug::{
    SymCleanup, SymEnumSymbols, SymInitialize, SymSetOptions, SYMBOL_INFO, SYMOPT_DEFERRED_LOADS,
    SYMOPT_UNDNAME,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleA;
use windows_sys::Win32::System::Threading::GetCurrentProcess;

#[derive(Clone, Debug, Default)]
pub struct PdbScanReport {
    pub scanned: bool,
    pub main_pdb_exists: bool,
    pub engine_pdb_exists: bool,
    pub total_matched: usize,
    pub core_matched: usize,
    pub sample_symbols: Vec<String>,
    pub core_symbols: Vec<String>,
    pub status: String,
}

static SCAN_ACC: Mutex<Vec<String>> = Mutex::new(Vec::new());
static CORE_ACC: Mutex<Vec<String>> = Mutex::new(Vec::new());
static SCAN_COUNT: Mutex<usize> = Mutex::new(0);
static CORE_COUNT: Mutex<usize> = Mutex::new(0);

const NOISE_SUBSTRS: &[&str] = &[
    "$initializer$",
    "net_param_",
    "isfactorytag_",
    "isregistered_",
    "library_healt",
    "`dynamic atexit",
    "`dynamic initializer",
    "string '",
    "rtti ",
    "type descriptor",
    "base class ",
    "class hierarchy",
    "complete object locator",
];

const CORE_KEYWORDS: &[&str] = &[
    "world::",
    "creature::",
    "worker::",
    "dwarf",
    "herostatue",
    "heromonkey",
    "herofrog",
    "inventory::",
    "game::",
    "g_world",
    "s_world",
    "healt",
    "satiety",
    "walk_speed",
    "walkspeed",
    "setmana",
    "getmana",
    "mana_restore",
    "portal",
];

const BROAD_KEYWORDS: &[&str] = &[
    "creature",
    "worker",
    "dwarf",
    "hero",
    "healt",
    "health",
    "satiety",
    "walkspeed",
    "walk_speed",
    "inventory",
    "mana",
    "portal",
    "world",
];

fn is_noise(low: &str) -> bool {
    NOISE_SUBSTRS.iter().any(|n| low.contains(n))
}

fn is_core_symbol(low: &str) -> bool {
    if is_noise(low) {
        return false;
    }
    CORE_KEYWORDS.iter().any(|kw| low.contains(kw))
}

fn is_broad_symbol(name: &str, low: &str) -> bool {
    if name.len() < 4 || name.len() > 160 || is_noise(low) {
        return false;
    }
    BROAD_KEYWORDS.iter().any(|kw| low.contains(kw))
}

unsafe extern "system" fn enum_cb(
    p_sym_info: *const SYMBOL_INFO,
    _symbol_size: u32,
    _user_context: *const c_void,
) -> i32 {
    if p_sym_info.is_null() {
        return 1;
    }
    let info = &*p_sym_info;
    let name_len = info.NameLen as usize;
    if name_len == 0 {
        return 1;
    }
    let name_ptr = info.Name.as_ptr() as *const u8;
    let bytes = std::slice::from_raw_parts(name_ptr, name_len);
    let name = String::from_utf8_lossy(bytes);
    let low = name.to_ascii_lowercase();

    if is_broad_symbol(&name, &low) {
        if let Ok(mut cnt) = SCAN_COUNT.lock() {
            *cnt += 1;
        }
        if let Ok(mut list) = SCAN_ACC.lock() {
            if list.len() < 1500 {
                list.push(format!("0x{:08X}  {}", info.Address, name));
            }
        }
    }
    if is_core_symbol(&low) {
        if let Ok(mut cnt) = CORE_COUNT.lock() {
            *cnt += 1;
        }
        if let Ok(mut list) = CORE_ACC.lock() {
            if list.len() < 800 {
                list.push(format!("0x{:08X}  {}", info.Address, name));
            }
        }
    }
    1
}

pub fn check_pdb_files() -> (bool, bool) {
    let Ok(exe) = std::env::current_exe() else {
        return (false, false);
    };
    let dir = exe.parent().map(PathBuf::from).unwrap_or_default();
    (
        dir.join("CraftWorld_steam.pdb").is_file(),
        dir.join("Engine2.pdb").is_file(),
    )
}

pub fn write_m2_targets_file(report: &PdbScanReport) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or_else(|| "无法获取游戏目录".to_string())?;
    let out_p = dir.join("ctw_zh_overlay_m2_targets.txt");
    let mut f = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&out_p)
        .map_err(|e| e.to_string())?;
    let _ = writeln!(
        f,
        "# CTW-ZH Overlay M2 Core Targets (core={}, total={})",
        report.core_matched, report.total_matched
    );
    for line in &report.core_symbols {
        let _ = writeln!(f, "{line}");
    }
    Ok(out_p)
}

pub fn scan_game_symbols() -> PdbScanReport {
    let (main_pdb_exists, engine_pdb_exists) = check_pdb_files();
    if let Ok(mut list) = SCAN_ACC.lock() {
        list.clear();
    }
    if let Ok(mut list) = CORE_ACC.lock() {
        list.clear();
    }
    if let Ok(mut cnt) = SCAN_COUNT.lock() {
        *cnt = 0;
    }
    if let Ok(mut cnt) = CORE_COUNT.lock() {
        *cnt = 0;
    }

    if !main_pdb_exists && !engine_pdb_exists {
        return PdbScanReport {
            scanned: true,
            main_pdb_exists,
            engine_pdb_exists,
            status: "未检测到 PDB 文件（请确认游戏根目录含 CraftWorld_steam.pdb）".to_string(),
            ..Default::default()
        };
    }

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_string_lossy().to_string()))
        .unwrap_or_default();
    let search_path = std::ffi::CString::new(exe_dir).unwrap_or_default();

    let (ok_init, ok_enum) = unsafe {
        let proc_h = GetCurrentProcess();
        SymSetOptions(SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS);
        let init = SymInitialize(proc_h, search_path.as_ptr() as *const u8, 1);
        if init == 0 {
            (false, false)
        } else {
            let base = GetModuleHandleA(std::ptr::null()) as u64;
            let mask = b"*\0";
            let en = SymEnumSymbols(proc_h, base, mask.as_ptr(), Some(enum_cb), std::ptr::null());
            SymCleanup(proc_h);
            (true, en != 0)
        }
    };

    let total_matched = SCAN_COUNT.lock().map(|g| *g).unwrap_or(0);
    let core_matched = CORE_COUNT.lock().map(|g| *g).unwrap_or(0);
    let mut sample_symbols = SCAN_ACC.lock().map(|g| g.clone()).unwrap_or_default();
    let mut core_symbols = CORE_ACC.lock().map(|g| g.clone()).unwrap_or_default();
    sample_symbols.sort();
    core_symbols.sort();

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let out_p = dir.join("ctw_zh_overlay_symbols.txt");
            if let Ok(mut f) = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&out_p)
            {
                let _ = writeln!(
                    f,
                    "# CTW-ZH Overlay PDB Scan (filtered total={total_matched}, core={core_matched})"
                );
                for line in &sample_symbols {
                    let _ = writeln!(f, "{line}");
                }
            }
        }
    }

    let status = if !ok_init {
        "SymInitialize 失败（可能已被其他调试器占用）".to_string()
    } else if !ok_enum {
        "SymEnumSymbols 调用失败（已检查 PDB 路径）".to_string()
    } else {
        format!("扫描完成：过滤后 {total_matched} 条符号，其中核心 M2 目标 {core_matched} 条")
    };

    PdbScanReport {
        scanned: true,
        main_pdb_exists,
        engine_pdb_exists,
        total_matched,
        core_matched,
        sample_symbols,
        core_symbols,
        status,
    }
}

/// Dynamic RVA resolver backed by local `CraftWorld_steam.pdb` (never bundled/committed).
/// Matches exact C++ symbol names and returns `(name, rva)` pairs; callers keep hardcoded
/// defaults whenever the PDB is absent or a symbol is not found.
static RESOLVE_TARGETS: &[&str] = &[
    "Game::GetInstance",
    "CharLevels::GetInstance",
    "Game::SetMana",
    "CharLevels::AddExp",
    "DayTime::Update",
    "DayTime::SetCurrentDayTime",
    "MPortal::Close",
    "Worker::OnAttack",
    "BattleEntity::OnAttack",
    "Creature::OnAttack",
    "DigMachineEntity::UpdateBuild",
    "DigMachineEntity::UseMana",
    "World::GetResourceCount",
    "World::GetResourcePtr",
    "World::ChangeResourceCount",
    "Houses::CalcBBox",
    "Houses::GetValidHouseByPos",
    "AlienDroneLogic::GetRandomBBoxSurfaceCells",
    "AlienDroneLogic::Update",
    "CannonBall::Update",
    "OrbitalMissile::Update",
    "LaserMissile::Update",
    "FastPanelDialog::RefreshGameSpeed",
    "BaseMob::OnAttack",
    "Cheat::DrawHouses",
];

static RESOLVED_ACC: Mutex<Vec<(&'static str, usize)>> = Mutex::new(Vec::new());
static RESOLVE_BASE: Mutex<u64> = Mutex::new(0);

unsafe extern "system" fn resolve_cb(
    p_sym_info: *const SYMBOL_INFO,
    _symbol_size: u32,
    _user_context: *const c_void,
) -> i32 {
    if p_sym_info.is_null() {
        return 1;
    }
    let info = &*p_sym_info;
    let name_len = info.NameLen as usize;
    if name_len == 0 || name_len > 200 {
        return 1;
    }
    let bytes = std::slice::from_raw_parts(info.Name.as_ptr() as *const u8, name_len);
    let Ok(name) = std::str::from_utf8(bytes) else {
        return 1;
    };
    if let Some(&canon) = RESOLVE_TARGETS.iter().find(|&&t| t == name) {
        let base = RESOLVE_BASE.lock().map(|g| *g).unwrap_or(0);
        if info.Address > base {
            let rva = (info.Address - base) as usize;
            if let Ok(mut list) = RESOLVED_ACC.lock() {
                if !list.iter().any(|(k, _)| *k == canon) {
                    list.push((canon, rva));
                }
            }
        }
    }
    1
}

/// Resolve core & advanced RVAs from local `CraftWorld_steam.pdb`.
/// Returns `(resolved_pairs, status_summary)`. Never panics if PDB is absent.
pub fn resolve_rvas_from_pdb() -> (Vec<(&'static str, usize)>, String) {
    let (main_pdb, _) = check_pdb_files();
    if !main_pdb {
        return (
            Vec::new(),
            "无 PDB，使用内置 RVA 表回退".to_string(),
        );
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_string_lossy().to_string()))
        .unwrap_or_default();
    let search_path = std::ffi::CString::new(exe_dir).unwrap_or_default();
    if let Ok(mut list) = RESOLVED_ACC.lock() {
        list.clear();
    }
    let ok = unsafe {
        let base = GetModuleHandleA(std::ptr::null()) as u64;
        if let Ok(mut b) = RESOLVE_BASE.lock() {
            *b = base;
        }
        let proc_h = GetCurrentProcess();
        SymSetOptions(SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS);
        if SymInitialize(proc_h, search_path.as_ptr() as *const u8, 1) == 0 {
            false
        } else {
            let mask = b"*\0";
            let en = SymEnumSymbols(proc_h, base, mask.as_ptr(), Some(resolve_cb), std::ptr::null());
            SymCleanup(proc_h);
            en != 0
        }
    };
    let pairs = RESOLVED_ACC.lock().map(|g| g.clone()).unwrap_or_default();
    let status = if ok && !pairs.is_empty() {
        format!("PDB 已校准 {}/{} 个 RVA", pairs.len(), RESOLVE_TARGETS.len())
    } else {
        "PDB 校准未命中，回退内置 RVA 表".to_string()
    };
    (pairs, status)
}
