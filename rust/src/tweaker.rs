use std::collections::HashMap;
use std::fs;
use std::path::Path;

use regex::Regex;

use crate::annotator::{annotate_xml_text, load_ru_zh_dict};
use crate::catalog::LocaleDicts;
use crate::scanner::ensure_backups;

pub const EXP_ITEMS: &[(&str, &str)] = &[
    ("crash_block", "挖掘方块"),
    ("dig_inclusion", "挖掘矿脉/内含物"),
    ("new_recipe", "发现新配方"),
    ("kill_animal", "击杀动物"),
    ("kill_monster", "击杀怪物"),
    ("craft_recipe", "合成配方"),
    ("build_block", "建造方块"),
];

pub const WORKER_PARAMS: &[(&str, &str)] = &[
    ("healt", "生命值"),
    ("satiety", "饱食度"),
    ("walk_speed", "行走速度 (建议≤2倍)"),
    ("climbs_speed", "爬墙速度 (建议≤2倍)"),
    ("climbs_ladder_speed", "爬梯速度 (建议≤2倍)"),
    ("capacity", "背包/搬运容量"),
    ("attack", "空手攻击力"),
    ("fall_height", "无伤摔落高度(格)"),
];

pub const WORLD_PARAMS: &[(&str, &str)] = &[
    ("DayTime", "白天时长(秒)"),
    ("NightTime", "夜晚时长(秒)"),
    ("ManaRestoreTime", "回1点法力耗时(秒)"),
    ("DefaultMagicPortalTime", "魔法传送门时长(秒)"),
    ("HealtRestoreTime", "回1点生命耗时(秒)"),
    ("SatietyDecrement", "空闲饱食衰减(秒)"),
    ("SatietyDecrementRun", "工作饱食衰减(秒)"),
    ("DirectControlSpeedRatio", "直控矮人移速倍率"),
    ("HouseMinArea", "房屋最小面积(格)"),
    ("HouseTotemRadius", "图腾作用半径(格)"),
    ("AutoSaveTime", "自动存档间隔(秒)"),
    ("MaxInSeqDigCount", "连续挖掘最大格数"),
    ("LiftCapacity", "电梯载重/人数"),
];

pub const SKILL_KEYS: &[(&str, &str)] = &[
    ("logger", "伐木"),
    ("miner", "采矿"),
    ("fisher", "钓鱼"),
    ("swordsman", "战斗"),
    ("archer", "射击"),
    ("cook", "烹饪"),
    ("smith", "锻造"),
    ("carpenter", "木工"),
    ("mage", "法师"),
    ("miller", "碾磨"),
    ("hunter", "狩猎"),
    ("climber", "攀爬"),
    ("swimmer", "游泳"),
    ("stonecutter", "石匠"),
];

pub const DIFF_LABELS: &[&str] = &[
    "极易 (0)",
    "简单 (1)",
    "普通 (2)",
    "困难 (3)",
    "极难 (4)",
    "噩梦 (5)",
];

pub const FAST_LEVELS_2_15: &[(u32, &str)] = &[
    (2, "10"),
    (3, "50"),
    (4, "125"),
    (5, "250"),
    (6, "500"),
    (7, "600"),
    (8, "700"),
    (9, "800"),
    (10, "900"),
    (11, "1000"),
    (12, "1100"),
    (13, "1200"),
    (14, "1500"),
    (15, "1600"),
];

fn read_utf8(path: &Path) -> Result<String, String> {
    let raw = fs::read(path).map_err(|e| format!("读取失败 {}: {e}", path.display()))?;
    let s = if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        &raw[3..]
    } else {
        &raw
    };
    Ok(String::from_utf8_lossy(s).to_string())
}

fn write_utf8_norm(path: &Path, text: &str) -> Result<(), String> {
    let hdr_re = Regex::new(r#"(?i)(<\?xml[^>]*?encoding=["'])windows-1251(["'])"#).unwrap();
    let out = hdr_re.replace(text, "${1}utf-8${2}");
    fs::write(path, out.as_bytes()).map_err(|e| format!("写入失败 {}: {e}", path.display()))
}

// ---------- exp.xml ----------
pub fn read_exp(game_dir: &Path) -> HashMap<String, (String, String)> {
    let mut out = HashMap::new();
    let Ok(txt) = read_utf8(&game_dir.join("data").join("exp.xml")) else {
        return out;
    };
    let re = Regex::new(r#"<exp\s+[^>]*cmd="([^"]+)"[^>]*first="([^"]+)"[^>]*value="([^"]+)""#).unwrap();
    for cap in re.captures_iter(&txt) {
        out.insert(cap[1].to_string(), (cap[2].to_string(), cap[3].to_string()));
    }
    out
}

pub fn save_exp(game_dir: &Path, vals: &HashMap<String, (String, String)>) -> Result<(), String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;
    let p = game_dir.join("data").join("exp.xml");
    let mut txt = read_utf8(&p)?;
    for (cmd, (f, v)) in vals {
        let pat = format!(r#"(<exp\s+[^>]*cmd="{}"[^>]*?)(/?>)"#, regex::escape(cmd));
        let re = Regex::new(&pat).unwrap();
        let re_f = Regex::new(r#"first="[^"]*""#).unwrap();
        let re_v = Regex::new(r#"value="[^"]*""#).unwrap();
        txt = re
            .replace(&txt, |caps: &regex::Captures| {
                let mut t = caps[1].to_string();
                t = re_f.replace(&t, format!(r#"first="{f}""#)).to_string();
                t = re_v.replace(&t, format!(r#"value="{v}""#)).to_string();
                format!("{t}{}", &caps[2])
            })
            .to_string();
    }
    write_utf8_norm(&p, &txt)
}

// ---------- char_levels.txt ----------
pub fn read_levels(game_dir: &Path) -> Vec<(u32, String, String)> {
    let mut out = Vec::new();
    let Ok(txt) = read_utf8(&game_dir.join("data").join("char_levels.txt")) else {
        return out;
    };
    for line in txt.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 3 {
            if let Ok(lv) = parts[0].parse::<u32>() {
                out.push((lv, parts[1].to_string(), parts[2].to_string()));
            }
        }
    }
    out
}

pub fn save_levels(game_dir: &Path, rows: &[(u32, String, String)]) -> Result<(), String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;
    let lines: Vec<String> = rows
        .iter()
        .map(|(lv, e, c)| format!("{lv} {e} {c}"))
        .collect();
    fs::write(
        game_dir.join("data").join("char_levels.txt"),
        lines.join("\r\n"),
    )
    .map_err(|e| e.to_string())
}

pub fn read_levels_backup(game_dir: &Path) -> Result<Vec<(u32, String, String)>, String> {
    let p = game_dir.join("data_backup_orig").join("char_levels.txt");
    let txt = read_utf8(&p).map_err(|_| "未找到 data_backup_orig/char_levels.txt 备份文件".to_string())?;
    let mut out = Vec::new();
    for line in txt.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 3 {
            if let Ok(lv) = parts[0].parse::<u32>() {
                out.push((lv, parts[1].to_string(), parts[2].to_string()));
            }
        }
    }
    if out.is_empty() {
        return Err("备份文件 char_levels.txt 内容为空".to_string());
    }
    Ok(out)
}

fn scope_contains(scope: usize, lv: u32) -> bool {
    match scope {
        0 => (2..=15).contains(&lv),
        1 => (16..=50).contains(&lv),
        _ => lv >= 2,
    }
}

/// Validates strict monotonic increase: exp[i] > exp[i-1] for all levels after row 0.
/// Returns (row_index, level, reason).
pub fn validate_levels_strict(rows: &[(u32, String, String)]) -> Vec<(usize, u32, String)> {
    let mut issues = Vec::new();
    let mut prev: Option<u64> = None;
    for (i, (lv, exp_s, _)) in rows.iter().enumerate() {
        match exp_s.trim().parse::<u64>() {
            Ok(cur) => {
                if let Some(p) = prev {
                    if cur <= p {
                        issues.push((i, *lv, format!("需>{p}")));
                    }
                }
                prev = Some(cur);
            }
            Err(_) => {
                issues.push((i, *lv, "非正整数".to_string()));
            }
        }
    }
    issues
}

/// Generates a strictly increasing XP curve over the chosen range.
/// mode: 0 = linear (+step), 1 = geometric (×ratio), 2 = smooth power (start + step * k^1.5).
/// Returns (updated_in_scope, cascaded_after).
pub fn generate_increasing_curve(
    rows: &mut [(u32, String, String)],
    scope: usize,
    mode: usize,
    start_val: u64,
    param: f64,
    cascade_after: bool,
) -> (usize, usize) {
    let mut updated = 0usize;
    let mut cascaded = 0usize;
    let mut prev_exp: u64 = 0;
    let mut last_step: u64 = 1;
    let mut k: usize = 0;
    let mut base_start: u64 = start_val.max(1);
    let mut entered_scope = false;

    for (i, (lv, exp_s, _)) in rows.iter_mut().enumerate() {
        if i == 0 {
            prev_exp = exp_s.trim().parse::<u64>().unwrap_or(0);
            continue;
        }
        if scope_contains(scope, *lv) {
            entered_scope = true;
            let next = if k == 0 {
                let v = start_val.max(prev_exp.saturating_add(1));
                base_start = v;
                v
            } else {
                match mode {
                    0 => {
                        let step = param.round().max(1.0) as u64;
                        prev_exp.saturating_add(step)
                    }
                    1 => {
                        let ratio = param.max(1.01);
                        let raw = (prev_exp as f64) * ratio;
                        let r = raw.round();
                        if r.is_finite() && r > prev_exp as f64 && r < 9.0e15 {
                            r as u64
                        } else {
                            prev_exp.saturating_add(1)
                        }
                    }
                    _ => {
                        let step = param.max(1.0);
                        let delta = (step * (k as f64).powf(1.5)).round();
                        let cand = if delta.is_finite() && delta > 0.0 && delta < 9.0e15 {
                            base_start.saturating_add(delta as u64)
                        } else {
                            prev_exp.saturating_add(1)
                        };
                        cand.max(prev_exp.saturating_add(1))
                    }
                }
            };
            last_step = next.saturating_sub(prev_exp).max(1);
            *exp_s = next.to_string();
            prev_exp = next;
            k += 1;
            updated += 1;
        } else {
            let cur_opt = exp_s.trim().parse::<u64>().ok();
            if entered_scope && cascade_after {
                if cur_opt.map(|c| c <= prev_exp).unwrap_or(true) {
                    let next = prev_exp.saturating_add(last_step.max(1));
                    *exp_s = next.to_string();
                    prev_exp = next;
                    cascaded += 1;
                    continue;
                }
            }
            if let Some(c) = cur_opt {
                if c > prev_exp {
                    last_step = c.saturating_sub(prev_exp).max(1);
                }
                prev_exp = c;
            }
        }
    }
    (updated, cascaded)
}

/// Scales selected levels by `mult` while strictly preserving exp[i] > exp[i-1].
/// Returns (updated_in_scope, lifted_to_stay_monotonic).
pub fn scale_levels_strict(
    rows: &mut [(u32, String, String)],
    scope: usize,
    mult: f64,
    cascade_after: bool,
) -> (usize, usize) {
    let m = mult.max(0.0001);
    let mut updated = 0usize;
    let mut lifted = 0usize;
    let mut prev_exp: u64 = 0;
    let mut entered_scope = false;

    for (i, (lv, exp_s, _)) in rows.iter_mut().enumerate() {
        if i == 0 {
            prev_exp = exp_s.trim().parse::<u64>().unwrap_or(0);
            continue;
        }
        let cur_opt = exp_s.trim().parse::<u64>().ok();
        if scope_contains(scope, *lv) {
            entered_scope = true;
            let base = cur_opt.unwrap_or(prev_exp.saturating_add(1));
            let raw = ((base as f64) * m).round();
            let scaled = if raw.is_finite() && raw >= 1.0 && raw < 9.0e15 {
                raw as u64
            } else if raw >= 9.0e15 {
                prev_exp.saturating_add(1)
            } else {
                1
            };
            let next = scaled.max(prev_exp.saturating_add(1));
            if next > scaled {
                lifted += 1;
            }
            *exp_s = next.to_string();
            prev_exp = next;
            updated += 1;
        } else if entered_scope && cascade_after && cur_opt.map(|c| c <= prev_exp).unwrap_or(true) {
            let next = prev_exp.saturating_add(1);
            *exp_s = next.to_string();
            prev_exp = next;
            lifted += 1;
        } else if let Some(c) = cur_opt {
            prev_exp = c;
        }
    }
    (updated, lifted)
}

/// Repairs any invalid or non-increasing entries so exp[i] > exp[i-1] everywhere.
pub fn fix_levels_strict(rows: &mut [(u32, String, String)]) -> usize {
    let mut fixed = 0usize;
    let mut prev_exp: u64 = 0;
    for (i, (_, exp_s, _)) in rows.iter_mut().enumerate() {
        if i == 0 {
            match exp_s.trim().parse::<u64>() {
                Ok(v) => prev_exp = v,
                Err(_) => {
                    *exp_s = "0".to_string();
                    prev_exp = 0;
                    fixed += 1;
                }
            }
            continue;
        }
        let valid = exp_s.trim().parse::<u64>().ok().filter(|&v| v > prev_exp);
        if let Some(v) = valid {
            prev_exp = v;
        } else {
            let next = if prev_exp == 0 {
                10
            } else {
                let bump = ((prev_exp as f64) * 0.12).round().max(1.0) as u64;
                prev_exp.saturating_add(bump)
            };
            *exp_s = next.to_string();
            prev_exp = next;
            fixed += 1;
        }
    }
    fixed
}

/// Applies a playable strictly-increasing curve for all levels (lv 2..15 fast, lv 16+ gentle ×1.18).
pub fn apply_comfort_preset_all(rows: &mut [(u32, String, String)]) {
    let mut prev_exp: u64 = 0;
    for (i, (lv, exp_s, _)) in rows.iter_mut().enumerate() {
        if i == 0 {
            *exp_s = "0".to_string();
            prev_exp = 0;
            continue;
        }
        let next = if let Some((_, v)) = FAST_LEVELS_2_15.iter().find(|(l, _)| l == lv) {
            v.parse::<u64>().unwrap_or(prev_exp + 10)
        } else {
            let raw = ((prev_exp as f64) * 1.18).round();
            let cand = if raw.is_finite() && raw < 9.0e15 {
                raw as u64
            } else {
                prev_exp.saturating_add(100)
            };
            cand.max(prev_exp.saturating_add(100))
        };
        *exp_s = next.to_string();
        prev_exp = next;
    }
}

/// Appends `count` new levels continuing strictly upward using the selected curve mode.
pub fn append_levels_strict(
    rows: &mut Vec<(u32, String, String)>,
    count: u32,
    coef: &str,
    mode: usize,
    param: f64,
) {
    let coef_clean = if coef.trim().is_empty() { "2" } else { coef.trim() }.to_string();
    let mut prev_exp = rows
        .last()
        .and_then(|r| r.1.trim().parse::<u64>().ok())
        .unwrap_or(1000);
    let mut last_step = if rows.len() >= 2 {
        let p2 = rows[rows.len() - 2].1.trim().parse::<u64>().unwrap_or(0);
        prev_exp.saturating_sub(p2).max(1)
    } else {
        param.round().max(1.0) as u64
    };
    for _ in 0..count {
        let next_lv = rows.last().map(|r| r.0 + 1).unwrap_or(51);
        let next = match mode {
            0 => prev_exp.saturating_add(param.round().max(1.0) as u64),
            1 => {
                let ratio = param.max(1.01);
                let raw = ((prev_exp as f64) * ratio).round();
                if raw.is_finite() && raw > prev_exp as f64 && raw < 9.0e15 {
                    raw as u64
                } else {
                    prev_exp.saturating_add(1)
                }
            }
            _ => {
                let step = last_step.max(param.round().max(1.0) as u64);
                let bump = ((step as f64) * 1.08).round().max(1.0) as u64;
                last_step = bump;
                prev_exp.saturating_add(bump)
            }
        };
        prev_exp = next;
        rows.push((next_lv, next.to_string(), coef_clean.clone()));
    }
}

// ---------- creatures.xml -> worker & worker_female (Sisters in Arms DLC) ----------
fn creature_span(txt: &str, creature_name: &str) -> Result<(usize, usize), String> {
    let re = Regex::new(&format!(
        r#"<creature\s+name="{}"\s*>"#,
        regex::escape(creature_name)
    ))
    .unwrap();
    let m = re
        .find(txt)
        .ok_or_else(|| format!("未在 creatures.xml 找到 {creature_name} 定义"))?;
    let end = txt[m.end()..]
        .find("</creature>")
        .map(|i| m.end() + i)
        .ok_or_else(|| format!("{creature_name} 标签未闭合"))?;
    Ok((m.start(), end))
}

fn worker_span(txt: &str) -> Result<(usize, usize), String> {
    creature_span(txt, "worker")
}

fn apply_worker_vals_to_block(mut blk: String, vals: &HashMap<String, String>) -> String {
    for (k, v) in vals {
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        let re = Regex::new(&format!(r#"(<{}\s+value=")[^"]*("\s*/>)"#, regex::escape(k))).unwrap();
        blk = re.replace(&blk, format!("${{1}}{v}${{2}}")).to_string();
    }
    blk
}

pub fn read_worker_backup(game_dir: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let bak = game_dir.join("data_backup_orig").join("creatures.xml");
    if let Ok(txt) = read_utf8(&bak) {
        if let Ok((s, e)) = worker_span(&txt) {
            let blk = &txt[s..e];
            for (k, _) in WORKER_PARAMS {
                let re = Regex::new(&format!(r#"<{}\s+value="([^"]*)"\s*/>"#, regex::escape(k))).unwrap();
                if let Some(cap) = re.captures(blk) {
                    out.insert(k.to_string(), cap[1].to_string());
                }
            }
        }
    }
    // Fallback to known Steam CraftTheWorld defaults if backup doesn't exist yet
    for (k, def) in [
        ("healt", "10"),
        ("satiety", "10"),
        ("walk_speed", "105"),
        ("climbs_speed", "55"),
        ("climbs_ladder_speed", "80"),
        ("capacity", "3"),
        ("attack", "0.3"),
        ("fall_height", "3"),
    ] {
        out.entry(k.to_string()).or_insert_with(|| def.to_string());
    }
    out
}

pub fn read_worker(game_dir: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(txt) = read_utf8(&game_dir.join("data").join("creatures.xml")) else {
        return out;
    };
    let Ok((s, e)) = worker_span(&txt) else {
        return out;
    };
    let blk = &txt[s..e];
    for (k, _) in WORKER_PARAMS {
        let re = Regex::new(&format!(r#"<{}\s+value="([^"]*)"\s*/>"#, regex::escape(k))).unwrap();
        if let Some(cap) = re.captures(blk) {
            out.insert(k.to_string(), cap[1].to_string());
        }
    }
    out
}

pub fn save_worker(game_dir: &Path, vals: &HashMap<String, String>) -> Result<(), String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;
    let p = game_dir.join("data").join("creatures.xml");
    let txt = read_utf8(&p)?;
    let (s, e) = worker_span(&txt)?;
    let blk = apply_worker_vals_to_block(txt[s..e].to_string(), vals);
    let mut out = format!("{}{}{}", &txt[..s], blk, &txt[e..]);
    // Sync Sisters in Arms DLC female dwarf template (`worker_female`) when present
    if let Ok((fs, fe)) = creature_span(&out, "worker_female") {
        let fblk = apply_worker_vals_to_block(out[fs..fe].to_string(), vals);
        out = format!("{}{}{}", &out[..fs], fblk, &out[fe..]);
    }
    write_utf8_norm(&p, &out)
}

/// Sync dwarf stat overrides to all Heroes DLC heroes (`hero_*`) in `data/creatures_5.xml`.
pub fn save_heroes(game_dir: &Path, vals: &HashMap<String, String>) -> Result<usize, String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;
    let p = game_dir.join("data").join("creatures_5.xml");
    if !p.is_file() {
        return Err("未找到 data/creatures_5.xml（需要 Heroes 英雄 DLC）".to_string());
    }
    let txt = read_utf8(&p)?;
    let cranges = spell_comment_ranges(&txt);
    let open_re = Regex::new(r#"<creature\s+name="hero_[^"]+"[^>]*>"#).unwrap();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for m in open_re.find_iter(&txt) {
        if spell_in_comment(m.start(), &cranges) {
            continue;
        }
        if let Some(rel) = txt[m.end()..].find("</creature>") {
            spans.push((m.start(), m.end() + rel));
        }
    }
    if spans.is_empty() {
        return Ok(0);
    }
    let mut out = txt;
    let count = spans.len();
    for (s, e) in spans.into_iter().rev() {
        let blk = apply_worker_vals_to_block(out[s..e].to_string(), vals);
        out.replace_range(s..e, &blk);
    }
    write_utf8_norm(&p, &out)?;
    Ok(count)
}

// ---------- skills.xml ----------
pub fn read_skills_backup(game_dir: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let bak = game_dir
        .join("extras_backup_orig")
        .join("lang_Chinese_data")
        .join("skills.xml");
    if let Ok(txt) = read_utf8(&bak) {
        for (k, _) in SKILL_KEYS {
            let re = Regex::new(&format!(
                r#"<skill\s+name="{}"[^>]*?properties="[^"]*?{}=([\-0-9.]+)"#,
                regex::escape(k),
                regex::escape(k)
            ))
            .unwrap();
            if let Some(cap) = re.captures(&txt) {
                out.insert(k.to_string(), cap[1].to_string());
            }
        }
    }
    for (k, def) in [
        ("logger", "1"),
        ("miner", "1"),
        ("fisher", "1"),
        ("swordsman", "1"),
        ("archer", "1"),
        ("cook", "2"),
        ("smith", "2"),
        ("carpenter", "2"),
        ("mage", "1"),
        ("miller", "2"),
        ("hunter", "2"),
        ("climber", "0.5"),
        ("swimmer", "3"),
        ("stonecutter", "1"),
    ] {
        out.entry(k.to_string()).or_insert_with(|| def.to_string());
    }
    out
}

pub fn read_skills(game_dir: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let p = game_dir
        .join("lang")
        .join("Chinese")
        .join("data")
        .join("skills.xml");
    let Ok(txt) = read_utf8(&p) else {
        return out;
    };
    for (k, _) in SKILL_KEYS {
        let re = Regex::new(&format!(
            r#"<skill\s+name="{}"[^>]*?properties="[^"]*?{}=([\-0-9.]+)"#,
            regex::escape(k),
            regex::escape(k)
        ))
        .unwrap();
        if let Some(cap) = re.captures(&txt) {
            out.insert(k.to_string(), cap[1].to_string());
        }
    }
    out
}

pub fn save_skills(game_dir: &Path, vals: &HashMap<String, String>) -> Result<(), String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;
    let p = game_dir
        .join("lang")
        .join("Chinese")
        .join("data")
        .join("skills.xml");
    let mut txt = read_utf8(&p)?;
    for (k, v) in vals {
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        let re = Regex::new(&format!(
            r#"(<skill\s+name="{}"[^>]*?properties="[^"]*?{}=)[\-0-9.]+([^"]*")"#,
            regex::escape(k),
            regex::escape(k)
        ))
        .unwrap();
        txt = re.replace(&txt, format!("${{1}}{v}${{2}}")).to_string();
    }
    write_utf8_norm(&p, &txt)
}

// ---------- difficulty.csv ----------
pub fn read_difficulty(game_dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(txt) = read_utf8(&game_dir.join("data").join("difficulty.csv")) else {
        return out;
    };
    for line in txt.lines().skip(1) {
        let parts: Vec<&str> = line.trim().split(';').collect();
        if parts.len() >= 2 {
            out.push((parts[0].to_string(), parts[1].to_string()));
        }
    }
    out
}

pub fn save_difficulty(game_dir: &Path, rows: &[(String, String)]) -> Result<(), String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;
    let mut lines = vec!["damage;healt".to_string()];
    for (d, h) in rows {
        lines.push(format!("{d};{h}"));
    }
    fs::write(
        game_dir.join("data").join("difficulty.csv"),
        lines.join("\r\n"),
    )
    .map_err(|e| e.to_string())
}

// ---------- world.xml ----------
pub fn read_world(game_dir: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(txt) = read_utf8(&game_dir.join("data").join("world.xml")) else {
        return out;
    };
    let re = Regex::new(r#"(?m)^[ \t]*<param\s+name="([^"]+)"\s+value="([^"]*)"\s*/>"#).unwrap();
    for cap in re.captures_iter(&txt) {
        let k = &cap[1];
        if WORLD_PARAMS.iter().any(|(wk, _)| *wk == k) {
            out.insert(k.to_string(), cap[2].to_string());
        }
    }
    out
}

pub fn save_world(game_dir: &Path, vals: &HashMap<String, String>) -> Result<(), String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;
    let p = game_dir.join("data").join("world.xml");
    let mut txt = read_utf8(&p)?;
    for (k, v) in vals {
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        let re = Regex::new(&format!(
            r#"(?m)^([ \t]*<param\s+name="{}"\s+value=")[^"]*("\s*/>)"#,
            regex::escape(k)
        ))
        .unwrap();
        txt = re.replace(&txt, format!("${{1}}{v}${{2}}")).to_string();
    }
    write_utf8_norm(&p, &txt)
}

// ---------- initial_equipment.xml ----------
pub fn read_starting_items(game_dir: &Path) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    let Ok(txt) = read_utf8(&game_dir.join("data").join("initial_equipment.xml")) else {
        return out;
    };
    let re = Regex::new(r#"(?m)^[ \t]*<equip\s+name="([^"]+)"[^>]*?count="(\d+)"[^>]*/>(.*)$"#).unwrap();
    for cap in re.captures_iter(&txt) {
        let name = &cap[1];
        let tail = &cap[3];
        if name == "money" || tail.contains("CTW-ZH-START") {
            if let Ok(q) = cap[2].parse::<u32>() {
                out.push((name.to_string(), q));
            }
        }
    }
    out
}

pub fn save_starting_items(game_dir: &Path, items: &[(String, u32)]) -> Result<(), String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;
    let p = game_dir.join("data").join("initial_equipment.xml");
    let mut txt = read_utf8(&p)?;
    let rm_money = Regex::new(r#"(?m)^[ \t]*<equip\s+name="money"[^>]*/>[^\r\n]*(?:\r?\n[ \t]*<!--[^>]*金币[^>]*-->)?\r?\n?"#).unwrap();
    let rm_tag = Regex::new(r#"(?m)^[ \t]*<equip\s+[^>]*/>\s*<!--\s*CTW-ZH-START\s*-->\r?\n?"#).unwrap();
    txt = rm_money.replace_all(&txt, "").to_string();
    txt = rm_tag.replace_all(&txt, "").to_string();

    let nl = if txt.contains("\r\n") { "\r\n" } else { "\n" };
    let mut ins = String::new();
    for (n, q) in items {
        let name = n.trim();
        if !name.is_empty() && *q > 0 {
            ins.push_str(&format!(
                "    <equip name=\"{name}\" levels=\"1\" include=\"all\" exclude=\"\" slot=\"-1\" count=\"{q}\" enable_recipe=\"false\" /> <!-- CTW-ZH-START -->{nl}"
            ));
        }
    }
    if !ins.is_empty() {
        txt = txt.replacen("</root>", &format!("{ins}</root>"), 1);
    }
    write_utf8_norm(&p, &txt)
}

// ---------- quests.xml (cut_tree) ----------
pub fn read_quest_award(game_dir: &Path) -> (bool, String, Vec<(String, u32)>) {
    let Ok(txt) = read_utf8(&game_dir.join("data").join("quests.xml")) else {
        return (false, "99999".to_string(), Vec::new());
    };
    let qre = Regex::new(r#"(?s)<quest\s+name="cut_tree"[^>]*>.*?</quest>"#).unwrap();
    let Some(m) = qre.find(&txt) else {
        return (false, "99999".to_string(), Vec::new());
    };
    let cre = Regex::new(r"(?s)<!--.*?-->").unwrap();
    let stripped = cre.replace_all(m.as_str(), "");
    let are = Regex::new(r#"<awards\s+[^>]*?exp="(\d+)"(?:\s+resources="([^"]*)")?[^>]*/>"#).unwrap();
    if let Some(cap) = are.captures(&stripped) {
        let mut items = Vec::new();
        if let Some(res) = cap.get(2) {
            for tok in res.as_str().split(',') {
                let tok = tok.trim();
                if tok.is_empty() {
                    continue;
                }
                let mut sp = tok.splitn(2, '-');
                let id = sp.next().unwrap_or("").trim();
                let q = sp.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(1);
                if !id.is_empty() {
                    items.push((id.to_string(), q.max(1)));
                }
            }
        }
        return (true, cap[1].to_string(), items);
    }
    (false, "99999".to_string(), Vec::new())
}

pub fn save_quest_award(
    game_dir: &Path,
    enabled: bool,
    exp_val: &str,
    items: &[(String, u32)],
) -> Result<(), String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;
    let p = game_dir.join("data").join("quests.xml");
    let txt = read_utf8(&p)?;
    let qre = Regex::new(r#"(?s)<quest\s+name="cut_tree"[^>]*>.*?</quest>"#).unwrap();
    let Some(m) = qre.find(&txt) else {
        return Err("未在 quests.xml 找到 cut_tree 任务".to_string());
    };
    let rm = Regex::new(r"\s*<awards\s+[^>]*/>\s*<!--\s*CTW-ZH-AWARD\s*-->").unwrap();
    let mut blk = rm.replace_all(m.as_str(), "").to_string();
    if enabled {
        let nl = if txt.contains("\r\n") { "\r\n" } else { "\n" };
        let exp_num = exp_val.trim().parse::<u64>().unwrap_or(99999);
        let res_s: Vec<String> = items
            .iter()
            .filter(|(n, q)| !n.trim().is_empty() && *q > 0)
            .map(|(n, q)| format!("{}-{q}", n.trim()))
            .collect();
        let tag = if res_s.is_empty() {
            format!("    <awards exp=\"{exp_num}\" /> <!-- CTW-ZH-AWARD -->")
        } else {
            format!(
                "    <awards exp=\"{exp_num}\" resources=\"{}\" /> <!-- CTW-ZH-AWARD -->",
                res_s.join(",")
            )
        };
        blk = blk.replacen("</quest>", &format!("{nl}{tag}{nl}  </quest>"), 1);
    }
    write_utf8_norm(&p, &format!("{}{}{}", &txt[..m.start()], blk, &txt[m.end()..]))
}

// ---------- Batch multipliers (always from data_backup_orig) ----------
fn scale_drop(s: &str, mult: f32) -> String {
    if s.trim().is_empty() {
        return s.to_string();
    }
    let mut out = Vec::new();
    for tok in s.split(',') {
        let tok = tok.trim();
        if tok.is_empty() {
            continue;
        }
        let segs: Vec<&str> = tok.split('-').collect();
        let name = segs[0];
        match segs.len() {
            1 => {
                let q = (1.0 * mult).round().max(1.0) as u32;
                out.push(if q == 1 {
                    name.to_string()
                } else {
                    format!("{name}-{q}")
                });
            }
            2 => {
                if let Ok(base) = segs[1].parse::<f32>() {
                    let q = (base * mult).round().max(1.0) as u32;
                    out.push(format!("{name}-{q}"));
                } else if segs[1].contains('|') {
                    let rng: Vec<String> = segs[1]
                        .split('|')
                        .map(|x| {
                            if let Ok(v) = x.parse::<f32>() {
                                ((v * mult).round().max(1.0) as u32).to_string()
                            } else {
                                x.to_string()
                            }
                        })
                        .collect();
                    out.push(format!("{name}-{}", rng.join("|")));
                } else {
                    out.push(tok.to_string());
                }
            }
            _ => {
                let mut parts: Vec<String> = segs.iter().map(|s| s.to_string()).collect();
                if let Ok(v) = parts[1].parse::<f32>() {
                    parts[1] = ((v * mult).round().max(1.0) as u32).to_string();
                }
                out.push(parts.join("-"));
            }
        }
    }
    out.join(",")
}

fn scale_produce(s: &str, mult: f32) -> String {
    if s.trim().is_empty() || (mult - 1.0).abs() < f32::EPSILON {
        return s.to_string();
    }
    let mut sp = s.splitn(2, '=');
    let base = sp.next().unwrap_or("");
    let qty = sp.next().and_then(|q| q.parse::<f32>().ok()).unwrap_or(1.0);
    let nq = (qty * mult).round().max(1.0) as u32;
    if nq == 1 {
        base.to_string()
    } else {
        format!("{base}={nq}")
    }
}

pub fn apply_multipliers(
    game_dir: &Path,
    extract_mult: f32,
    block_drop_mult: f32,
    creature_drop_mult: f32,
    recipe_mult: f32,
    logs: &mut Vec<String>,
) -> Result<(), String> {
    ensure_backups(game_dir, logs)?;
    let bak = game_dir.join("data_backup_orig");
    let dst_dir = game_dir.join("data");
    let saved_worker = read_worker(game_dir);
    let dicts = LocaleDicts::load(&game_dir.join("lang"));
    let ru_zh = load_ru_zh_dict();

    let ext_re = Regex::new(r#"(extract=")([0-9.]+)(")"#).unwrap();
    let res_re = Regex::new(r#"(\bresource=")([^"]+)(")"#).unwrap();
    let cr_re = Regex::new(r#"(<resources\s+value=")([^"]+)(")"#).unwrap();
    let pr_re = Regex::new(r#"(\bproduce=")([^"]+)(")"#).unwrap();

    let rd = fs::read_dir(&bak).map_err(|e| e.to_string())?;
    let mut files: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    files.sort();
    let (mut nb, mut nc, mut nr) = (0usize, 0usize, 0usize);

    for src in files {
        let Some(fname) = src.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !fname.ends_with(".xml") {
            continue;
        }
        if fname.starts_with("blocks") {
            let mut txt = read_utf8(&src)?;
            if (extract_mult - 1.0).abs() > f32::EPSILON {
                txt = ext_re
                    .replace_all(&txt, |c: &regex::Captures| {
                        let v = c[2].parse::<f32>().unwrap_or(1.0);
                        let nv = (v / extract_mult).round().max(1.0) as u32;
                        format!("{}{nv}{}", &c[1], &c[3])
                    })
                    .to_string();
            }
            if (block_drop_mult - 1.0).abs() > f32::EPSILON {
                txt = res_re
                    .replace_all(&txt, |c: &regex::Captures| {
                        format!("{}{}{}", &c[1], scale_drop(&c[2], block_drop_mult), &c[3])
                    })
                    .to_string();
            }
            let (ann, _, _) = annotate_xml_text(fname, &txt, &dicts, &ru_zh);
            write_utf8_norm(&dst_dir.join(fname), &ann)?;
            nb += 1;
        } else if fname.starts_with("creatures") {
            let mut txt = read_utf8(&src)?;
            if (creature_drop_mult - 1.0).abs() > f32::EPSILON {
                txt = cr_re
                    .replace_all(&txt, |c: &regex::Captures| {
                        format!("{}{}{}", &c[1], scale_drop(&c[2], creature_drop_mult), &c[3])
                    })
                    .to_string();
            }
            let (ann, _, _) = annotate_xml_text(fname, &txt, &dicts, &ru_zh);
            write_utf8_norm(&dst_dir.join(fname), &ann)?;
            nc += 1;
        } else if fname.starts_with("recipes") {
            let mut txt = read_utf8(&src)?;
            if (recipe_mult - 1.0).abs() > f32::EPSILON {
                txt = pr_re
                    .replace_all(&txt, |c: &regex::Captures| {
                        format!("{}{}{}", &c[1], scale_produce(&c[2], recipe_mult), &c[3])
                    })
                    .to_string();
            }
            let (ann, _, _) = annotate_xml_text(fname, &txt, &dicts, &ru_zh);
            write_utf8_norm(&dst_dir.join(fname), &ann)?;
            nr += 1;
        }
    }

    if !saved_worker.is_empty() {
        let _ = save_worker(game_dir, &saved_worker);
    }

    logs.push(format!(
        "全局倍率已应用（基于备份重算并保留中文注释与男/女矮人属性）：方块={nb}，生物={nc}，配方={nr}。"
    ));
    Ok(())
}

/// Inspects live game files vs `data_backup_orig` to give a quick honest hint
/// of whether extract/drop/recipe multipliers are currently active on disk.
pub fn detect_applied_multipliers_hint(game_dir: &Path) -> Option<String> {
    let mut parts = Vec::new();
    let grab = |path: &Path, re_str: &str| -> Option<String> {
        let txt = read_utf8(path).ok()?;
        let re = Regex::new(re_str).ok()?;
        re.captures(&txt).map(|c| c[1].to_string())
    };
    let cur_blk = game_dir.join("data").join("blocks.xml");
    let orig_blk = game_dir.join("data_backup_orig").join("blocks.xml");
    if let (Some(c), Some(o)) = (
        grab(&cur_blk, r#"<block\s+name="dirt"[^>]*\bextract="([0-9.]+)""#),
        grab(&orig_blk, r#"<block\s+name="dirt"[^>]*\bextract="([0-9.]+)""#),
    ) {
        parts.push(format!("挖矿 dirt.extract={c}（原版 {o}）"));
    }
    if let (Some(c), Some(o)) = (
        grab(&cur_blk, r#"<block\s+name="dirt"[^>]*\bresource="([^",]+)"#),
        grab(&orig_blk, r#"<block\s+name="dirt"[^>]*\bresource="([^",]+)"#),
    ) {
        parts.push(format!("掉落 dirt={c}（原版 {o}）"));
    }
    let cur_rec = game_dir.join("data").join("recipes.xml");
    let orig_rec = game_dir.join("data_backup_orig").join("recipes.xml");
    if let (Some(c), Some(o)) = (
        grab(&cur_rec, r#"<recipe\s+name="torch"[^>]*\bproduce="([^"]+)""#),
        grab(&orig_rec, r#"<recipe\s+name="torch"[^>]*\bproduce="([^"]+)""#),
    ) {
        parts.push(format!("合成 torch={c}（原版 {o}）"));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("  |  "))
    }
}

// ---------- Magic spells (items*.xml with use_mana=) ----------
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct MagicSpellEntry {
    pub file_name: String,
    pub name: String,
    pub cn_name: String,
    pub use_mana: String,
    pub time: String,
    pub radius: String,
    pub count: String,
    pub power_key: String, // "attack" or "healt" or ""
    pub power_val: String,
    pub has_time: bool,
    pub has_radius: bool,
    pub has_count: bool,
}

pub fn spell_cn(name: &str) -> &'static str {
    match name {
        "mportal" => "传送门",
        "portal_biome" => "跨群系传送门(橙)",
        "portal_biome_green" => "跨群系传送门(绿)",
        "mlight" => "魔法光",
        "mlight_green" => "绿魔法光",
        "mforest" => "魔法森林",
        "mcompas" => "指南针(寻宝)",
        "mhorn" => "集结号角",
        "mimp" => "召唤小鬼",
        "mfireball" => "火球术",
        "micearrow" => "冰箭术",
        "mrain" => "降雨术",
        "mcollect" => "魔法收集",
        "mexplosion" => "大爆炸",
        "mana_generator" => "法力生成器",
        "static_portal" => "固定传送门",
        _ => "魔法法术",
    }
}

fn spell_comment_ranges(s: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut cur = 0usize;
    while let Some(rel) = s[cur..].find("<!--") {
        let start = cur + rel;
        let end = s[start + 4..]
            .find("-->")
            .map(|i| start + 4 + i + 3)
            .unwrap_or(s.len());
        out.push((start, end));
        cur = end;
    }
    out
}

fn spell_in_comment(pos: usize, ranges: &[(usize, usize)]) -> bool {
    ranges.iter().any(|&(s, e)| pos >= s && pos < e)
}

fn prop_kv_get(props: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}=");
    for tok in props.split(',') {
        let t = tok.trim();
        if let Some(rest) = t.strip_prefix(&prefix) {
            return Some(rest.to_string());
        }
    }
    None
}

fn prop_kv_set(props: &str, key: &str, val: &str) -> String {
    let val = val.trim();
    if val.is_empty() {
        return props.to_string();
    }
    let prefix = format!("{key}=");
    let mut parts: Vec<String> = props.split(',').map(|s| s.trim().to_string()).collect();
    let mut replaced = false;
    for p in &mut parts {
        if p.starts_with(&prefix) {
            *p = format!("{key}={val}");
            replaced = true;
            break;
        }
    }
    if !replaced {
        parts.push(format!("{key}={val}"));
    }
    parts.join(",")
}

fn list_items_xmls(data_dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(rd) = fs::read_dir(data_dir) {
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().to_string();
            let low = fname.to_ascii_lowercase();
            if low.starts_with("items") && low.ends_with(".xml") && e.path().is_file() {
                names.push(fname);
            }
        }
    }
    names.sort_by(|a, b| {
        if a == "items.xml" {
            std::cmp::Ordering::Less
        } else if b == "items.xml" {
            std::cmp::Ordering::Greater
        } else {
            a.cmp(b)
        }
    });
    names
}

fn read_magic_spells_from_data(data_dir: &Path) -> Vec<MagicSpellEntry> {
    let mut out = Vec::new();
    let item_re = Regex::new(r#"<item\s+[^>]*>"#).unwrap();
    let name_re = Regex::new(r#"name="([^"]+)""#).unwrap();
    let prop_re = Regex::new(r#"properties="([^"]+)""#).unwrap();

    for fname in list_items_xmls(data_dir) {
        let Ok(txt) = read_utf8(&data_dir.join(&fname)) else {
            continue;
        };
        let cranges = spell_comment_ranges(&txt);
        for m in item_re.find_iter(&txt) {
            if spell_in_comment(m.start(), &cranges) {
                continue;
            }
            let tag = m.as_str();
            let Some(pc) = prop_re.captures(tag) else {
                continue;
            };
            let props = &pc[1];
            let Some(um) = prop_kv_get(props, "use_mana") else {
                continue;
            };
            let Some(nc) = name_re.captures(tag) else {
                continue;
            };
            let nm = nc[1].to_string();
            let t_opt = prop_kv_get(props, "time");
            let r_opt = prop_kv_get(props, "radius");
            let c_opt = prop_kv_get(props, "count");
            let (pk, pv) = if let Some(av) = prop_kv_get(props, "attack") {
                ("attack".to_string(), av)
            } else if let Some(hv) = prop_kv_get(props, "healt") {
                ("healt".to_string(), hv)
            } else {
                (String::new(), String::new())
            };
            out.push(MagicSpellEntry {
                file_name: fname.clone(),
                cn_name: spell_cn(&nm).to_string(),
                name: nm,
                use_mana: um,
                has_time: t_opt.is_some(),
                time: t_opt.unwrap_or_default(),
                has_radius: r_opt.is_some(),
                radius: r_opt.unwrap_or_default(),
                has_count: c_opt.is_some(),
                count: c_opt.unwrap_or_default(),
                power_key: pk,
                power_val: pv,
            });
        }
    }
    out
}

pub fn read_magic_spells(game_dir: &Path) -> Vec<MagicSpellEntry> {
    read_magic_spells_from_data(&game_dir.join("data"))
}

pub fn read_magic_spells_backup(game_dir: &Path) -> Vec<MagicSpellEntry> {
    let bak = game_dir.join("data_backup_orig");
    if bak.is_dir() {
        read_magic_spells_from_data(&bak)
    } else {
        Vec::new()
    }
}

pub fn save_magic_spells(game_dir: &Path, spells: &[MagicSpellEntry]) -> Result<usize, String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;
    let mut by_file: HashMap<String, Vec<&MagicSpellEntry>> = HashMap::new();
    for s in spells {
        by_file.entry(s.file_name.clone()).or_default().push(s);
    }

    let prop_re = Regex::new(r#"(properties=")([^"]+)(")"#).unwrap();
    let mut total_updated = 0usize;

    for (fname, list) in by_file {
        let p = game_dir.join("data").join(&fname);
        if !p.is_file() {
            continue;
        }
        let mut txt = read_utf8(&p)?;
        let mut changed_file = false;
        for sp in list {
            let pat = format!(r#"<item\s+[^>]*?name="{}"[^>]*>"#, regex::escape(&sp.name));
            let item_re = Regex::new(&pat).unwrap();
            let cranges = spell_comment_ranges(&txt);
            let mut hit_span: Option<(usize, usize)> = None;
            for m in item_re.find_iter(&txt) {
                if !spell_in_comment(m.start(), &cranges) {
                    hit_span = Some((m.start(), m.end()));
                    break;
                }
            }
            let Some((st, ed)) = hit_span else {
                continue;
            };
            let old_tag = txt[st..ed].to_string();
            let Some(pc) = prop_re.captures(&old_tag) else {
                continue;
            };
            let mut np = prop_kv_set(&pc[2], "use_mana", &sp.use_mana);
            if sp.has_time {
                np = prop_kv_set(&np, "time", &sp.time);
            }
            if sp.has_radius {
                np = prop_kv_set(&np, "radius", &sp.radius);
            }
            if sp.has_count {
                np = prop_kv_set(&np, "count", &sp.count);
            }
            if !sp.power_key.is_empty() && !sp.power_val.trim().is_empty() {
                np = prop_kv_set(&np, &sp.power_key, &sp.power_val);
            }
            let new_tag = prop_re
                .replace(&old_tag, format!("${{1}}{np}${{3}}"))
                .to_string();
            if new_tag != old_tag {
                txt.replace_range(st..ed, &new_tag);
                total_updated += 1;
                changed_file = true;
            }
        }
        if changed_file {
            write_utf8_norm(&p, &txt)?;
        }
    }
    Ok(total_updated)
}

fn find_mportal_span(txt: &str) -> Option<(usize, usize)> {
    let cranges = spell_comment_ranges(txt);
    let open_re = Regex::new(r#"<item\s+name="mportal"[^>]*>"#).unwrap();
    for m in open_re.find_iter(txt) {
        if spell_in_comment(m.start(), &cranges) {
            continue;
        }
        let end = txt[m.end()..]
            .find("</item>")
            .map(|i| m.end() + i + "</item>".len())
            .unwrap_or(m.end());
        return Some((m.start(), end));
    }
    None
}

pub fn read_mportal_decrease_time(game_dir: &Path) -> String {
    let p = game_dir.join("data").join("items.xml");
    let Ok(txt) = read_utf8(&p) else {
        return String::new();
    };
    let Some((st, ed)) = find_mportal_span(&txt) else {
        return String::new();
    };
    let param_re = Regex::new(r#"<param\s+name="decrease_time"\s+value="([^"]*)"\s*/>"#).unwrap();
    param_re
        .captures(&txt[st..ed])
        .map(|c| c[1].to_string())
        .unwrap_or_default()
}

pub fn save_mportal_decrease_time(game_dir: &Path, val: &str) -> Result<bool, String> {
    let val = val.trim();
    if val.is_empty() {
        return Ok(false);
    }
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;
    let p = game_dir.join("data").join("items.xml");
    let mut txt = read_utf8(&p)?;
    let Some((st, ed)) = find_mportal_span(&txt) else {
        return Ok(false);
    };
    let param_re = Regex::new(r#"(<param\s+name="decrease_time"\s+value=")[^"]*("\s*/>)"#).unwrap();
    let blk = &txt[st..ed];
    if !param_re.is_match(blk) {
        return Ok(false);
    }
    let new_blk = param_re.replace(blk, format!("${{1}}{val}${{2}}")).to_string();
    if new_blk == blk {
        return Ok(false);
    }
    txt.replace_range(st..ed, &new_blk);
    write_utf8_norm(&p, &txt)?;
    Ok(true)
}

/// Set every uncommented `use_mana=...` and `<param name="use_mana" value="..."/>`
/// across `data/items*.xml` and `data/craft_resources*.xml` to `0`.
pub fn zero_all_spell_mana(game_dir: &Path) -> Result<usize, String> {
    let data = game_dir.join("data");
    if !data.is_dir() {
        return Err("未找到 data 目录".to_string());
    }
    let prop_re = Regex::new(r#"\buse_mana=[0-9]+(?:\.[0-9]+)?"#).unwrap();
    let param_re = Regex::new(r#"(<param\s+name="use_mana"\s+value=")[0-9]+(?:\.[0-9]+)?(")"#).unwrap();
    let mut updated = 0usize;
    let Ok(rd) = fs::read_dir(&data) else {
        return Ok(0);
    };
    for ent in rd.flatten() {
        let p = ent.path();
        if !p.is_file() {
            continue;
        }
        let Some(fname) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let low = fname.to_ascii_lowercase();
        let is_target = (low.starts_with("items") || low.starts_with("craft_resources"))
            && low.ends_with(".xml");
        if !is_target {
            continue;
        }
        let Ok(raw) = read_utf8(&p) else {
            continue;
        };
        let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };
        let mut out_lines = Vec::new();
        let mut changed = 0usize;
        let mut in_comment = false;
        for ln in raw.split('\n') {
            let ln = ln.strip_suffix('\r').unwrap_or(ln);
            let was = in_comment;
            if ln.contains("<!--") && !ln.contains("-->") {
                in_comment = true;
            }
            if ln.contains("-->") {
                in_comment = false;
            }
            if was || ln.trim_start().starts_with("<!--") {
                out_lines.push(ln.to_string());
                continue;
            }
            let s1 = prop_re.replace_all(ln, "use_mana=0");
            let s2 = param_re.replace_all(&s1, "${1}0${2}");
            if s2 != ln {
                changed += 1;
                out_lines.push(s2.into_owned());
            } else {
                out_lines.push(ln.to_string());
            }
        }
        if changed > 0 {
            write_utf8_norm(&p, &out_lines.join(eol))?;
            updated += changed;
        }
    }
    Ok(updated)
}

pub fn restore_magic_from_backup(game_dir: &Path) -> Result<(usize, HashMap<String, String>), String> {
    let bak = game_dir.join("data_backup_orig");
    if !bak.is_dir() {
        return Err("未找到 data_backup_orig 备份目录".to_string());
    }
    let orig_spells = read_magic_spells_from_data(&bak);
    let updated = save_magic_spells(game_dir, &orig_spells)?;

    let mut wvals = HashMap::new();
    if let Ok(wt) = read_utf8(&bak.join("world.xml")) {
        let re = Regex::new(r#"(?m)^[ \t]*<param\s+name="(ManaRestoreTime|DefaultMagicPortalTime)"\s+value="([^"]*)"\s*/>"#).unwrap();
        for cap in re.captures_iter(&wt) {
            wvals.insert(cap[1].to_string(), cap[2].to_string());
        }
    }
    if !wvals.is_empty() {
        save_world(game_dir, &wvals)?;
    }
    // Restore mportal decrease_time from backup items.xml
    if let Ok(it_txt) = read_utf8(&bak.join("items.xml")) {
        if let Some((st, ed)) = find_mportal_span(&it_txt) {
            let param_re = Regex::new(r#"<param\s+name="decrease_time"\s+value="([^"]*)"\s*/>"#).unwrap();
            if let Some(c) = param_re.captures(&it_txt[st..ed]) {
                let _ = save_mportal_decrease_time(game_dir, &c[1]);
            }
        }
    }
    Ok((updated, wvals))
}

// ---------- Crafting speed (craft_resources*.xml craft_time, items*.xml device efficiency, freetoplay.xml) ----------
fn is_crafting_device_props(props: &str) -> bool {
    let toks: Vec<&str> = props.split(',').map(|s| s.trim()).collect();
    toks.contains(&"device")
        && (toks.contains(&"workbench") || toks.contains(&"smithy") || toks.contains(&"kitchen"))
}

pub fn read_craft_speed_settings(game_dir: &Path) -> (String, String, String, String) {
    let mut craft_time_val = "1".to_string();
    let mut bench_eff = "3".to_string();
    let mut ftp_ing = "20".to_string();
    let mut ftp_ratio = "10".to_string();

    if let Ok(txt) = read_utf8(&game_dir.join("data").join("craft_resources.xml")) {
        let re = Regex::new(r#"\bcraft_time=x?([0-9.]+)"#).unwrap();
        if let Some(c) = re.captures(&txt) {
            craft_time_val = c[1].to_string();
        }
    }
    if let Ok(txt) = read_utf8(&game_dir.join("data").join("items.xml")) {
        let item_re = Regex::new(r#"<item\s+[^>]*>"#).unwrap();
        let name_re = Regex::new(r#"name="([^"]+)""#).unwrap();
        let prop_re = Regex::new(r#"properties="([^"]+)""#).unwrap();
        let cranges = spell_comment_ranges(&txt);
        for m in item_re.find_iter(&txt) {
            if spell_in_comment(m.start(), &cranges) {
                continue;
            }
            let tag = m.as_str();
            let nm = name_re.captures(tag).map(|c| c[1].to_string()).unwrap_or_default();
            if nm == "workbench" {
                if let Some(pc) = prop_re.captures(tag) {
                    if let Some(ev) = prop_kv_get(&pc[1], "efficiency") {
                        bench_eff = ev.trim_start_matches('x').to_string();
                        break;
                    }
                }
            } else if nm == "big_stove" && bench_eff == "3" {
                if let Some(pc) = prop_re.captures(tag) {
                    if let Some(ev) = prop_kv_get(&pc[1], "efficiency") {
                        bench_eff = ev.trim_start_matches('x').to_string();
                    }
                }
            }
        }
    }
    if let Ok(txt) = read_utf8(&game_dir.join("data").join("freetoplay.xml")) {
        let re_ing = Regex::new(r#"<craft_time_ingredient\s+value="([^"]*)"\s*/>"#).unwrap();
        let re_rat = Regex::new(r#"<craft_ratio\s+value="([^"]*)"\s*/>"#).unwrap();
        if let Some(c) = re_ing.captures(&txt) {
            ftp_ing = c[1].to_string();
        }
        if let Some(c) = re_rat.captures(&txt) {
            ftp_ratio = c[1].to_string();
        }
    }
    (craft_time_val, bench_eff, ftp_ing, ftp_ratio)
}

pub fn apply_craft_speed(
    game_dir: &Path,
    craft_time_val: &str,
    bench_eff: &str,
    ftp_ing: &str,
    ftp_ratio: &str,
) -> Result<(usize, usize, bool), String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;
    let data_dir = game_dir.join("data");
    let ct_clean = craft_time_val.trim().trim_start_matches('x');
    let eff_clean = bench_eff.trim().trim_start_matches('x');

    // 1. Update craft_time=xN in craft_resources*.xml in place (preserve weapon/shop edits)
    let mut n_res = 0usize;
    if !ct_clean.is_empty() {
        let ct_re = Regex::new(r#"(\bcraft_time=)x?[0-9.]+"#).unwrap();
        if let Ok(rd) = fs::read_dir(&data_dir) {
            for e in rd.flatten() {
                let fname = e.file_name().to_string_lossy().to_string();
                let low = fname.to_ascii_lowercase();
                if low.starts_with("craft_resources") && low.ends_with(".xml") && e.path().is_file() {
                    let p = e.path();
                    if let Ok(txt) = read_utf8(&p) {
                        let cnt = ct_re.find_iter(&txt).count();
                        if cnt > 0 {
                            let nt = ct_re.replace_all(&txt, format!("${{1}}x{ct_clean}")).to_string();
                            if nt != txt {
                                write_utf8_norm(&p, &nt)?;
                            }
                            n_res += cnt;
                        }
                    }
                }
            }
        }
    }

    // 2. Update crafting station `efficiency` in items*.xml (workbench/smithy/kitchen devices)
    let mut n_dev = 0usize;
    if !eff_clean.is_empty() {
        let item_re = Regex::new(r#"<item\s+[^>]*>"#).unwrap();
        let prop_re = Regex::new(r#"(properties=")([^"]+)(")"#).unwrap();
        for fname in list_items_xmls(&data_dir) {
            let p = data_dir.join(&fname);
            let Ok(txt) = read_utf8(&p) else {
                continue;
            };
            let cranges = spell_comment_ranges(&txt);
            let mut edits: Vec<(usize, usize, String)> = Vec::new();
            for m in item_re.find_iter(&txt) {
                if spell_in_comment(m.start(), &cranges) {
                    continue;
                }
                let tag = m.as_str();
                let Some(pc) = prop_re.captures(tag) else {
                    continue;
                };
                let props = &pc[2];
                if !is_crafting_device_props(props) {
                    continue;
                }
                let new_eff_tok = match prop_kv_get(props, "efficiency") {
                    Some(old) if old.starts_with('x') => format!("x{eff_clean}"),
                    Some(_) => eff_clean.to_string(),
                    None => format!("x{eff_clean}"),
                };
                let np = prop_kv_set(props, "efficiency", &new_eff_tok);
                let new_tag = prop_re.replace(tag, format!("${{1}}{np}${{3}}")).to_string();
                edits.push((m.start(), m.end(), new_tag));
                n_dev += 1;
            }
            if !edits.is_empty() {
                let mut out = txt;
                for (st, ed, rep) in edits.into_iter().rev() {
                    out.replace_range(st..ed, &rep);
                }
                write_utf8_norm(&p, &out)?;
            }
        }
    }

    // 3. Update freetoplay.xml craft_time_ingredient / craft_ratio
    let mut ftp_ok = false;
    let ftp_p = data_dir.join("freetoplay.xml");
    if ftp_p.is_file() {
        let mut ft = read_utf8(&ftp_p)?;
        let orig = ft.clone();
        if !ftp_ing.trim().is_empty() {
            let re = Regex::new(r#"(<craft_time_ingredient\s+value=")[^"]*("\s*/>)"#).unwrap();
            ft = re.replace(&ft, format!("${{1}}{}${{2}}", ftp_ing.trim())).to_string();
        }
        if !ftp_ratio.trim().is_empty() {
            let re = Regex::new(r#"(<craft_ratio\s+value=")[^"]*("\s*/>)"#).unwrap();
            ft = re.replace(&ft, format!("${{1}}{}${{2}}", ftp_ratio.trim())).to_string();
        }
        if ft != orig {
            write_utf8_norm(&ftp_p, &ft)?;
            ftp_ok = true;
        }
    }

    Ok((n_res, n_dev, ftp_ok))
}

pub fn restore_craft_speed(game_dir: &Path) -> Result<(usize, usize, bool), String> {
    let bak = game_dir.join("data_backup_orig");
    let data_dir = game_dir.join("data");
    if !bak.is_dir() {
        return Err("未找到 data_backup_orig 备份目录".to_string());
    }
    let name_re = Regex::new(r#"name="([^"]+)""#).unwrap();
    let prop_re = Regex::new(r#"(properties=")([^"]+)(")"#).unwrap();
    let res_re = Regex::new(r#"<resource\s+[^>]*>"#).unwrap();

    // 1. Restore craft_time= from backup craft_resources*.xml
    let mut n_res = 0usize;
    if let Ok(rd) = fs::read_dir(&bak) {
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().to_string();
            let low = fname.to_ascii_lowercase();
            if !(low.starts_with("craft_resources") && low.ends_with(".xml") && e.path().is_file()) {
                continue;
            }
            let cur_p = data_dir.join(&fname);
            if !cur_p.is_file() {
                continue;
            }
            let Ok(bt) = read_utf8(&e.path()) else { continue };
            let Ok(ct) = read_utf8(&cur_p) else { continue };
            let mut orig_map: HashMap<String, String> = HashMap::new();
            let branges = spell_comment_ranges(&bt);
            for m in res_re.find_iter(&bt) {
                if spell_in_comment(m.start(), &branges) { continue; }
                let tag = m.as_str();
                if let (Some(nc), Some(pc)) = (name_re.captures(tag), prop_re.captures(tag)) {
                    if let Some(cv) = prop_kv_get(&pc[2], "craft_time") {
                        orig_map.insert(nc[1].to_string(), cv);
                    }
                }
            }
            if orig_map.is_empty() { continue; }
            let cranges = spell_comment_ranges(&ct);
            let mut edits: Vec<(usize, usize, String)> = Vec::new();
            for m in res_re.find_iter(&ct) {
                if spell_in_comment(m.start(), &cranges) { continue; }
                let tag = m.as_str();
                if let (Some(nc), Some(pc)) = (name_re.captures(tag), prop_re.captures(tag)) {
                    if let Some(ov) = orig_map.get(&nc[1]) {
                        let np = prop_kv_set(&pc[2], "craft_time", ov);
                        let new_tag = prop_re.replace(tag, format!("${{1}}{np}${{3}}")).to_string();
                        if new_tag != tag {
                            edits.push((m.start(), m.end(), new_tag));
                        }
                        n_res += 1;
                    }
                }
            }
            if !edits.is_empty() {
                let mut out = ct;
                for (st, ed, rep) in edits.into_iter().rev() {
                    out.replace_range(st..ed, &rep);
                }
                write_utf8_norm(&cur_p, &out)?;
            }
        }
    }

    // 2. Restore crafting device efficiency from backup items*.xml
    let mut n_dev = 0usize;
    let item_re = Regex::new(r#"<item\s+[^>]*>"#).unwrap();
    for fname in list_items_xmls(&bak) {
        let cur_p = data_dir.join(&fname);
        if !cur_p.is_file() { continue; }
        let Ok(bt) = read_utf8(&bak.join(&fname)) else { continue };
        let Ok(ct) = read_utf8(&cur_p) else { continue };
        let mut orig_eff: HashMap<String, Option<String>> = HashMap::new();
        let branges = spell_comment_ranges(&bt);
        for m in item_re.find_iter(&bt) {
            if spell_in_comment(m.start(), &branges) { continue; }
            let tag = m.as_str();
            if let (Some(nc), Some(pc)) = (name_re.captures(tag), prop_re.captures(tag)) {
                if is_crafting_device_props(&pc[2]) {
                    orig_eff.insert(nc[1].to_string(), prop_kv_get(&pc[2], "efficiency"));
                }
            }
        }
        if orig_eff.is_empty() { continue; }
        let cranges = spell_comment_ranges(&ct);
        let mut edits: Vec<(usize, usize, String)> = Vec::new();
        for m in item_re.find_iter(&ct) {
            if spell_in_comment(m.start(), &cranges) { continue; }
            let tag = m.as_str();
            if let (Some(nc), Some(pc)) = (name_re.captures(tag), prop_re.captures(tag)) {
                if let Some(oe) = orig_eff.get(&nc[1]) {
                    let np = match oe {
                        Some(v) => prop_kv_set(&pc[2], "efficiency", v),
                        None => pc[2]
                            .split(',')
                            .map(|s| s.trim())
                            .filter(|s| !s.is_empty() && !s.starts_with("efficiency="))
                            .collect::<Vec<_>>()
                            .join(","),
                    };
                    let new_tag = prop_re.replace(tag, format!("${{1}}{np}${{3}}")).to_string();
                    if new_tag != tag {
                        edits.push((m.start(), m.end(), new_tag));
                    }
                    n_dev += 1;
                }
            }
        }
        if !edits.is_empty() {
            let mut out = ct;
            for (st, ed, rep) in edits.into_iter().rev() {
                out.replace_range(st..ed, &rep);
            }
            write_utf8_norm(&cur_p, &out)?;
        }
    }

    // 3. Restore freetoplay.xml values
    let mut ftp_ok = false;
    let ftp_bak = bak.join("freetoplay.xml");
    let ftp_cur = data_dir.join("freetoplay.xml");
    if ftp_bak.is_file() && ftp_cur.is_file() {
        let bt = read_utf8(&ftp_bak)?;
        let mut ct = read_utf8(&ftp_cur)?;
        let orig = ct.clone();
        if let Some(c) = Regex::new(r#"<craft_time_ingredient\s+value="([^"]*)"\s*/>"#).unwrap().captures(&bt) {
            ct = Regex::new(r#"(<craft_time_ingredient\s+value=")[^"]*("\s*/>)"#).unwrap()
                .replace(&ct, format!("${{1}}{}${{2}}", &c[1])).to_string();
        }
        if let Some(c) = Regex::new(r#"<craft_ratio\s+value="([^"]*)"\s*/>"#).unwrap().captures(&bt) {
            ct = Regex::new(r#"(<craft_ratio\s+value=")[^"]*("\s*/>)"#).unwrap()
                .replace(&ct, format!("${{1}}{}${{2}}", &c[1])).to_string();
        }
        if ct != orig {
            write_utf8_norm(&ftp_cur, &ct)?;
            ftp_ok = true;
        }
    }

    Ok((n_res, n_dev, ftp_ok))
}
