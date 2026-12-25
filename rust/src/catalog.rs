use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;

#[derive(Clone, Debug)]
pub struct ItemEntry {
    pub item_id: String,
    pub cn_name: String,
    pub desc: String,
    pub category: &'static str, // res | equip | food | block | furniture
    pub icon_path: Option<PathBuf>,
    pub order: i32,
}

pub const CATEGORIES: &[(&str, &str)] = &[
    ("all", "全部"),
    ("res", "资源/材料"),
    ("equip", "装备/工具"),
    ("food", "食物"),
    ("block", "方块"),
    ("furniture", "家具"),
];

pub struct LocaleDicts {
    pub res: HashMap<String, String>,
    pub quests: HashMap<String, String>,
    pub beast: HashMap<String, String>,
    pub tech: HashMap<String, String>,
    pub local: HashMap<String, String>,
}

impl LocaleDicts {
    pub fn load(lang_dir: &Path) -> Self {
        Self::load_with_col(lang_dir, "chinese")
    }

    pub fn load_with_col(lang_dir: &Path, col_name: &str) -> Self {
        let mut res = HashMap::new();
        let mut quests = HashMap::new();
        let mut beast = HashMap::new();
        let mut tech = HashMap::new();
        let mut local = HashMap::new();

        if lang_dir.is_dir() {
            if let Ok(rd) = fs::read_dir(lang_dir) {
                let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
                files.sort();
                for p in &files {
                    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if name.starts_with("craft_resources") && name.ends_with(".csv") {
                        read_csv_col(p, col_name, &mut res);
                    } else if name.starts_with("local") && name.ends_with(".csv") {
                        read_csv_col(p, col_name, &mut local);
                    }
                }
            }
            read_csv_col(&lang_dir.join("quests.csv"), col_name, &mut quests);
            read_csv_col(&lang_dir.join("beastiary_locale.csv"), col_name, &mut beast);
            read_csv_col(&lang_dir.join("tech_locale.csv"), col_name, &mut tech);
        }

        Self {
            res,
            quests,
            beast,
            tech,
            local,
        }
    }

    pub fn lookup_name(&self, name_attr: &str, title_attr: &str) -> String {
        if !title_attr.is_empty() {
            let k = title_attr.strip_prefix('%').unwrap_or(title_attr);
            for m in [&self.res, &self.quests, &self.local, &self.beast] {
                if let Some(v) = m.get(k) {
                    return v.clone();
                }
            }
        }
        if !name_attr.is_empty() {
            for m in [&self.beast, &self.res, &self.local] {
                if let Some(v) = m.get(name_attr) {
                    return v.clone();
                }
            }
            let mut chars = name_attr.chars();
            if let Some(first) = chars.next() {
                let cand = format!("{}{}T", first.to_uppercase(), chars.as_str());
                if let Some(v) = self.res.get(&cand) {
                    return v.clone();
                }
            }
        }
        String::new()
    }
}

fn read_csv_col(path: &Path, col_name: &str, target: &mut HashMap<String, String>) {
    let Ok(raw) = fs::read_to_string(path) else {
        return;
    };
    let text = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let mut lines = text.lines();
    let Some(header) = lines.next() else {
        return;
    };
    let cols: Vec<String> = header.split(';').map(|s| s.trim().to_lowercase()).collect();
    let Some(ki) = cols.iter().position(|c| c == "key") else {
        return;
    };
    let ci = cols
        .iter()
        .position(|c| c == col_name)
        .or_else(|| cols.iter().position(|c| c == "english"))
        .or_else(|| cols.iter().position(|c| c == "chinese"));
    let Some(ci) = ci else {
        return;
    };
    let fallback_en = cols.iter().position(|c| c == "english");
    for line in lines {
        let parts: Vec<&str> = line.split(';').collect();
        if parts.len() > ki {
            let k = parts[ki].trim();
            if k.is_empty() {
                continue;
            }
            let mut v = parts.get(ci).copied().unwrap_or("").trim();
            if v.is_empty() {
                if let Some(ei) = fallback_en {
                    v = parts.get(ei).copied().unwrap_or("").trim();
                }
            }
            if !v.is_empty() {
                target.entry(k.to_string()).or_insert_with(|| v.to_string());
            }
        }
    }
}

fn classify(app: &str, cls: &str) -> &'static str {
    let a = app.to_lowercase();
    if matches!(a.as_str(), "mining" | "money" | "halfstuff") {
        return "res";
    }
    if a == "equip"
        || matches!(
            cls,
            "weapon" | "helmet" | "armor" | "boots" | "axe" | "pick" | "tool"
        )
    {
        return "equip";
    }
    if a == "food" {
        return "food";
    }
    if a == "block" {
        return "block";
    }
    if a == "furniture" {
        return "furniture";
    }
    "res"
}

fn resolve_icon(game_dir: &Path, file_attr: &str) -> Option<PathBuf> {
    if file_attr.is_empty() {
        return None;
    }
    let rel = file_attr.replace('\\', "/");
    let rel = rel.trim_start_matches('/');
    let p = game_dir.join(rel);
    if p.is_file() {
        return Some(p);
    }
    if !rel.to_lowercase().ends_with(".png") {
        let p2 = game_dir.join(format!("{rel}.png"));
        if p2.is_file() {
            return Some(p2);
        }
    }
    None
}

pub fn load_item_catalog(game_dir: &Path, dicts: &LocaleDicts) -> Vec<ItemEntry> {
    let data_dir = game_dir.join("data");
    if !data_dir.is_dir() {
        return Vec::new();
    }
    let res_re = Regex::new(r"<resource\s+([^>]*?)/?>").unwrap();
    let attr_re = Regex::new(r#"([A-Za-z_][\w:.\-]*)\s*=\s*"([^"]*)""#).unwrap();
    let mut seen: HashMap<String, ItemEntry> = HashMap::new();

    if let Ok(rd) = fs::read_dir(&data_dir) {
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let n = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                n.starts_with("craft_resources") && n.ends_with(".xml")
            })
            .collect();
        files.sort();

        for p in files {
            let Ok(raw) = fs::read_to_string(&p) else {
                continue;
            };
            let text = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
            for cap in res_re.captures_iter(text) {
                let attrs_s = &cap[1];
                let mut map: HashMap<&str, &str> = HashMap::new();
                for ac in attr_re.captures_iter(attrs_s) {
                    map.insert(ac.get(1).unwrap().as_str(), ac.get(2).unwrap().as_str());
                }
                let item_id = map.get("name").copied().unwrap_or("").trim();
                if item_id.is_empty() {
                    continue;
                }
                let title_raw = map.get("title").copied().unwrap_or("");
                let desc_raw = map.get("desc").copied().unwrap_or("");
                let tk = title_raw.strip_prefix('%').unwrap_or(title_raw);
                let dk = desc_raw.strip_prefix('%').unwrap_or(desc_raw);
                let cn_name = dicts
                    .res
                    .get(tk)
                    .cloned()
                    .unwrap_or_else(|| {
                        let ln = dicts.lookup_name(item_id, "");
                        if ln.is_empty() {
                            item_id.to_string()
                        } else {
                            ln
                        }
                    });
                let desc = dicts.res.get(dk).cloned().unwrap_or_default();
                let app = map.get("application").copied().unwrap_or("");
                let cls = map.get("class").copied().unwrap_or("");
                let icon_path = resolve_icon(game_dir, map.get("file").copied().unwrap_or(""));
                let order = map
                    .get("order")
                    .and_then(|s| s.parse::<i32>().ok())
                    .unwrap_or(999_999);

                let entry = ItemEntry {
                    item_id: item_id.to_string(),
                    cn_name,
                    desc,
                    category: classify(app, cls),
                    icon_path: icon_path.clone(),
                    order,
                };
                match seen.get(item_id) {
                    None => {
                        seen.insert(item_id.to_string(), entry);
                    }
                    Some(prev) if prev.icon_path.is_none() && icon_path.is_some() => {
                        seen.insert(item_id.to_string(), entry);
                    }
                    _ => {}
                }
            }
        }
    }

    let mut items: Vec<ItemEntry> = seen.into_values().collect();
    items.sort_by(|a, b| {
        let ra = if a.icon_path.is_some() && a.cn_name != a.item_id { 0 } else { 1 };
        let rb = if b.icon_path.is_some() && b.cn_name != b.item_id { 0 } else { 1 };
        ra.cmp(&rb)
            .then(a.order.cmp(&b.order))
            .then(a.cn_name.cmp(&b.cn_name))
    });
    items
}

#[cfg(feature = "gui")]
pub fn load_texture_from_png(
    ctx: &egui::Context,
    path: &Path,
    size: u32,
) -> Option<egui::TextureHandle> {
    let img = image::open(path).ok()?.to_rgba8();
    let resized = image::imageops::thumbnail(&img, size, size);
    let mut canvas = image::RgbaImage::new(size, size);
    let ox = (size.saturating_sub(resized.width())) / 2;
    let oy = (size.saturating_sub(resized.height())) / 2;
    image::imageops::overlay(&mut canvas, &resized, ox as i64, oy as i64);
    let color_image = egui::ColorImage::from_rgba_unmultiplied(
        [size as usize, size as usize],
        canvas.as_raw(),
    );
    Some(ctx.load_texture(
        path.to_string_lossy().to_string(),
        color_image,
        egui::TextureOptions::LINEAR,
    ))
}
