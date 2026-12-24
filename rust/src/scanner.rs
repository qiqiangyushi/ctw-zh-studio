use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct GameInstall {
    pub path: PathBuf,
    pub source: String,
    pub has_data_dir: bool,
    pub has_main_pak: bool,
    pub has_backup: bool,
    pub exe_size: u64,
}

impl GameInstall {
    pub fn mode_label(&self) -> &'static str {
        match (self.has_data_dir, self.has_main_pak) {
            (true, true) => "散装 data + main.pak",
            (true, false) => "散装 data",
            (false, true) => "打包 main.pak",
            (false, false) => "未找到 data",
        }
    }

    pub fn backup_label(&self) -> &'static str {
        if self.has_backup { "已备份" } else { "未备份" }
    }

    pub fn display_text(&self) -> String {
        let mb = self.exe_size as f64 / (1024.0 * 1024.0);
        format!(
            "[{}] {}  ({} | {} | {:.1}MB)",
            self.source,
            self.path.display(),
            self.mode_label(),
            self.backup_label(),
            mb
        )
    }
}

pub fn is_ctw_data_dir(data_dir: &Path) -> bool {
    if !data_dir.is_dir() {
        return false;
    }
    let markers = [
        "blocks.xml",
        "creatures.xml",
        "exp.xml",
        "recipes.xml",
        "char_levels.txt",
    ];
    let hits = markers
        .iter()
        .filter(|m| data_dir.join(m).is_file())
        .count();
    hits >= 2
}

pub fn inspect_install(path: &Path, source: &str) -> Option<GameInstall> {
    if !path.is_dir() {
        return None;
    }
    let p = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    // Strip Windows verbatim prefix \\?\ for clean display
    let clean = strip_verbatim(p);
    let exe = clean.join("CraftWorld.exe");
    let data_dir = clean.join("data");
    let main_pak = clean.join("main.pak");

    let valid_data = is_ctw_data_dir(&data_dir);
    let valid_pak = main_pak.is_file();
    if !exe.is_file() || (!valid_data && !valid_pak) {
        return None;
    }
    let exe_size = fs::metadata(&exe).map(|m| m.len()).unwrap_or(0);
    Some(GameInstall {
        has_backup: clean.join("data_backup_orig").is_dir(),
        path: clean,
        source: source.to_string(),
        has_data_dir: valid_data,
        has_main_pak: valid_pak,
        exe_size,
    })
}

fn strip_verbatim(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p
    }
}

#[cfg(windows)]
fn steam_roots_from_registry() -> Vec<PathBuf> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;

    let mut roots = Vec::new();
    let specs = [
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Valve\Steam", "InstallPath"),
        (HKEY_CURRENT_USER, r"SOFTWARE\Valve\Steam", "SteamPath"),
    ];
    for (hive, sub, val) in specs {
        if let Ok(key) = RegKey::predef(hive).open_subkey(sub) {
            if let Ok(s) = key.get_value::<String, _>(val) {
                let p = PathBuf::from(s);
                if p.is_dir() && !roots.contains(&p) {
                    roots.push(p);
                }
            }
        }
    }
    roots
}

#[cfg(not(windows))]
fn steam_roots_from_registry() -> Vec<PathBuf> {
    Vec::new()
}

fn fixed_drives() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for c in b'A'..=b'Z' {
        let p = PathBuf::from(format!("{}:\\", c as char));
        if p.exists() {
            out.push(p);
        }
    }
    out
}

fn parse_library_folders(vdf: &Path) -> Vec<PathBuf> {
    let mut libs = Vec::new();
    let Ok(txt) = fs::read_to_string(vdf) else {
        return libs;
    };
    let Ok(re) = regex::Regex::new(r#""path"\s*"([^"]+)""#) else {
        return libs;
    };
    for cap in re.captures_iter(&txt) {
        let raw = cap[1].replace("\\\\", "\\");
        let p = PathBuf::from(raw);
        if p.is_dir() && !libs.contains(&p) {
            libs.push(p);
        }
    }
    libs
}

pub fn scan_game_installs(deep_scan: bool) -> Vec<GameInstall> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();

    let mut try_add = |cand: PathBuf, src: &str| {
        if let Some(inst) = inspect_install(&cand, src) {
            let key = inst.path.to_string_lossy().to_lowercase();
            if seen.insert(key) {
                found.push(inst);
            }
        }
    };

    let mut steam_roots = steam_roots_from_registry();
    let drives = fixed_drives();
    for d in &drives {
        for rel in [
            "Steam",
            r"Program Files (x86)\Steam",
            r"Program Files\Steam",
            r"Games\Steam",
        ] {
            let p = d.join(rel);
            if p.is_dir() && !steam_roots.contains(&p) {
                steam_roots.push(p);
            }
        }
    }

    let mut all_libs = Vec::new();
    for sr in steam_roots {
        if !all_libs.contains(&sr) {
            all_libs.push(sr.clone());
        }
        for vdf in [
            sr.join("steamapps").join("libraryfolders.vdf"),
            sr.join("config").join("libraryfolders.vdf"),
        ] {
            for lib in parse_library_folders(&vdf) {
                if !all_libs.contains(&lib) {
                    all_libs.push(lib);
                }
            }
        }
    }

    for lib in all_libs {
        try_add(lib.join("steamapps").join("common").join("CraftTheWorld"), "Steam");
        try_add(lib.join("steamapps").join("common").join("Craft The World"), "Steam");
    }

    let skip: HashSet<&str> = [
        "windows",
        "programdata",
        "$recycle.bin",
        "system volume information",
        "recovery",
        "perflogs",
        "node_modules",
        ".git",
        ".vscode",
        ".idea",
        "appdata",
        "winsxs",
        "drivers",
        "packages",
        "caches",
        "cache",
    ]
    .into_iter()
    .collect();

    for d in &drives {
        for name in ["CraftTheWorld", "Craft The World"] {
            try_add(d.join(name), "本地");
            try_add(d.join("Games").join(name), "本地");
        }
        if deep_scan {
            let mut stack = vec![(d.clone(), 0usize)];
            while let Some((cur, depth)) = stack.pop() {
                if depth > 4 {
                    continue;
                }
                let Ok(rd) = fs::read_dir(&cur) else {
                    continue;
                };
                for ent in rd.flatten() {
                    let p = ent.path();
                    if !p.is_dir() {
                        continue;
                    }
                    let el = ent.file_name().to_string_lossy().to_lowercase();
                    if el.starts_with('$') || skip.contains(el.as_str()) {
                        continue;
                    }
                    if el == "crafttheworld"
                        || el == "craft the world"
                        || p.join("CraftWorld.exe").is_file()
                    {
                        try_add(p, "扫描");
                        continue;
                    }
                    if depth < 4 {
                        stack.push((p, depth + 1));
                    }
                }
            }
        }
    }

    found
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<usize, String> {
    fs::create_dir_all(dst).map_err(|e| format!("创建目录失败 {}: {e}", dst.display()))?;
    let mut count = 0;
    let rd = fs::read_dir(src).map_err(|e| format!("读取目录失败 {}: {e}", src.display()))?;
    for ent in rd.flatten() {
        let sp = ent.path();
        let dp = dst.join(ent.file_name());
        if sp.is_dir() {
            count += copy_dir_recursive(&sp, &dp)?;
        } else if sp.is_file() {
            fs::copy(&sp, &dp).map_err(|e| format!("复制文件失败 {}: {e}", sp.display()))?;
            count += 1;
        }
    }
    Ok(count)
}

pub fn ensure_backups(game_dir: &Path, logs: &mut Vec<String>) -> Result<(), String> {
    let data_dir = game_dir.join("data");
    let data_bak = game_dir.join("data_backup_orig");
    if data_dir.is_dir() && !data_bak.is_dir() {
        logs.push(format!("正在创建 data 原始备份 -> {}", data_bak.display()));
        let n = copy_dir_recursive(&data_dir, &data_bak)?;
        logs.push(format!("data 原始备份完成（共 {n} 个文件）。"));
    }

    let extras = game_dir.join("extras_backup_orig");
    let scripts_dir = game_dir.join("scripts");
    let scripts_bak = extras.join("scripts");
    if scripts_dir.is_dir() && !scripts_bak.is_dir() {
        fs::create_dir_all(&scripts_bak).map_err(|e| e.to_string())?;
        if let Ok(rd) = fs::read_dir(&scripts_dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.extension().and_then(|e| e.to_str()) == Some("lua") {
                    let _ = fs::copy(&p, scripts_bak.join(ent.file_name()));
                }
            }
        }
        logs.push("已备份 scripts/*.lua。".to_string());
    }

    let skills = game_dir.join("lang").join("Chinese").join("data").join("skills.xml");
    let skills_bak = extras.join("lang_Chinese_data").join("skills.xml");
    if skills.is_file() && !skills_bak.is_file() {
        if let Some(parent) = skills_bak.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::copy(&skills, &skills_bak).map_err(|e| e.to_string())?;
        logs.push("已备份 lang/Chinese/data/skills.xml。".to_string());
    }
    Ok(())
}

pub fn unpack_main_pak(game_dir: &Path, logs: &mut Vec<String>) -> Result<(), String> {
    let pak = game_dir.join("main.pak");
    if !pak.is_file() {
        return Err("未找到 main.pak，无需解包。".to_string());
    }
    let bak = game_dir.join("main.pak.bak");
    if !bak.is_file() {
        logs.push(format!("正在备份 main.pak -> {}", bak.display()));
        fs::copy(&pak, &bak).map_err(|e| e.to_string())?;
    }
    logs.push("正在解包 main.pak ...".to_string());
    let file = fs::File::open(&pak).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("无法读取 main.pak: {e}"))?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let out_path = game_dir.join(rel);
        if entry.is_dir() {
            let _ = fs::create_dir_all(&out_path);
        } else {
            if let Some(parent) = out_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let mut out = fs::File::create(&out_path).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
        }
    }
    let disabled = game_dir.join("main.pak.disabled");
    let _ = fs::remove_file(&disabled);
    fs::rename(&pak, &disabled).map_err(|e| e.to_string())?;
    logs.push("解包完成，已将原 main.pak 重命名为 main.pak.disabled。".to_string());
    Ok(())
}

pub fn restore_all_backups(game_dir: &Path, logs: &mut Vec<String>) -> Result<bool, String> {
    let mut any = false;
    let data_bak = game_dir.join("data_backup_orig");
    if data_bak.is_dir() {
        let n = copy_dir_recursive(&data_bak, &game_dir.join("data"))?;
        logs.push(format!("已从 data_backup_orig 还原 data/（{n} 个文件）。"));
        any = true;
    }
    let extras = game_dir.join("extras_backup_orig");
    let sbak = extras.join("scripts");
    if sbak.is_dir() {
        let _ = copy_dir_recursive(&sbak, &game_dir.join("scripts"));
        logs.push("已还原 scripts/*.lua。".to_string());
        any = true;
    }
    let skill_bak = extras.join("lang_Chinese_data").join("skills.xml");
    if skill_bak.is_file() {
        let dst = game_dir.join("lang").join("Chinese").join("data").join("skills.xml");
        if let Some(parent) = dst.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::copy(&skill_bak, &dst);
        logs.push("已还原 lang/Chinese/data/skills.xml。".to_string());
        any = true;
    }
    let pak_dis = game_dir.join("main.pak.disabled");
    let pak = game_dir.join("main.pak");
    if pak_dis.is_file() && !pak.is_file() {
        let _ = fs::rename(&pak_dis, &pak);
        logs.push("已恢复 main.pak。".to_string());
        any = true;
    }
    Ok(any)
}
