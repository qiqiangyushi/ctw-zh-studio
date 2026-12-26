use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;

use crate::catalog::ItemEntry;
use crate::scanner::ensure_backups;

/// DLC filter options matching actual `dlc="..."` attributes in `craft_resources*.xml`.
pub const DLC_FILTERS: &[(&str, &str)] = &[
    ("all_dlc", "全部 DLC"),
    ("base", "本体 / 免费更新"),
    ("temples", "东方神庙 (temples)"),
    ("highland_dlc", "孤山 / 高地 (highland)"),
    ("two_fortress_dlc", "双子要塞 (two_fortress)"),
    ("primalcraft_dlc", "原始工艺 (primalcraft)"),
    ("wonderwood_dlc", "奇幻森林 (wonderwood)"),
    ("ufo_dlc", "外星入侵 (ufo)"),
    ("monsters_dlc", "怪物来袭 (monsters)"),
    ("rooms_dlc", "废弃密室 (rooms)"),
    ("grottoes_dlc", "地下岩洞 (grottoes)"),
    ("heroes_dlc", "英雄 (heroes)"),
    ("magic_mirror_dlc", "魔镜 (magic_mirror)"),
];

/// Map / biome filter options matching actual attributes in `resource_bind.xml`.
pub const MAP_FILTERS: &[(&str, &str)] = &[
    ("all_map", "全部地图"),
    ("usual_medium", "森林 / 平原"),
    ("usual_desert", "沙漠"),
    ("usual_cold", "雪地"),
    ("underground", "地下世界"),
    ("lonely_mountain", "孤山"),
    ("dlc_temples", "东方神庙"),
    ("biome1", "冰封 / 特殊群系"),
    ("primalcraft", "原始工艺"),
    ("two_fortress", "双子要塞"),
    ("all", "通用 (all=true)"),
    ("unbound", "未受限（无绑定限制）"),
];

pub fn dlc_label(key: &str) -> &'static str {
    DLC_FILTERS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, l)| *l)
        .unwrap_or("本体 / 免费更新")
}

pub fn map_label(key: &str) -> &'static str {
    MAP_FILTERS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, l)| *l)
        .unwrap_or("未知地图")
}

#[derive(Clone, Debug)]
pub struct ItemModEntry {
    pub file_name: String,
    pub name: String,
    pub cn_name: String,
    pub application: String,
    pub class_name: String,
    pub shop_count: String,
    pub shop_cost: String,
    pub properties: String,
    pub icon_path: Option<PathBuf>,
    pub dlc: String,            // "" = base game, else e.g. "highland_dlc"
    pub map_tags: Vec<String>,  // resource_bind true keys; empty = not restricted by resource_bind
    pub in_bind_file: bool,     // whether `res` appears in resource_bind.xml
}

impl ItemModEntry {
    pub fn matches_dlc(&self, filter: &str) -> bool {
        match filter {
            "all_dlc" => true,
            "base" => self.dlc.is_empty(),
            k => self.dlc == k,
        }
    }

    pub fn matches_map(&self, filter: &str) -> bool {
        match filter {
            "all_map" => true,
            "unbound" => !self.in_bind_file,
            "all" => self.map_tags.iter().any(|t| t == "all"),
            k => self.map_tags.iter().any(|t| t == k),
        }
    }
    pub fn category_key(&self) -> &'static str {
        let app = self.application.to_lowercase();
        let cls = self.class_name.to_lowercase();
        if app == "equip" {
            if matches!(cls.as_str(), "weapon" | "axe" | "pick" | "bow" | "staff" | "tool" | "pickaxe")
                || self.prop_get("attack").is_some()
                || self.prop_get("build").is_some()
            {
                "weapon"
            } else {
                "armor"
            }
        } else if app == "food" {
            "food"
        } else if matches!(app.as_str(), "block" | "furniture") {
            "build"
        } else {
            "other"
        }
    }

    pub fn prop_get(&self, key: &str) -> Option<String> {
        let k_low = key.to_lowercase();
        for tok in self.properties.split(',') {
            let t = tok.trim();
            if t.is_empty() {
                continue;
            }
            if let Some((k, v)) = t.split_once('=') {
                if k.trim().to_lowercase() == k_low {
                    return Some(v.trim().to_string());
                }
            }
        }
        None
    }

    pub fn prop_has_flag(&self, flag: &str) -> bool {
        let f_low = flag.to_lowercase();
        self.properties.split(',').any(|tok| {
            let t = tok.trim().to_lowercase();
            if t == f_low {
                return true;
            }
            if let Some((k, v)) = t.split_once('=') {
                return k.trim() == f_low && v.trim() == "true";
            }
            false
        })
    }

    pub fn is_no_shop(&self) -> bool {
        self.prop_has_flag("no_shop")
    }

    pub fn set_prop_kv(&mut self, key: &str, val: &str) {
        let k_low = key.to_lowercase();
        let val_trim = val.trim();
        let mut parts: Vec<String> = Vec::new();
        let mut replaced = false;
        for tok in self.properties.split(',') {
            let t = tok.trim();
            if t.is_empty() {
                continue;
            }
            if let Some((k, _)) = t.split_once('=') {
                if k.trim().to_lowercase() == k_low {
                    if !val_trim.is_empty() {
                        parts.push(format!("{key}={val_trim}"));
                    }
                    replaced = true;
                    continue;
                }
            } else if t.to_lowercase() == k_low {
                if !val_trim.is_empty() {
                    parts.push(format!("{key}={val_trim}"));
                }
                replaced = true;
                continue;
            }
            parts.push(t.to_string());
        }
        if !replaced && !val_trim.is_empty() {
            parts.push(format!("{key}={val_trim}"));
        }
        self.properties = parts.join(",");
    }

    pub fn set_prop_flag(&mut self, flag: &str, enabled: bool) {
        let f_low = flag.to_lowercase();
        let mut parts: Vec<String> = self
            .properties
            .split(',')
            .map(|s| s.trim())
            .filter(|t| {
                if t.is_empty() {
                    return false;
                }
                if t.to_lowercase() == f_low {
                    return false;
                }
                if let Some((k, _)) = t.split_once('=') {
                    if k.trim().to_lowercase() == f_low {
                        return false;
                    }
                }
                true
            })
            .map(|s| s.to_string())
            .collect();
        if enabled {
            parts.push(flag.to_string());
        }
        self.properties = parts.join(",");
    }

    pub fn set_no_shop(&mut self, no_shop: bool) {
        let mut parts: Vec<String> = self
            .properties
            .split(',')
            .map(|s| s.trim())
            .filter(|t| {
                if t.is_empty() {
                    return false;
                }
                let low = t.to_lowercase();
                if low == "no_shop" {
                    return false;
                }
                if let Some((k, _)) = low.split_once('=') {
                    if k.trim() == "no_shop" {
                        return false;
                    }
                }
                true
            })
            .map(|s| s.to_string())
            .collect();
        if no_shop {
            parts.push("no_shop".to_string());
        }
        self.properties = parts.join(",");
    }
}

#[derive(Clone, Debug)]
pub struct BindEntry {
    pub res: String,
    pub cn_name: String,
    pub icon_path: Option<PathBuf>,
    pub attrs: Vec<(String, bool)>,
    pub conflict_note: &'static str,
}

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

fn comment_ranges(s: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        if &bytes[i..i + 4] == b"<!--" {
            let start = i;
            if let Some(rel) = s[i + 4..].find("-->") {
                let end = i + 4 + rel + 3;
                ranges.push((start, end));
                i = end;
            } else {
                ranges.push((start, bytes.len()));
                break;
            }
        } else {
            i += 1;
        }
    }
    ranges
}

fn in_comment(pos: usize, ranges: &[(usize, usize)]) -> bool {
    ranges.iter().any(|&(a, b)| pos >= a && pos < b)
}

fn attr_val(re: &Regex, text: &str) -> String {
    re.captures(text)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .unwrap_or_default()
}

pub fn load_item_mods(game_dir: &Path, catalog: &[ItemEntry]) -> Vec<ItemModEntry> {
    let data_dir = game_dir.join("data");
    let Ok(rd) = fs::read_dir(&data_dir) else {
        return Vec::new();
    };
    let mut files: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| {
            let l = n.to_lowercase();
            l == "craft_resources.xml"
                || (l.starts_with("craft_resources_") && l.ends_with(".xml"))
        })
        .collect();
    files.sort_by(|a, b| {
        let ba = a.eq_ignore_ascii_case("craft_resources.xml");
        let bb = b.eq_ignore_ascii_case("craft_resources.xml");
        match (ba, bb) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.cmp(b),
        }
    });

    let mut cat_map: HashMap<String, (&str, Option<PathBuf>)> = HashMap::with_capacity(catalog.len());
    for it in catalog {
        cat_map.insert(it.item_id.to_lowercase(), (&it.cn_name, it.icon_path.clone()));
    }

    // Cross-reference `resource_bind.xml` for per-map availability badges & filters.
    let binds = load_bind_entries(game_dir, catalog);
    let mut bind_map: HashMap<String, Vec<String>> = HashMap::with_capacity(binds.len());
    for b in &binds {
        let true_keys: Vec<String> = b
            .attrs
            .iter()
            .filter(|(_, v)| *v)
            .map(|(k, _)| k.clone())
            .collect();
        bind_map
            .entry(b.res.to_lowercase())
            .and_modify(|existing| {
                for k in &true_keys {
                    if !existing.contains(k) {
                        existing.push(k.clone());
                    }
                }
            })
            .or_insert(true_keys);
    }

    let re_res = Regex::new(r#"(?s)<resource\s+[^>]*?/?>"#).unwrap();
    let re_name = Regex::new(r#"name="([^"]+)""#).unwrap();
    let re_app = Regex::new(r#"application="([^"]*)""#).unwrap();
    let re_cls = Regex::new(r#"class="([^"]*)""#).unwrap();
    let re_sc = Regex::new(r#"shop_count="([^"]*)""#).unwrap();
    let re_sp = Regex::new(r#"shop_cost="([^"]*)""#).unwrap();
    let re_pr = Regex::new(r#"properties="([^"]*)""#).unwrap();
    let re_dlc = Regex::new(r#"dlc="([^"]*)""#).unwrap();

    let mut out = Vec::new();
    for fname in files {
        let path = data_dir.join(&fname);
        let Ok(txt) = read_utf8(&path) else {
            continue;
        };
        let cmts = comment_ranges(&txt);
        for m in re_res.find_iter(&txt) {
            if in_comment(m.start(), &cmts) {
                continue;
            }
            let tag = m.as_str();
            let name = attr_val(&re_name, tag);
            if name.is_empty() {
                continue;
            }
            let low = name.to_lowercase();
            let (cn_name, icon_path) = cat_map
                .get(&low)
                .map(|(cn, ip)| (cn.to_string(), ip.clone()))
                .unwrap_or_else(|| (name.clone(), None));
            let in_bind_file = bind_map.contains_key(&low);
            let map_tags = bind_map.get(&low).cloned().unwrap_or_default();
            let dlc = attr_val(&re_dlc, tag).trim().to_lowercase();
            out.push(ItemModEntry {
                file_name: fname.clone(),
                name,
                cn_name,
                application: attr_val(&re_app, tag),
                class_name: attr_val(&re_cls, tag),
                shop_count: attr_val(&re_sc, tag),
                shop_cost: attr_val(&re_sp, tag),
                properties: attr_val(&re_pr, tag),
                icon_path,
                dlc,
                map_tags,
                in_bind_file,
            });
        }
    }
    out
}

fn replace_or_insert_attr(tag: &str, attr: &str, val: &str) -> String {
    let pat = format!(r#"{}="[^"]*""#, regex::escape(attr));
    let re = Regex::new(&pat).unwrap();
    if re.is_match(tag) {
        return re.replace(tag, format!(r#"{attr}="{val}""#)).to_string();
    }
    let is_self = tag.trim_end().ends_with("/>");
    let close = if is_self { "/>" } else { ">" };
    let base = tag.trim_end().trim_end_matches(close).trim_end();
    format!(r#"{base} {attr}="{val}"{}"#, if is_self { " />" } else { ">" })
}

pub fn save_item_mod(game_dir: &Path, entry: &ItemModEntry) -> Result<(), String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;
    let path = game_dir.join("data").join(&entry.file_name);
    let txt = read_utf8(&path)?;
    let cmts = comment_ranges(&txt);
    let pat = format!(r#"(?s)<resource\s+[^>]*?name="{}"[^>]*?/?>"#, regex::escape(&entry.name));
    let re = Regex::new(&pat).unwrap();
    let Some(m) = re.find_iter(&txt).find(|m| !in_comment(m.start(), &cmts)) else {
        return Err(format!("未在 {} 中找到物品 {}", entry.file_name, entry.name));
    };
    let mut tag = m.as_str().to_string();
    tag = replace_or_insert_attr(&tag, "properties", &entry.properties);
    if !entry.shop_count.trim().is_empty() {
        tag = replace_or_insert_attr(&tag, "shop_count", entry.shop_count.trim());
    }
    if !entry.shop_cost.trim().is_empty() {
        tag = replace_or_insert_attr(&tag, "shop_cost", entry.shop_cost.trim());
    }
    let mut out = String::with_capacity(txt.len() + 64);
    out.push_str(&txt[..m.start()]);
    out.push_str(&tag);
    out.push_str(&txt[m.end()..]);
    write_utf8_norm(&path, &out)
}

pub fn restore_single_item_from_backup(game_dir: &Path, entry: &ItemModEntry) -> Result<ItemModEntry, String> {
    let bak_path = game_dir.join("data_backup_orig").join(&entry.file_name);
    if !bak_path.is_file() {
        return Err(format!("未找到原版备份 {}", bak_path.display()));
    }
    let txt = read_utf8(&bak_path)?;
    let cmts = comment_ranges(&txt);
    let pat = format!(r#"(?s)<resource\s+[^>]*?name="{}"[^>]*?/?>"#, regex::escape(&entry.name));
    let re = Regex::new(&pat).unwrap();
    let Some(m) = re.find_iter(&txt).find(|m| !in_comment(m.start(), &cmts)) else {
        return Err(format!("原版备份中未找到物品 {}", entry.name));
    };
    let tag = m.as_str();
    let re_sc = Regex::new(r#"shop_count="([^"]*)""#).unwrap();
    let re_sp = Regex::new(r#"shop_cost="([^"]*)""#).unwrap();
    let re_pr = Regex::new(r#"properties="([^"]*)""#).unwrap();
    let mut restored = entry.clone();
    restored.shop_count = attr_val(&re_sc, tag);
    restored.shop_cost = attr_val(&re_sp, tag);
    restored.properties = attr_val(&re_pr, tag);
    save_item_mod(game_dir, &restored)?;
    Ok(restored)
}

/// Items known to collide when `dlc_temples` and `all="true"` are both forced enabled.
/// (Documented in 3DMGame tid=6174333 replies 30#/31#: duplicate wooden table & chair breaking workbench/library recipes.)
fn bind_conflict_note(res: &str) -> &'static str {
    match res {
        "table_wooden" | "table_china" => "双木桌冲突：工作台配方不认替身",
        "chair" | "chair_china" => "双木椅冲突：图书馆配方不认替身",
        "sofa" | "sofa_china" => "DLC 互斥沙发（易重名）",
        "chair_leather" | "chair_leather_china" => "DLC 互斥皮椅（易重名）",
        "locker3" | "locker_china" => "DLC 互斥柜子（易重名）",
        "wall_stucco" | "wall_stucco_china" => "DLC 互斥墙面（易重名）",
        "bed_02" | "bed_china" => "DLC 互斥床（易重名）",
        "wheat" | "rice" => "DLC 互斥农作物（小麦/水稻）",
        "totem" | "totem_china" => "DLC 互斥图腾",
        "ordinary_shirt" | "ordinary_shirt1" | "ordinary_shirt2" | "ordinary_shirt_fem1" => "DLC 互斥基础服装",
        _ => "",
    }
}

pub fn load_bind_entries(game_dir: &Path, catalog: &[ItemEntry]) -> Vec<BindEntry> {
    let path = game_dir.join("data").join("resource_bind.xml");
    let Ok(txt) = read_utf8(&path) else {
        return Vec::new();
    };
    let cmts = comment_ranges(&txt);
    let mut cat_map: HashMap<String, (&str, Option<PathBuf>)> = HashMap::with_capacity(catalog.len());
    for it in catalog {
        cat_map.insert(it.item_id.to_lowercase(), (&it.cn_name, it.icon_path.clone()));
    }
    let re_bind = Regex::new(r#"(?s)<bind\s+[^>]*?/>"#).unwrap();
    let re_attr = Regex::new(r#"([A-Za-z0-9_]+)="([^"]*)""#).unwrap();

    let mut out = Vec::new();
    for m in re_bind.find_iter(&txt) {
        if in_comment(m.start(), &cmts) {
            continue;
        }
        let mut res = String::new();
        let mut attrs = Vec::new();
        for cap in re_attr.captures_iter(m.as_str()) {
            let k = cap[1].to_string();
            let v = cap[2].to_string();
            if k == "res" {
                res = v;
            } else {
                attrs.push((k, v.eq_ignore_ascii_case("true")));
            }
        }
        if res.is_empty() {
            continue;
        }
        let (cn_name, icon_path) = cat_map
            .get(&res.to_lowercase())
            .map(|(cn, ip)| (cn.to_string(), ip.clone()))
            .unwrap_or_else(|| (res.clone(), None));
        let conflict_note = bind_conflict_note(&res);
        out.push(BindEntry {
            res,
            cn_name,
            icon_path,
            attrs,
            conflict_note,
        });
    }
    out
}

/// Applies safe cross-biome unlock: sets `false` -> `true` on non-conflicting bindings only,
/// preserving all bindings (e.g. 207 Steam entries) and skipping `dlc_temples` duplicate-recipe pairs
/// plus `primalcraft="false"` overrides.
pub fn safe_unlock_binds(entries: &mut [BindEntry]) -> (usize, usize) {
    let mut unlocked_rows = 0usize;
    let mut skipped_conflict = 0usize;
    for e in entries.iter_mut() {
        if !e.conflict_note.is_empty() {
            skipped_conflict += 1;
            continue;
        }
        let mut changed = false;
        for (k, v) in &mut e.attrs {
            if k == "primalcraft" || k == "dlc_temples" {
                continue;
            }
            if !*v {
                *v = true;
                changed = true;
            }
        }
        if changed {
            unlocked_rows += 1;
        }
    }
    (unlocked_rows, skipped_conflict)
}

/// Flips every `false` attribute -> `true` directly in the current game's `resource_bind.xml`
/// (including new DLC tags like `primalcraft` / `dlc_temples`), preserving all existing bindings.
pub fn force_unlock_all_binds(entries: &mut [BindEntry]) -> usize {
    let mut unlocked_rows = 0usize;
    for e in entries.iter_mut() {
        let mut changed = false;
        for (_, v) in &mut e.attrs {
            if !*v {
                *v = true;
                changed = true;
            }
        }
        if changed {
            unlocked_rows += 1;
        }
    }
    unlocked_rows
}

pub fn unlock_binds_for_map(entries: &mut [BindEntry], map_key: &str) -> (usize, usize) {
    let mut unlocked = 0usize;
    let mut skipped_conflict = 0usize;
    for e in entries.iter_mut() {
        if !e.conflict_note.is_empty() {
            skipped_conflict += 1;
            continue;
        }
        let mut hit = false;
        for (k, v) in &mut e.attrs {
            if k == map_key {
                hit = true;
                if !*v {
                    *v = true;
                    unlocked += 1;
                }
            }
        }
        if !hit && matches!(map_key, "usual_medium" | "usual_desert" | "usual_cold" | "underground" | "lonely_mountain" | "dlc_temples" | "biome1" | "two_fortress") {
            e.attrs.push((map_key.to_string(), true));
            unlocked += 1;
        }
    }
    (unlocked, skipped_conflict)
}

pub fn save_bind_entries(game_dir: &Path, entries: &[BindEntry]) -> Result<(), String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;
    let path = game_dir.join("data").join("resource_bind.xml");
    let txt = read_utf8(&path)?;
    let cmts = comment_ranges(&txt);

    // Map by (res, occurrence index) so duplicate entries like `flag1` stay untouched accurately
    let mut by_res: HashMap<&str, Vec<&BindEntry>> = HashMap::new();
    for e in entries {
        by_res.entry(e.res.as_str()).or_default().push(e);
    }
    let mut seen_count: HashMap<String, usize> = HashMap::new();

    let re_bind = Regex::new(r#"(?s)<bind\s+[^>]*?/>"#).unwrap();
    let re_res = Regex::new(r#"res="([^"]+)""#).unwrap();

    let mut out = String::with_capacity(txt.len() + 128);
    let mut last = 0usize;
    for m in re_bind.find_iter(&txt) {
        if in_comment(m.start(), &cmts) {
            continue;
        }
        let res = attr_val(&re_res, m.as_str());
        let idx = seen_count.entry(res.clone()).or_insert(0);
        let cur_idx = *idx;
        *idx += 1;
        if let Some(list) = by_res.get(res.as_str()) {
            if let Some(entry) = list.get(cur_idx) {
                let mut rebuilt = format!(r#"<bind res="{}""#, entry.res);
                for (k, v) in &entry.attrs {
                    rebuilt.push_str(&format!(r#" {k}="{}""#, if *v { "true" } else { "false" }));
                }
                rebuilt.push_str("/>");
                out.push_str(&txt[last..m.start()]);
                out.push_str(&rebuilt);
                last = m.end();
            }
        }
    }
    out.push_str(&txt[last..]);
    write_utf8_norm(&path, &out)
}

pub fn restore_resource_bind(game_dir: &Path) -> Result<(), String> {
    let bak = game_dir.join("data_backup_orig").join("resource_bind.xml");
    let dst = game_dir.join("data").join("resource_bind.xml");
    if !bak.is_file() {
        return Err(format!("未找到原版备份 {}", bak.display()));
    }
    fs::copy(&bak, &dst).map_err(|e| format!("恢复失败: {e}"))?;
    Ok(())
}
