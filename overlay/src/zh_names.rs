//! Lazy-loaded Simplified Chinese display-name dictionary backed by the game's own
//! `lang/*.csv`, `data/*.xml`, and `mods/*/lang|data` files (zero hardcoded asset dumps).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static ZH_DICT: OnceLock<HashMap<String, String>> = OnceLock::new();

/// Look up the game's Simplified Chinese display name for a block, item, resource, or creature ID.
/// Falls back to a small built-in table for engine-only entities (`home`, `mportal`, etc.),
/// then to the original ID if no translation exists.
pub fn zh_label(raw: &str) -> String {
    let key = raw.trim();
    if key.is_empty() {
        return String::new();
    }
    let dict = ZH_DICT.get_or_init(load_dict_from_game_dir);
    let low = key.to_ascii_lowercase();
    if let Some(s) = dict.get(&low) {
        return s.clone();
    }
    if let Some(s) = fallback_label(&low) {
        return s.to_owned();
    }
    key.to_owned()
}

fn fallback_label(low: &str) -> Option<&'static str> {
    Some(match low {
        "home" => "仓库传送门",
        "mportal" => "魔法传送门",
        "portal" => "传送门",
        "dirt" => "泥土",
        "stone" => "石头",
        "sand" => "沙子",
        "wood" => "木材",
        "shop_goblin" => "地精商店",
        "shop" => "商店",
        "zombie" => "僵尸",
        "zombie_boss" => "僵尸首领",
        "skeleton" => "骷髅",
        "spider" => "蜘蛛",
        "beholder" => "眼魔",
        "beholder_snowman" => "雪人眼魔",
        "slug" => "蜗牛",
        "beetle" => "甲虫",
        "ghost" => "幽灵",
        "gargoyley" => "石像鬼",
        "goblin" => "哥布林",
        "goblin_elf" => "哥布林精灵",
        "flying_turret_drone" => "飞行炮台无人机",
        "flying_tesla_drone" => "飞行特斯拉无人机",
        "worker" | "worker_female" => "矮人",
        _ => return None,
    })
}

fn load_dict_from_game_dir() -> HashMap<String, String> {
    let mut out = HashMap::with_capacity(4096);
    let Some(game_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
    else {
        return out;
    };

    let mut csv_keys: HashMap<String, String> = HashMap::with_capacity(4096);
    let mut csv_files = Vec::new();
    collect_csvs(&game_dir.join("lang"), &mut csv_files);
    if let Ok(mods) = fs::read_dir(game_dir.join("mods")) {
        for entry in mods.flatten() {
            let lang_dir = entry.path().join("lang");
            if lang_dir.is_dir() {
                collect_csvs(&lang_dir, &mut csv_files);
            }
        }
    }
    csv_files.sort();
    for path in csv_files {
        parse_csv_zh(&path, &mut csv_keys);
    }

    // Direct CSV hits (creatures in beastiary_locale.csv, mod IDs in local.csv, etc.)
    for (k, v) in &csv_keys {
        if !k.ends_with('d') && !k.ends_with("_desc") {
            out.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }

    // XML name -> title="%Key" (or beastiary_name / item fallback) -> CSV Simplified Chinese
    let mut xml_files = Vec::new();
    collect_data_xmls(&game_dir.join("data"), &mut xml_files);
    if let Ok(mods) = fs::read_dir(game_dir.join("mods")) {
        for entry in mods.flatten() {
            let data_dir = entry.path().join("data");
            if data_dir.is_dir() {
                collect_data_xmls(&data_dir, &mut xml_files);
            }
        }
    }
    xml_files.sort();
    for path in xml_files {
        parse_xml_titles(&path, &csv_keys, &mut out);
    }

    // Keep explicit friendly overrides for core engine entities whose CSV key is generic or missing.
    out.entry("home".to_owned()).or_insert_with(|| "仓库传送门".to_owned());
    out.entry("mportal".to_owned()).or_insert_with(|| "魔法传送门".to_owned());
    out
}

fn collect_csvs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let Some(name) = p.file_name().and_then(|s| s.to_str()) else { continue };
        let low = name.to_ascii_lowercase();
        if low.ends_with(".csv")
            && (low.starts_with("craft_resources")
                || low.starts_with("local")
                || low == "beastiary_locale.csv")
        {
            out.push(p);
        }
    }
}

fn collect_data_xmls(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let Some(name) = p.file_name().and_then(|s| s.to_str()) else { continue };
        let low = name.to_ascii_lowercase();
        if low.ends_with(".xml")
            && (low.starts_with("craft_resources")
                || low.starts_with("blocks")
                || low.starts_with("items")
                || low.starts_with("creatures"))
        {
            out.push(p);
        }
    }
}

fn parse_csv_zh(path: &Path, csv_keys: &mut HashMap<String, String>) {
    let Ok(bytes) = fs::read(path) else { return };
    let text = String::from_utf8_lossy(&bytes);
    for (idx, line) in text.lines().enumerate() {
        let clean = line.trim_start_matches('\u{feff}').trim_end_matches('\r');
        if clean.is_empty() {
            continue;
        }
        let mut cols = clean.split(';');
        let Some(raw_k) = cols.next() else { continue };
        let key = raw_k.trim();
        if key.is_empty() || (idx == 0 && key.eq_ignore_ascii_case("key")) {
            continue;
        }
        // Column 10 is Simplified Chinese (`chinese`).
        let Some(raw_zh) = cols.nth(9) else { continue };
        let zh = raw_zh.trim();
        if !zh.is_empty() {
            csv_keys.insert(key.to_ascii_lowercase(), zh.to_owned());
        }
    }
}

fn extract_attr<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    let needle = format!("{attr}=\"");
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn resolve_title(raw_title: &str, csv_keys: &HashMap<String, String>) -> Option<String> {
    let t = raw_title.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(key) = t.strip_prefix('%') {
        csv_keys.get(&key.trim().to_ascii_lowercase()).cloned()
    } else if t.chars().any(|c| c as u32 > 127) {
        Some(t.to_owned())
    } else {
        csv_keys.get(&t.to_ascii_lowercase()).cloned()
    }
}

fn parse_xml_titles(
    path: &Path,
    csv_keys: &HashMap<String, String>,
    out: &mut HashMap<String, String>,
) {
    let Ok(bytes) = fs::read(path) else { return };
    let text = String::from_utf8_lossy(&bytes);
    let mut cur_creature: Option<String> = None;

    for line in text.lines() {
        let l = line.trim();
        if l.starts_with("<resource ") || l.starts_with("<item ") || l.starts_with("<block ") {
            let Some(name) = extract_attr(l, "name") else { continue };
            let name_low = name.trim().to_ascii_lowercase();
            if name_low.is_empty() {
                continue;
            }
            if let Some(title) = extract_attr(l, "title").and_then(|t| resolve_title(t, csv_keys)) {
                out.insert(name_low, title);
                continue;
            }
            // Fallback for block entries linked to a resource/item name (e.g. `item="..."`).
            if let Some(item_ref) = extract_attr(l, "item") {
                if let Some(zh) = out.get(&item_ref.trim().to_ascii_lowercase()).cloned() {
                    out.entry(name_low).or_insert(zh);
                }
            }
        } else if l.starts_with("<creature ") {
            cur_creature = extract_attr(l, "name").map(|s| s.trim().to_ascii_lowercase());
        } else if l.starts_with("</creature>") {
            cur_creature = None;
        } else if let Some(ref cname) = cur_creature {
            if l.starts_with("<beastiary_name ") || l.starts_with("<title ") {
                if let Some(val) = extract_attr(l, "value") {
                    if let Some(zh) = resolve_title(val, csv_keys) {
                        out.entry(cname.clone()).or_insert(zh);
                    }
                }
            }
        }
    }
}
