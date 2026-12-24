use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Debug)]
pub struct SaveFileInfo {
    pub path: PathBuf,
    pub slot_name: String,
    pub level_cn: String,
    pub nonzero_count: usize,
    pub mtime_secs: u64,
    pub has_orig_backup: bool,
}

impl SaveFileInfo {
    pub fn display_text(&self) -> String {
        let bak = if self.has_orig_backup { "已备份" } else { "未备份" };
        let fname = self
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("?");
        format!(
            "[{}] {} — {} (库存{}种 | {})",
            self.slot_name, fname, self.level_cn, self.nonzero_count, bak
        )
    }
}

#[derive(Clone, Debug)]
pub struct SaveItemRecord {
    pub item_id: String,
    pub count: u32,
    pub count_offset: usize,
    pub flags_offset: usize,
}

#[derive(Clone, Debug)]
pub struct DwarfRecord {
    pub index: usize,
    pub creature_type: String,
    pub gender_cn: &'static str,
    pub offset: usize,
    pub slots_primary: Vec<String>,
    pub slots_secondary: Vec<String>,
    pub hp: f32,
    pub satiety: f32,
    pub skills: Vec<String>,
}

pub fn default_saves_root() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.is_empty() {
            return PathBuf::from(appdata)
                .join("dekovir")
                .join("crafttheworld")
                .join("saves");
        }
    }
    PathBuf::from(".")
}

fn friendly_level_name(raw: &str) -> String {
    let low = raw.to_lowercase();
    let pairs = [
        ("dlc_temples", "神庙 DLC"),
        ("two_fortress", "双堡 DLC"),
        ("lonely_mountain", "孤山 DLC"),
        ("wonderwood", "奇境 DLC"),
        ("primalcraft", "原始世界 DLC"),
        ("underground", "地下世界"),
        ("desert", "沙漠世界"),
        ("winter", "寒冬世界"),
        ("forest", "森林世界"),
        ("usual_medium", "森林世界"),
        ("usual_cold", "寒冬世界"),
        ("usual_desert", "沙漠世界"),
    ];
    for (k, cn) in pairs {
        if low.contains(k) {
            return cn.to_string();
        }
    }
    if raw.is_empty() {
        "未知世界".to_string()
    } else {
        raw.to_string()
    }
}

fn read_u32_le(data: &[u8], off: usize) -> Option<u32> {
    let bytes = data.get(off..off + 4)?;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn read_f32_le(data: &[u8], off: usize) -> Option<f32> {
    let bytes = data.get(off..off + 4)?;
    Some(f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn read_len_str(data: &[u8], off: usize) -> Option<(String, usize)> {
    let slen = read_u32_le(data, off)? as usize;
    if slen < 1 || slen > 80 || off + 4 + slen > data.len() {
        return None;
    }
    let raw = &data[off + 4..off + 4 + slen];
    if *raw.last()? != 0 {
        return None;
    }
    let s = std::str::from_utf8(&raw[..raw.len() - 1]).ok()?;
    if !s.is_ascii() {
        return None;
    }
    Some((s.to_string(), off + 4 + slen))
}

fn find_bytes(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from + needle.len() > hay.len() {
        return None;
    }
    hay[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|i| from + i)
}

fn make_len_needle(s: &str) -> Vec<u8> {
    let mut v = Vec::with_capacity(4 + s.len() + 1);
    v.extend_from_slice(&((s.len() + 1) as u32).to_le_bytes());
    v.extend_from_slice(s.as_bytes());
    v.push(0);
    v
}

fn find_inventory_header(data: &[u8]) -> Result<(usize, usize), String> {
    let dirt = make_len_needle("dirt");
    let sand = make_len_needle("sand");
    let mut pos = 0;
    while let Some(idx) = find_bytes(data, &dirt, pos) {
        if idx >= 4 {
            if let Some(cnt) = read_u32_le(data, idx - 4) {
                let c = cnt as usize;
                let sand_off = idx + dirt.len() + 14;
                if (100..=20_000).contains(&c)
                    && sand_off + sand.len() <= data.len()
                    && &data[sand_off..sand_off + sand.len()] == sand.as_slice()
                {
                    return Ok((idx, c));
                }
            }
        }
        pos = idx + 1;
    }
    Err("未在存档中找到资源库存段".to_string())
}

pub fn orig_backup_path(sav_path: &Path) -> PathBuf {
    let name = sav_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("save.sav");
    sav_path.with_file_name(format!("{name}.ctwzh_orig"))
}

pub fn parse_save_inventory(sav_path: &Path) -> Result<(SaveFileInfo, Vec<SaveItemRecord>), String> {
    let data = fs::read(sav_path).map_err(|e| format!("读取存档失败: {e}"))?;
    let level_raw = read_len_str(&data, 12).map(|(s, _)| s).unwrap_or_default();
    let (start_off, arr_count) = find_inventory_header(&data)?;

    let mut records = Vec::with_capacity(arr_count);
    let mut cur = start_off;
    for _ in 0..arr_count {
        let (name, after_name) =
            read_len_str(&data, cur).ok_or_else(|| format!("存档资源段格式异常 offset={cur}"))?;
        let count_off = after_name;
        let flags_off = count_off + 4;
        if flags_off + 10 > data.len() {
            return Err("存档资源段意外截断".to_string());
        }
        let count = read_u32_le(&data, count_off).unwrap_or(0);
        records.push(SaveItemRecord {
            item_id: name,
            count,
            count_offset: count_off,
            flags_offset: flags_off,
        });
        cur = flags_off + 10;
    }

    let mtime_secs = fs::metadata(sav_path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let slot_name = sav_path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("saves")
        .to_string();
    let nonzero_count = records.iter().filter(|r| r.count > 0).count();
    let info = SaveFileInfo {
        has_orig_backup: orig_backup_path(sav_path).is_file(),
        path: sav_path.to_path_buf(),
        slot_name,
        level_cn: friendly_level_name(&level_raw),
        nonzero_count,
        mtime_secs,
    };
    Ok((info, records))
}

pub fn scan_save_files() -> Vec<SaveFileInfo> {
    let root = default_saves_root();
    if !root.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().and_then(|e| e.to_str()) == Some("sav") {
                if let Ok((info, _)) = parse_save_inventory(&p) {
                    out.push(info);
                }
            }
        }
    }
    out.sort_by(|a, b| b.mtime_secs.cmp(&a.mtime_secs));
    out
}

pub fn save_inventory_changes(sav_path: &Path, updates: &HashMap<String, u32>) -> Result<usize, String> {
    if updates.is_empty() {
        return Ok(0);
    }
    let (_info, records) = parse_save_inventory(sav_path)?;
    let rec_map: HashMap<&str, &SaveItemRecord> =
        records.iter().map(|r| (r.item_id.as_str(), r)).collect();

    let mut buf = fs::read(sav_path).map_err(|e| format!("读取存档失败: {e}"))?;
    let orig_len = buf.len();
    let mut changed = 0usize;

    for (item_id, &new_qty) in updates {
        if let Some(rec) = rec_map.get(item_id.as_str()) {
            let clamped = new_qty.min(99_999_999);
            if clamped == rec.count {
                continue;
            }
            buf[rec.count_offset..rec.count_offset + 4].copy_from_slice(&clamped.to_le_bytes());
            if rec.count == 0 && clamped > 0 {
                buf[rec.flags_offset] = 0;
                buf[rec.flags_offset + 1] = 0;
            }
            changed += 1;
        }
    }

    if changed == 0 {
        return Ok(0);
    }
    if buf.len() != orig_len {
        return Err("存档大小异常变化，已中止写入".to_string());
    }
    let (_, arr_count) = find_inventory_header(&buf)?;
    if arr_count != records.len() {
        return Err("存档数组长度校验失败，已中止写入".to_string());
    }

    let bak = orig_backup_path(sav_path);
    if !bak.is_file() {
        fs::copy(sav_path, &bak).map_err(|e| format!("备份原存档失败: {e}"))?;
    }

    let name = sav_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("save.sav");
    let tmp = sav_path.with_file_name(format!("{name}.ctwzh_tmp"));
    fs::write(&tmp, &buf).map_err(|e| format!("写入临时存档失败: {e}"))?;
    if let Err(e) = parse_save_inventory(&tmp) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("写后校验失败，已中止: {e}"));
    }
    fs::rename(&tmp, sav_path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("覆盖存档失败: {e}")
    })?;
    Ok(changed)
}

pub fn restore_save_backup(sav_path: &Path) -> Result<bool, String> {
    let bak = orig_backup_path(sav_path);
    if !bak.is_file() {
        return Ok(false);
    }
    fs::copy(&bak, sav_path).map_err(|e| format!("还原存档失败: {e}"))?;
    Ok(true)
}

pub fn parse_save_dwarves(sav_path: &Path) -> Result<Vec<DwarfRecord>, String> {
    let data = fs::read(sav_path).map_err(|e| format!("读取存档失败: {e}"))?;
    let known_skills = [
        "logger",
        "miner",
        "fisher",
        "swordsman",
        "archer",
        "cook",
        "smith",
        "carpenter",
        "mage",
        "miller",
        "hunter",
        "climber",
        "swimmer",
        "stonecutter",
    ];
    let mut found = Vec::new();
    for (tag, gender_cn) in [("worker", "男矮人"), ("worker_female", "女矮人")] {
        let needle = make_len_needle(tag);
        let mut pos = 0;
        while let Some(idx) = find_bytes(&data, &needle, pos) {
            let p = idx + needle.len();
            if read_u32_le(&data, p + 20) == Some(8) {
                let mut cur = p + 24;
                let mut slots = Vec::with_capacity(16);
                let mut ok = true;
                for _ in 0..16 {
                    if let Some((s, ncur)) = read_len_str(&data, cur) {
                        slots.push(s);
                        cur = ncur;
                    } else {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    let end = (cur + 1500).min(data.len());
                    let win = &data[cur..end];
                    let mut skills = Vec::new();
                    let mut hp = 10.0f32;
                    let mut sat = 10.0f32;
                    for sk in known_skills {
                        let sn = make_len_needle(sk);
                        if let Some(si) = find_bytes(win, &sn, 0) {
                            skills.push(sk.to_string());
                            if si >= 8 {
                                if let (Some(h), Some(s)) = (read_f32_le(win, si - 8), read_f32_le(win, si - 4)) {
                                    if h > 0.0 && h <= 10_000.0 && (0.0..=10_000.0).contains(&s) {
                                        hp = h;
                                        sat = s;
                                    }
                                }
                            }
                        }
                    }
                    found.push(DwarfRecord {
                        index: 0,
                        creature_type: tag.to_string(),
                        gender_cn,
                        offset: idx,
                        slots_primary: slots[..8].to_vec(),
                        slots_secondary: slots[8..].to_vec(),
                        hp: (hp * 10.0).round() / 10.0,
                        satiety: (sat * 10.0).round() / 10.0,
                        skills,
                    });
                }
            }
            pos = idx + 1;
        }
    }
    found.sort_by_key(|d| d.offset);
    for (i, d) in found.iter_mut().enumerate() {
        d.index = i + 1;
    }
    Ok(found)
}
