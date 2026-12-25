use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::scanner::ensure_backups;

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

// =========================================================================
// Tech Tree Real Parameters + CSV Browser
// =========================================================================

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TechParams {
    pub v2_base_procent: String,       // data/world.xml -> TechTreeV2BaseProcent (default 0.7)
    pub diamond_tech_cost: String,     // data/freetoplay.xml -> tech_cost (default 0.1)
    pub book_ratios: Vec<(String, String, String)>, // (file_name, book_id, x-ratio number e.g. "3")
}

impl Default for TechParams {
    fn default() -> Self {
        Self {
            v2_base_procent: "0.7".to_string(),
            diamond_tech_cost: "0.1".to_string(),
            book_ratios: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct TechNode {
    pub id: String,
    pub display_name: String,
    pub row: usize,
    pub col: usize,
    pub level_gate: Option<u32>,
    pub link_up: bool,    // vertical arrow from (row-1, col) unless '!'
    pub link_left: bool,  // horizontal arrow toward (row, col-1) if '<'
    pub link_right: bool, // horizontal arrow toward (row, col+1) if '>'
    pub items: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct TechTreeFile {
    pub file_name: String,
    pub rows: usize,
    pub cols: usize,
    pub nodes: Vec<TechNode>,
}

pub fn read_tech_params(game_dir: &Path) -> TechParams {
    let mut tp = TechParams::default();

    if let Ok(wt) = read_utf8(&game_dir.join("data").join("world.xml")) {
        let re = Regex::new(r#"<param\s+name="TechTreeV2BaseProcent"\s+value="([^"]+)""#).unwrap();
        if let Some(c) = re.captures(&wt) {
            tp.v2_base_procent = c[1].to_string();
        }
    }
    if let Ok(ft) = read_utf8(&game_dir.join("data").join("freetoplay.xml")) {
        let re = Regex::new(r#"<tech_cost\s+value="([^"]+)""#).unwrap();
        if let Some(c) = re.captures(&ft) {
            tp.diamond_tech_cost = c[1].to_string();
        }
    }

    let re_res = Regex::new(r#"<resource\s+[^>]*?name="(technology_learning_books_\d+)"[^>]*?tech_ratio=x([0-9.]+)"#).unwrap();
    for fname in ["craft_resources_1.xml", "craft_resources_10.xml"] {
        let p = game_dir.join("data").join(fname);
        if let Ok(txt) = read_utf8(&p) {
            for cap in re_res.captures_iter(&txt) {
                tp.book_ratios.push((
                    fname.to_string(),
                    cap[1].to_string(),
                    cap[2].to_string(),
                ));
            }
        }
    }
    tp.book_ratios.sort_by(|a, b| a.1.cmp(&b.1));
    tp
}

pub fn save_tech_params(game_dir: &Path, tp: &TechParams) -> Result<(), String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;

    // 1. world.xml -> TechTreeV2BaseProcent
    let wp = game_dir.join("data").join("world.xml");
    if wp.is_file() && !tp.v2_base_procent.trim().is_empty() {
        let txt = read_utf8(&wp)?;
        let re = Regex::new(r#"(<param\s+name="TechTreeV2BaseProcent"\s+value=")([^"]+)(")"#).unwrap();
        let val = tp.v2_base_procent.trim();
        let out = re.replace(&txt, format!("${{1}}{val}${{3}}")).to_string();
        write_utf8_norm(&wp, &out)?;
    }

    // 2. freetoplay.xml -> tech_cost
    let fp = game_dir.join("data").join("freetoplay.xml");
    if fp.is_file() && !tp.diamond_tech_cost.trim().is_empty() {
        let txt = read_utf8(&fp)?;
        let re = Regex::new(r#"(<tech_cost\s+value=")([^"]+)(")"#).unwrap();
        let val = tp.diamond_tech_cost.trim();
        let out = re.replace(&txt, format!("${{1}}{val}${{3}}")).to_string();
        write_utf8_norm(&fp, &out)?;
    }

    // 3. craft_resources_1.xml & craft_resources_10.xml -> tech_ratio=xN
    for fname in ["craft_resources_1.xml", "craft_resources_10.xml"] {
        let books: Vec<&(String, String, String)> = tp
            .book_ratios
            .iter()
            .filter(|(f, _, _)| f == fname)
            .collect();
        if books.is_empty() {
            continue;
        }
        let p = game_dir.join("data").join(fname);
        if !p.is_file() {
            continue;
        }
        let mut txt = read_utf8(&p)?;
        for (_, book_id, ratio) in books {
            let rv = ratio.trim().trim_start_matches('x').trim_start_matches('X');
            if rv.is_empty() {
                continue;
            }
            let pat = format!(
                r#"(<resource\s+[^>]*?name="{}"[^>]*?tech_ratio=x)([0-9.]+)"#,
                regex::escape(book_id)
            );
            let re = Regex::new(&pat).unwrap();
            txt = re.replace(&txt, format!("${{1}}{rv}")).to_string();
        }
        write_utf8_norm(&p, &txt)?;
    }
    Ok(())
}

fn load_tech_locale_map(game_dir: &Path, lang_col: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let p = game_dir.join("lang").join("tech_locale.csv");
    let Ok(txt) = read_utf8(&p) else {
        return map;
    };
    let mut lines = txt.lines();
    let Some(hdr) = lines.next() else {
        return map;
    };
    let headers: Vec<String> = hdr.split(';').map(|s| s.trim().to_lowercase()).collect();
    let col_idx = headers
        .iter()
        .position(|h| h == lang_col.to_lowercase().as_str())
        .or_else(|| headers.iter().position(|h| h == "chinese"))
        .or_else(|| headers.iter().position(|h| h == "english"))
        .unwrap_or(1);

    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split(';').collect();
        let Some(k) = cols.first().map(|s| s.trim()).filter(|s| !s.is_empty()) else {
            continue;
        };
        let val = cols
            .get(col_idx)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .or_else(|| cols.get(2).map(|s| s.trim()).filter(|s| !s.is_empty()))
            .unwrap_or(k);
        map.insert(k.to_string(), val.to_string());
    }
    map
}

pub fn load_tech_trees(game_dir: &Path) -> Vec<TechTreeFile> {
    load_tech_trees_lang(game_dir, "chinese")
}

pub fn load_tech_trees_lang(game_dir: &Path, lang_col: &str) -> Vec<TechTreeFile> {
    let data_dir = game_dir.join("data");
    let Ok(rd) = fs::read_dir(&data_dir) else {
        return Vec::new();
    };
    let mut files: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.to_lowercase().ends_with("techtree.csv"))
        .collect();
    files.sort_by(|a, b| {
        let da = a.to_lowercase() == "default_techtree.csv";
        let db = b.to_lowercase() == "default_techtree.csv";
        match (da, db) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.cmp(b),
        }
    });

    let locale = load_tech_locale_map(game_dir, lang_col);
    let re_lv = Regex::new(r"level:(\d+)").unwrap();
    let mut trees = Vec::new();
    for fname in files {
        let Ok(txt) = read_utf8(&data_dir.join(&fname)) else {
            continue;
        };
        let mut nodes = Vec::new();
        let mut max_row = 0usize;
        let mut max_col = 4usize;
        let mut row_idx = 0usize;

        for line in txt.lines() {
            if line.trim().is_empty() {
                continue;
            }
            for (col_idx, seg) in line.split(';').enumerate() {
                let s = seg.trim();
                if s.is_empty() || !s.contains('|') {
                    continue;
                }
                let (prefix, rest) = s.split_once('|').unwrap();
                let level_gate = re_lv
                    .captures(prefix)
                    .and_then(|c| c[1].parse::<u32>().ok());
                let link_up = !prefix.contains('!');
                let link_left = prefix.contains('<');
                let link_right = prefix.contains('>');
                let parts: Vec<&str> = rest
                    .split(',')
                    .map(|x| x.trim())
                    .filter(|x| !x.is_empty())
                    .collect();
                if parts.is_empty() {
                    continue;
                }
                let id = parts[0].to_string();
                let display_name = locale.get(&id).cloned().unwrap_or_else(|| id.clone());
                if row_idx + 1 > max_row {
                    max_row = row_idx + 1;
                }
                if col_idx + 1 > max_col {
                    max_col = col_idx + 1;
                }
                nodes.push(TechNode {
                    id,
                    display_name,
                    row: row_idx,
                    col: col_idx,
                    level_gate,
                    link_up,
                    link_left,
                    link_right,
                    items: parts[1..].iter().map(|x| x.to_string()).collect(),
                });
            }
            row_idx += 1;
        }
        trees.push(TechTreeFile {
            file_name: fname,
            rows: max_row,
            cols: max_col,
            nodes,
        });
    }
    trees
}

// =========================================================================
// data/Components/ (142 XMLs)
// =========================================================================

const PRIORITY_COMPONENTS: &[&str] = &[
    "FireTower.xml",
    "MagicTree.xml",
    "HeroShop.xml",
    "IncubatorBehaviour.xml",
    "BloodMoon.xml",
    "CannonBall.xml",
    "BattleToad_Healing.xml",
    "GrottoesStatueHealing.xml",
    "BeetleNestBehaviour.xml",
    "DigWormSpawner.xml",
    "EntSpawner.xml",
];

fn walk_xmls(root: &Path, cur: &Path, out: &mut Vec<String>) {
    let Ok(rd) = fs::read_dir(cur) else {
        return;
    };
    for e in rd.filter_map(|x| x.ok()) {
        let p = e.path();
        if p.is_dir() {
            walk_xmls(root, &p, out);
        } else if p
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.eq_ignore_ascii_case("xml"))
            .unwrap_or(false)
        {
            if let Ok(rel) = p.strip_prefix(root) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
}

pub fn list_component_files(game_dir: &Path) -> Vec<String> {
    let root = game_dir.join("data").join("Components");
    let mut files = Vec::new();
    walk_xmls(&root, &root, &mut files);
    files.sort_by(|a, b| {
        let pa = PRIORITY_COMPONENTS.iter().position(|x| x == a);
        let pb = PRIORITY_COMPONENTS.iter().position(|x| x == b);
        match (pa, pb) {
            (Some(i), Some(j)) => i.cmp(&j),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.cmp(b),
        }
    });
    files
}

#[derive(Clone, Debug)]
pub struct CompField {
    pub label: String,
    pub value: String,
    pub start: usize, // byte offset of value content in raw XML
    pub end: usize,
}

pub fn read_component_raw(game_dir: &Path, rel_path: &str) -> Result<String, String> {
    read_utf8(&game_dir.join("data").join("Components").join(rel_path))
}

pub fn parse_component_fields(raw: &str) -> Vec<CompField> {
    let mut out = Vec::new();
    // 1. <tagName value="..." />
    let re_val = Regex::new(r#"<([A-Za-z_][A-Za-z0-9_]*)\s+value="([^"]*)"\s*/?>"#).unwrap();
    // 2. Named child tags with numeric/short attributes (e.g., <egg name="egg" duration="5" produce="..."/>)
    let re_named = Regex::new(r#"<([A-Za-z_][A-Za-z0-9_]*)\s+[^>]*?name="([^"]+)"[^>]*>"#).unwrap();
    let re_attr = Regex::new(r#"\b(duration|damage|radius|interval|count|cost|healt|health|push|value|spawn|produce|ratio|delay|max_count|min_count|chance|prob)="([^"]*)""#).unwrap();

    for cap in re_val.captures_iter(raw) {
        let tag = &cap[1];
        let m = cap.get(2).unwrap();
        out.push(CompField {
            label: tag.to_string(),
            value: m.as_str().to_string(),
            start: m.start(),
            end: m.end(),
        });
    }

    for cap in re_named.captures_iter(raw) {
        let tag = &cap[1];
        if tag == "state" {
            continue;
        }
        let whole = cap.get(0).unwrap();
        let name = &cap[2];
        for ac in re_attr.captures_iter(whole.as_str()) {
            let attr = &ac[1];
            let am = ac.get(2).unwrap();
            let abs_start = whole.start() + am.start();
            let abs_end = whole.start() + am.end();
            if out.iter().any(|f| f.start == abs_start) {
                continue;
            }
            out.push(CompField {
                label: format!("{tag}[{name}].{attr}"),
                value: am.as_str().to_string(),
                start: abs_start,
                end: abs_end,
            });
        }
    }

    out.sort_by_key(|f| f.start);
    out
}

pub fn save_component_fields(
    game_dir: &Path,
    rel_path: &str,
    raw: &str,
    fields: &[CompField],
) -> Result<String, String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;
    // Apply replacements from back to front so byte offsets remain valid!
    let mut sorted: Vec<&CompField> = fields.iter().collect();
    sorted.sort_by(|a, b| b.start.cmp(&a.start));
    let mut out = raw.to_string();
    for f in sorted {
        if f.end <= out.len() && &out[f.start..f.end] != f.value.as_str() {
            out.replace_range(f.start..f.end, &f.value);
        }
    }
    let path = game_dir.join("data").join("Components").join(rel_path);
    write_utf8_norm(&path, &out)?;
    Ok(out)
}

pub fn save_component_raw(game_dir: &Path, rel_path: &str, raw: &str) -> Result<(), String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;
    let path = game_dir.join("data").join("Components").join(rel_path);
    write_utf8_norm(&path, raw)
}

// =========================================================================
// scripts/*.lua (9 scripts)
// =========================================================================

pub fn list_lua_scripts(game_dir: &Path) -> Vec<String> {
    let dir = game_dir.join("scripts");
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.to_lowercase().ends_with(".lua"))
        .collect();
    files.sort();
    files
}

fn lua_backup_path(game_dir: &Path, name: &str) -> PathBuf {
    game_dir
        .join("extras_backup_orig")
        .join("scripts")
        .join(name)
}

pub fn ensure_lua_backup(game_dir: &Path, name: &str) -> Result<(), String> {
    let bak = lua_backup_path(game_dir, name);
    if !bak.exists() {
        let src = game_dir.join("scripts").join(name);
        if src.is_file() {
            if let Some(parent) = bak.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            fs::copy(&src, &bak).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub fn read_lua_script(game_dir: &Path, name: &str) -> Result<String, String> {
    read_utf8(&game_dir.join("scripts").join(name))
}

pub fn save_lua_script(game_dir: &Path, name: &str, content: &str) -> Result<(), String> {
    ensure_lua_backup(game_dir, name)?;
    fs::write(game_dir.join("scripts").join(name), content.as_bytes())
        .map_err(|e| format!("保存 Lua 失败: {e}"))
}

pub fn restore_lua_script(game_dir: &Path, name: &str) -> Result<String, String> {
    let bak = lua_backup_path(game_dir, name);
    if !bak.is_file() {
        return Err(format!("未找到原版备份：{}", bak.display()));
    }
    let dst = game_dir.join("scripts").join(name);
    fs::copy(&bak, &dst).map_err(|e| e.to_string())?;
    read_utf8(&dst)
}

pub fn component_param_cn(label: &str) -> &'static str {
    let key = label
        .rsplit('.')
        .next()
        .unwrap_or(label)
        .to_lowercase();
    match key.as_str() {
        "spawn_duration" => "生成/刷新周期（秒），改小刷得更快",
        "max_population" => "最大种群/同时存在数量上限",
        "base_population" => "基础种群/初始生成数量",
        "levelup_ratio" => "随关卡等级提升的缩放倍率",
        "cooldown" => "触发冷却时间（秒），改小更频繁",
        "damage" | "ball_damage" => "造成的基础伤害数值",
        "radius" => "作用/判定/爆炸半径（格）",
        "activity_radius" => "激活/索敌/攻击半径（格）",
        "distance_to_warehouse" => "距离仓库的生成/活动距离（格）",
        "healt" | "health" => "生命值上限",
        "push" => "击退力度（水平,垂直）",
        "push_decrease_healt" => "被击退碰撞造成的额外伤害",
        "duration" => "持续时间（秒）",
        "interval" => "执行/触发间隔（秒）",
        "interval_days" => "触发间隔（游戏天数）",
        "period" => "周期范围（最小值|最大值，天或秒）",
        "population" => "每次刷出数量范围（最小值|最大值）",
        "growth_duration" => "生长周期耗时（秒），改小长得快",
        "drop_interval" => "掉落间隔范围（最小,最大，秒）",
        "drop_count" => "累计最大掉落次数范围（最小,最大）",
        "start_drop_count" => "初始立即可掉落数量",
        "max_height" => "最大生长高度（格）",
        "resources" => "掉落/产出物品（格式: 物品-数量-概率%）",
        "start_level" => "开始生效/出现的关卡等级",
        "start_cost" => "初始花费（金币/钻石）",
        "cost_ratio" => "每次购买后的价格递增倍率",
        "max_cost" => "最高价格上限",
        "fire_ammo" => "发射的弹药/投射物 ID",
        "fire_sound" => "开火/攻击音效名",
        "target_clan" => "攻击目标阵营（如 monsters 怪物）",
        "targets" => "作用目标类型（敌人/盟友等）",
        "hostility" => "敌对属性（hostile 敌对 / friendly 友好）",
        "clan" => "所属阵营（dwarfs 矮人 / monsters 怪物）",
        "id" => "单位或逻辑标识 ID",
        "mob" | "spawn" => "刷出的怪物/生物 ID（| 分隔为随机池）",
        "produce" => "孵化/产出的生物或物品 ID",
        "spine" => "骨骼动画资源名（建议勿乱改）",
        "bone" => "特效/弹药挂点骨骼名（建议勿乱改）",
        "remove_after_dead" => "死亡/损坏后是否移除（true/false）",
        "on_broken_tag" => "损毁时触发的事件标签",
        "max_count" => "最大数量上限",
        "min_count" => "最小数量下限",
        "chance" | "prob" => "触发概率",
        "ratio" => "倍率/系数",
        "delay" => "延迟时间（秒）",
        _ => {
            if key.contains("duration") || key.contains("time") {
                "时间/持续时长参数（通常为秒，改小更快）"
            } else if key.contains("cooldown") || key.contains("interval") || key.contains("period") || key.contains("delay") {
                "冷却/间隔/周期参数（改小触发更频繁）"
            } else if key.contains("radius") || key.contains("distance") || key.contains("range") {
                "范围/半径/距离参数（单位通常为格）"
            } else if key.contains("damage") || key.contains("attack") {
                "伤害/攻击力参数"
            } else if key.contains("pop") || key.contains("count") || key.contains("limit") {
                "数量/种群/上限参数"
            } else if key.contains("cost") || key.contains("price") {
                "价格/消耗参数"
            } else if key.contains("ratio") || key.contains("scale") || key.contains("mult") {
                "倍率/缩放系数"
            } else if key.contains("chance") || key.contains("prob") {
                "概率参数"
            } else if key.contains("healt") || key.contains("hp") {
                "生命值参数"
            } else if key.contains("spawn") || key.contains("mob") {
                "生成/刷怪相关配置"
            } else if key.contains("sound") || key.contains("anim") || key.contains("spine") {
                "音效/动画表现参数（一般无需修改）"
            } else if key.contains("speed") {
                "速度参数（改大更快）"
            } else {
                "组件参数（可切上方「XML 原文」查看上下文）"
            }
        }
    }
}

pub fn lua_script_hint(name: &str) -> &'static str {
    match name {
        "skeleton_drop.lua" => "骷髅事件刷怪：改 math.random(1,5) > 4 调概率，改 for i=1,5 do 调一次刷怪数。",
        "rat_drop.lua" => "老鼠事件刷怪：触发时调用 world:spawn(\"rat\", ...)，可换怪物 ID 或加循环。",
        "ww_bullet_drop.lua" => "奇境 DLC 子弹掉落：按 level / maxLevel 概率刷新，改 maxLevel 可调概率曲线。",
        "ww_warrior_drop.lua" => "奇境 DLC 战士刷新：按 level / maxLevel 概率刷新，改 maxLevel 可调概率曲线。",
        "game.lua" => "关卡生命周期：setWaterDeadline(23) 控制水位上限，底部 disallowResource 可禁资源。",
        "generate.lua" => "世界生成规则：沙漠神庙、灯塔、地下克拉肯 Boss 生成逻辑。",
        "lighthouse.lua" => "灯塔建筑与宝箱生成坐标逻辑。",
        "lighthouse_chest_OnCrash.lua" => "打破灯塔宝箱掉落的 3 张配方卷轴（lighthouse_part1/2/3）。",
        "common.lua" => "公共 Lua 工具函数（地形搜索 searchPlatform / deepcompare）。",
        _ => "自定义 Lua 脚本，修改前已自动备份到 extras_backup_orig/scripts/。",
    }
}
