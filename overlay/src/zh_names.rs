//! Lazy-loaded Simplified Chinese display-name dictionary backed by the game's own
//! `lang/*.csv`, `data/*.xml`, and `mods/*/lang|data` files (zero hardcoded asset dumps).
//!
//! Loading order matters in Craft The World:
//! 1. `lang/*.csv` + `mods/*/lang/*.csv` (column 10 = Simplified Chinese, CJK-checked).
//! 2. `craft_resources*.xml`, `items*.xml`, `creatures*.xml` (so resource/item titles exist first).
//! 3. `blocks*.xml` (ZERO `<block>` tags carry `title=`; they link via `item=`, direct `<name>t`
//!    CSV key, or `resource="first-count,..."`).
//! 4. Runtime suffix/prefix stripping for generated engine IDs such as `trunktree_pine_0`,
//!    `growth_wheat`, `stone_01`, `coal_spawn0`, etc.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static ZH_DICT: OnceLock<HashMap<String, String>> = OnceLock::new();

/// Look up the game's Simplified Chinese display name for a block, item, resource, or creature ID.
/// Falls back to smart prefix/suffix stripping (`trunktree_pine_0` -> `松树干`), a small built-in
/// table for engine/tree IDs without CSV titles, and finally the original ID if truly unknown.
pub fn zh_label(raw: &str) -> String {
    let key = raw.trim();
    if key.is_empty() {
        return String::new();
    }
    let dict = ZH_DICT.get_or_init(load_dict_from_game_dir);
    let low = key.to_ascii_lowercase();
    if let Some(s) = lookup_smart(&low, dict) {
        return s;
    }
    key.to_owned()
}

fn has_non_ascii(s: &str) -> bool {
    s.chars().any(|c| c as u32 > 127)
}

fn lookup_exact(low: &str, dict: &HashMap<String, String>) -> Option<String> {
    if let Some(s) = dict.get(low) {
        return Some(s.clone());
    }
    let with_t = format!("{low}t");
    if let Some(s) = dict.get(&with_t) {
        return Some(s.clone());
    }
    fallback_label(low).map(|s| s.to_owned())
}

fn strip_trailing_digits_underscore(s: &str) -> &str {
    let mut cur = s;
    loop {
        if let Some(idx) = cur.rfind('_') {
            let tail = &cur[idx + 1..];
            if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) {
                cur = &cur[..idx];
                continue;
            }
        }
        break;
    }
    cur.trim_end_matches(|c: char| c.is_ascii_digit())
}

fn lookup_smart(low: &str, dict: &HashMap<String, String>) -> Option<String> {
    if let Some(s) = lookup_exact(low, dict) {
        return Some(s);
    }

    // Strip numeric variant suffixes: `trunktree_pine_0` -> `trunktree_pine`, `coal_spawn0` -> `coal_spawn`.
    let base = strip_trailing_digits_underscore(low);
    if base != low && !base.is_empty() {
        if let Some(s) = lookup_exact(base, dict) {
            return Some(s);
        }
    }

    // Runtime-generated trunk/column/roof sub-blocks: `trunktree_pine_0` -> `tree_pine` + `干`.
    if let Some(parent) = base.strip_prefix("trunk") {
        let p = parent.trim_start_matches('_');
        if !p.is_empty() {
            if let Some(s) = lookup_smart(p, dict) {
                return Some(if s.ends_with('干') { s } else { format!("{s}干") });
            }
        }
    }

    // Common engine prefixes (`growth_wheat`, `block_stone_01`, `twofrt_tree_pine`, `high_tree_pine`).
    for pfx in ["growth_", "block_", "spawn_", "twofrt_", "high_", "bg_"] {
        if let Some(rest) = base.strip_prefix(pfx) {
            if !rest.is_empty() {
                if let Some(s) = lookup_exact(rest, dict) {
                    return Some(s);
                }
            }
        }
    }

    // Common suffix variants (`_spawn`, `_top`, `_base`, `_mid`, `_broken`, `_open`, `_closed`, etc.).
    for sfx in [
        "_spawn", "_hole", "_top", "_base", "_mid", "_left", "_right", "_branch", "_leaf",
        "_leaves", "_root", "_seed", "_sprout", "_growth", "_empty", "_full", "_broken",
        "_open", "_closed", "_dirty", "_block", "_wave", "_female", "_stage2", "_stage3",
        "_halloween1", "_halloween2",
    ] {
        if let Some(stem) = base.strip_suffix(sfx) {
            if !stem.is_empty() {
                if let Some(s) = lookup_smart(stem, dict) {
                    return Some(s);
                }
            }
        }
    }

    // Generic color/type fallback for fish variants not listed explicitly (`fish_*` -> `鱼`).
    if base.starts_with("fish_") || base.ends_with("_fish") {
        return Some("鱼".to_owned());
    }

    // Prefix fallback for `earth_iron_03` -> try second token (`iron`) if prefixed with `earth_` / `stone_`.
    if let Some(rest) = base.strip_prefix("earth_").or_else(|| base.strip_prefix("stone_")) {
        if !rest.is_empty() {
            if let Some(s) = lookup_exact(rest, dict) {
                return Some(s);
            }
        }
    }

    None
}

fn fallback_label(low: &str) -> Option<&'static str> {
    Some(match low {
        "home" => "仓库传送门",
        "mportal" => "魔法传送门",
        "portal" => "传送门",
        "dirt" | "earth" => "泥土",
        "grass" => "草地",
        "stone" => "石头",
        "sand" => "沙子",
        "wood" => "木材",
        "water" => "水",
        "sea_water" => "海水",
        "lava" => "岩浆",
        "water_hole" => "水洞",
        "water_spawn" => "出水口",
        "wheat" | "growth_wheat" => "小麦",
        "trunk" => "树干",
        "tree" => "树",
        "tree_pine" | "twofrt_tree_pine" => "松树",
        "high_tree_pine" => "高松树",
        "tree_fir" | "twofrt_tree_fir" => "冷杉树",
        "high_tree_fir" => "高冷杉树",
        "tree_black" | "twofrt_tree_black" => "黑树",
        "high_tree_black" => "高黑树",
        "tree_oak" => "橡树",
        "tree_birch" => "白桦树",
        "tree_palm" | "tree_palm2" => "棕榈树",
        "maple_tree" | "tree_maple" => "枫树",
        "tree_baomboo" | "tree_bamboo" => "竹子",
        "tree_cactus" | "tree_cactus2" | "tree_cactus3" => "仙人掌",
        "tree_fern" => "蕨类",
        "tree_liana" => "藤蔓",
        "tree_mush" | "tree_mushroom" => "巨型蘑菇",
        "tree_fantasy" => "奇幻树",
        "tree_china" => "桃树",
        "tree_white" => "白树",
        "tangerine_tree" => "橘子树",
        "ice_tree" => "冰树",
        "new_year_tree" => "圣诞树",
        "alien_tree" => "外星灌木",
        "shop_goblin" => "地精商店",
        "shop" => "商店",
        "zombie" => "僵尸",
        "zombie_boss" => "僵尸首领",
        "skeleton" => "骷髅",
        "spider" => "蜘蛛",
        "beholder" => "眼魔",
        "beholder_snowman" => "雪人眼魔",
        "boar" => "野猪",
        "sheep" => "羊",
        "slug" => "蜗牛",
        "beetle" => "甲虫",
        "ghost" => "幽灵",
        "gargoyley" => "石像鬼",
        "goblin" => "哥布林",
        "goblin_elf" => "哥布林精灵",
        "little_dragon" => "小龙",
        "flying_turret_drone" => "飞行炮台无人机",
        "flying_tesla_drone" => "飞行特斯拉无人机",
        "worker" | "worker_female" => "矮人",
        "dwarf_peasant" | "dwarf_peasant_female" => "矮人平民",
        "dwarf_fortress" | "dwarf_fortress_female" => "堡垒矮人",
        "dwarf_fortress_bow" | "dwarf_fortress_bow_female" => "堡垒弓箭手",
        "dwarf_fortress_sword" | "dwarf_fortress_sword_female" => "堡垒剑士",
        "fish_red" => "红鱼",
        "fish_yellow" => "黄鱼",
        "fish_china" => "锦鲤",
        "ball_fish" => "河豚",
        "piranha_deep" => "深海食人鱼",
        "tadpole" => "蝌蚪",
        "rat_king" => "鼠王",
        "cave_goblin_green" => "洞穴绿哥布林",
        "dark_elf_swordsman" => "黑暗精灵剑士",
        "dark_elf_woman" => "黑暗精灵女战士",
        "gargoyley_fire" => "火焰石像鬼",
        "mummy_reptilian" => "蜥蜴木乃伊",
        "mummy_boss_reptilian" => "蜥蜴木乃伊首领",
        "vivern_escort" => "双足飞龙护卫",
        "vivern_goblin" => "哥布林飞龙",
        "walk_pumpkin" => "行走南瓜怪",
        "zombie_fire" => "火焰僵尸",
        "zombie_boss_santa" => "圣诞僵尸首领",
        "zombie_halloween1" | "zombie_halloween2" => "万圣节僵尸",
        "crip_catowl_pet" => "猫头鹰宠物",
        "ww_bee_wave" => "蜜蜂",
        "ww_mosquito_wave" => "蚊子",
        "ww_toothy_wave" => "利齿怪",
        "ww_lizard_priest_stage2" | "ww_lizard_priest_stage3" => "蜥蜴祭司",
        "ww_lizard_warrior_stage2" | "ww_lizard_warrior_stage3" => "蜥蜴战士",
        "ww_lizard_worker_stage2" | "ww_lizard_worker_stage3" => "蜥蜴工人",
        "tf_level_boss_2" | "tf_level_boss_3" => "关卡首领",
        _ => return None,
    })
}

fn load_dict_from_game_dir() -> HashMap<String, String> {
    let mut out = HashMap::with_capacity(8192);
    let Some(game_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
    else {
        return out;
    };

    let mut csv_keys: HashMap<String, String> = HashMap::with_capacity(8192);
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

    // Direct CSV hits (creatures in beastiary_locale.csv, mod IDs in local.csv, block keys, etc.).
    for (k, v) in &csv_keys {
        if !k.ends_with('d') && !k.ends_with("_desc") {
            out.entry(k.clone()).or_insert_with(|| v.clone());
            // Strip trailing `t` title marker so `stonet` also indexes `stone`.
            if let Some(stem) = k.strip_suffix('t') {
                if stem.len() >= 2 {
                    out.entry(stem.to_owned()).or_insert_with(|| v.clone());
                }
            }
        }
    }

    // Gather XML files and split into TWO passes so resources/items/creatures resolve BEFORE blocks!
    let mut res_xmls = Vec::new();
    let mut block_xmls = Vec::new();
    collect_data_xmls(&game_dir.join("data"), &mut res_xmls, &mut block_xmls);
    if let Ok(mods) = fs::read_dir(game_dir.join("mods")) {
        for entry in mods.flatten() {
            let data_dir = entry.path().join("data");
            if data_dir.is_dir() {
                collect_data_xmls(&data_dir, &mut res_xmls, &mut block_xmls);
            }
        }
    }
    res_xmls.sort();
    block_xmls.sort();

    // Pass 1: resources, items, creatures (authoritative titles).
    for path in res_xmls {
        parse_res_and_creature_xml(&path, &csv_keys, &mut out);
    }
    // Pass 2: blocks (link via title=, item=, direct CSV key, or resource="first-count,...").
    for path in block_xmls {
        parse_block_xml(&path, &csv_keys, &mut out);
    }

    // Ensure iconic overrides take precedence over generic `resource="wood-..."` drop names.
    for (k, v) in [
        ("home", "仓库传送门"),
        ("mportal", "魔法传送门"),
        ("tree_pine", "松树"),
        ("twofrt_tree_pine", "松树"),
        ("high_tree_pine", "高松树"),
        ("tree_fir", "冷杉树"),
        ("twofrt_tree_fir", "冷杉树"),
        ("high_tree_fir", "高冷杉树"),
        ("tree_black", "黑树"),
        ("twofrt_tree_black", "黑树"),
        ("high_tree_black", "高黑树"),
        ("tree_oak", "橡树"),
        ("tree_birch", "白桦树"),
        ("tree_palm", "棕榈树"),
        ("tree_palm2", "棕榈树"),
        ("maple_tree", "枫树"),
        ("tree_maple", "枫树"),
        ("tree_baomboo", "竹子"),
        ("tree_bamboo", "竹子"),
        ("tree_cactus", "仙人掌"),
        ("tree_cactus2", "仙人掌"),
        ("tree_cactus3", "仙人掌"),
        ("tree_fern", "蕨类"),
        ("tree_liana", "藤蔓"),
        ("growth_wheat", "小麦"),
        ("dirt", "泥土"),
        ("earth", "泥土"),
    ] {
        out.insert(k.to_owned(), v.to_owned());
    }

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

fn collect_data_xmls(dir: &Path, res_out: &mut Vec<PathBuf>, block_out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let Some(name) = p.file_name().and_then(|s| s.to_str()) else { continue };
        let low = name.to_ascii_lowercase();
        if !low.ends_with(".xml") {
            continue;
        }
        if low.starts_with("blocks") {
            block_out.push(p);
        } else if low.starts_with("craft_resources")
            || low.starts_with("items")
            || low.starts_with("creatures")
        {
            res_out.push(p);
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
        // Column 10 is Simplified Chinese (`chinese`). Ignore English-only placeholders.
        let Some(raw_zh) = cols.nth(9) else { continue };
        let zh = raw_zh.trim();
        if !zh.is_empty() && has_non_ascii(zh) {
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
    } else if has_non_ascii(t) {
        Some(t.to_owned())
    } else {
        csv_keys.get(&t.to_ascii_lowercase()).cloned()
    }
}

fn parse_res_and_creature_xml(
    path: &Path,
    csv_keys: &HashMap<String, String>,
    out: &mut HashMap<String, String>,
) {
    let Ok(bytes) = fs::read(path) else { return };
    let text = String::from_utf8_lossy(&bytes);
    let mut cur_creature: Option<String> = None;

    for line in text.lines() {
        let l = line.trim();
        if l.starts_with("<resource ") || l.starts_with("<item ") {
            let Some(name) = extract_attr(l, "name") else { continue };
            let name_low = name.trim().to_ascii_lowercase();
            if name_low.is_empty() {
                continue;
            }
            if let Some(title) = extract_attr(l, "title").and_then(|t| resolve_title(t, csv_keys)) {
                out.insert(name_low, title);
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

fn parse_block_xml(
    path: &Path,
    csv_keys: &HashMap<String, String>,
    out: &mut HashMap<String, String>,
) {
    let Ok(bytes) = fs::read(path) else { return };
    let text = String::from_utf8_lossy(&bytes);

    for line in text.lines() {
        let l = line.trim();
        if !l.starts_with("<block ") {
            continue;
        }
        let Some(name) = extract_attr(l, "name") else { continue };
        let name_low = name.trim().to_ascii_lowercase();
        if name_low.is_empty() || name_low == "trunk" {
            continue;
        }
        if out.contains_key(&name_low) {
            continue;
        }

        // 1) Explicit title="..." (rare on blocks, kept for mod support)
        if let Some(title) = extract_attr(l, "title").and_then(|t| resolve_title(t, csv_keys)) {
            out.insert(name_low, title);
            continue;
        }

        // 2) Linked item="..." (now resolved reliably because resources/items ran in Pass 1!)
        if let Some(item_ref) = extract_attr(l, "item") {
            let iref = item_ref.trim().to_ascii_lowercase();
            if let Some(zh) = out.get(&iref).cloned().or_else(|| csv_keys.get(&format!("{iref}t")).cloned()) {
                out.insert(name_low, zh);
                continue;
            }
        }

        // 3) Direct CSV key `<name>t`
        if let Some(zh) = csv_keys.get(&format!("{name_low}t")).cloned() {
            out.insert(name_low, zh);
            continue;
        }

        // 4) Dropped resource list: `resource="wood-4,resin-2-50,cone-2"` -> first entry `wood`
        if let Some(res_attr) = extract_attr(l, "resource") {
            let first = res_attr
                .split(',')
                .next()
                .unwrap_or("")
                .split('-')
                .next()
                .unwrap_or("")
                .split('|')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if !first.is_empty() {
                if let Some(zh) = out
                    .get(&first)
                    .cloned()
                    .or_else(|| csv_keys.get(&format!("{first}t")).cloned())
                {
                    out.insert(name_low, zh);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_lookup_handles_trunk_variants_and_prefixes() {
        let mut d = HashMap::new();
        d.insert("tree_pine".to_owned(), "松树".to_owned());
        d.insert("wheat".to_owned(), "小麦".to_owned());
        d.insert("stone".to_owned(), "石头".to_owned());
        d.insert("iron".to_owned(), "铁矿".to_owned());

        assert_eq!(lookup_smart("trunktree_pine_0", &d).as_deref(), Some("松树干"));
        assert_eq!(lookup_smart("trunktree_pine_3", &d).as_deref(), Some("松树干"));
        assert_eq!(lookup_smart("growth_wheat", &d).as_deref(), Some("小麦"));
        assert_eq!(lookup_smart("stone_01", &d).as_deref(), Some("石头"));
        assert_eq!(lookup_smart("earth_iron_03", &d).as_deref(), Some("铁矿"));
        assert_eq!(lookup_smart("coal_spawn0", &d), None);
    }

    #[test]
    fn parse_block_xml_resolves_item_and_resource_after_pass1() {
        let mut csv = HashMap::new();
        csv.insert("woodt".to_owned(), "木材".to_owned());
        csv.insert("libraryt".to_owned(), "图书馆".to_owned());
        let mut out = HashMap::new();
        out.insert("library".to_owned(), "图书馆".to_owned());

        let xml = r#"<root>
            <block name="lib_block" type="entity" item="library" />
            <block name="my_pine" resource="wood-4,resin-2-50" />
            <block name="trunk" resource="wood-2" />
        </root>"#;
        let tmp = std::env::temp_dir().join("ctw_zh_names_test.xml");
        fs::write(&tmp, xml).unwrap();
        parse_block_xml(&tmp, &csv, &mut out);
        let _ = fs::remove_file(&tmp);

        assert_eq!(out.get("lib_block").map(String::as_str), Some("图书馆"));
        assert_eq!(out.get("my_pine").map(String::as_str), Some("木材"));
        assert!(!out.contains_key("trunk"));
    }
}
