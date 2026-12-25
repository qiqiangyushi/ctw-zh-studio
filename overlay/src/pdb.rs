use std::ffi::c_void;
use std::fs::{self, OpenOptions};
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
    pub sample_symbols: Vec<String>,
    pub status: String,
}

static SCAN_ACC: Mutex<Vec<String>> = Mutex::new(Vec::new());
static SCAN_COUNT: Mutex<usize> = Mutex::new(0);

const KEYWORDS: &[&str] = &[
    "Creature",
    "Worker",
    "Dwarf",
    "Hero",
    "Healt",
    "Health",
    "Satiety",
    "WalkSpeed",
    "Inventory",
    "Mana",
    "Portal",
];

fn is_interesting_symbol(name: &str) -> bool {
    // Keep only compact C++/engine method symbols matching our target keywords
    if name.len() < 4 || name.len() > 140 {
        return false;
    }
    let low = name.to_ascii_lowercase();
    for kw in KEYWORDS {
        if low.contains(&kw.to_ascii_lowercase()) {
            return true;
        }
    }
    false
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
    if is_interesting_symbol(&name) {
        if let Ok(mut cnt) = SCAN_COUNT.lock() {
            *cnt += 1;
        }
        if let Ok(mut list) = SCAN_ACC.lock() {
            if list.len() < 80 {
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

pub fn scan_game_symbols() -> PdbScanReport {
    let (main_pdb_exists, engine_pdb_exists) = check_pdb_files();
    if let Ok(mut list) = SCAN_ACC.lock() {
        list.clear();
    }
    if let Ok(mut cnt) = SCAN_COUNT.lock() {
        *cnt = 0;
    }

    if !main_pdb_exists && !engine_pdb_exists {
        return PdbScanReport {
            scanned: true,
            main_pdb_exists,
            engine_pdb_exists,
            total_matched: 0,
            sample_symbols: Vec::new(),
            status: "未检测到 PDB 文件（请确认游戏根目录含 CraftWorld_steam.pdb）".to_string(),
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
    let sample_symbols = SCAN_ACC.lock().map(|g| g.clone()).unwrap_or_default();

    // Persist discovered symbols for M2 live memory hooking
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let out_p = dir.join("ctw_zh_overlay_symbols.txt");
            if let Ok(mut f) = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&out_p)
            {
                let _ = writeln!(f, "# CTW-ZH Overlay PDB Scan (matched={total_matched})");
                for line in &sample_symbols {
                    let _ = writeln!(f, "{line}");
                }
            }
            let _ = fs::metadata(&out_p);
        }
    }

    let status = if !ok_init {
        "SymInitialize 失败（可能已被其他调试器占用）".to_string()
    } else if !ok_enum {
        "SymEnumSymbols 调用失败（已检查 PDB 路径）".to_string()
    } else {
        format!("扫描完成：命中 {total_matched} 条候选符号（已写入 ctw_zh_overlay_symbols.txt）")
    };

    PdbScanReport {
        scanned: true,
        main_pdb_exists,
        engine_pdb_exists,
        total_matched,
        sample_symbols,
        status,
    }
}
