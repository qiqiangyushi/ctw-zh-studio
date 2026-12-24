use std::collections::HashMap;
use std::fs;
use std::path::Path;

use regex::Regex;

use crate::catalog::LocaleDicts;
use crate::scanner::ensure_backups;

const RU_ZH_JSON: &str = include_str!("../../src/ru_zh_dict.json");
const DOC_TXT_CSV: &str = include_str!("../../docs/TXT和CSV参数中文说明.md");
const DOC_OTHER: &str = include_str!("../../docs/其他可修改文件与说明.md");

pub fn load_ru_zh_dict() -> HashMap<String, String> {
    serde_json::from_str(RU_ZH_JSON).unwrap_or_default()
}

pub fn is_target_xml(fname: &str) -> bool {
    let re = Regex::new(
        r"^(exp|quests|world|initial_equipment|wave|wishes|pandora_events|beastiary|freetoplay|blocks|craft_resources|creatures|items|recipes)(_\d+)?\.xml$",
    )
    .unwrap();
    re.is_match(fname)
}

fn strip_numeric_suffix(fname: &str) -> String {
    let re = Regex::new(r"_\d+(\.xml)$").unwrap();
    re.replace(fname, "$1").to_string()
}

fn safe_comment(text: &str) -> String {
    let mut s = text.replace(['\r', '\n', '\t'], " ");
    let ws = Regex::new(r"\s+").unwrap();
    s = ws.replace_all(&s, " ").trim().to_string();
    while s.contains("--") {
        s = s.replace("--", "—");
    }
    if s.ends_with('-') {
        s.push(' ');
    }
    format!("<!-- {s} -->")
}

fn exp_cmd_cn(cmd: &str) -> &str {
    match cmd {
        "crash_block" => "破坏/挖掘任意方块",
        "dig_inclusion" => "挖掘矿脉/内含物",
        "new_recipe" => "首次发现新配方",
        "kill_animal" => "击杀动物",
        "kill_monster" => "击杀怪物",
        "craft_recipe" => "合成配方",
        "build_block" => "建造方块",
        "build_house" => "建成庇护所/房屋",
        _ => cmd,
    }
}

fn world_param_cn(name: &str) -> Option<&'static str> {
    Some(match name {
        "pointAndClickRadius" => "鼠标点选/指令交互半径",
        "SkillTaskMinCount" => "触发指派技能矮人的同类任务最少数量(默认5)",
        "HouseOutBlocksDurabilityRatio" => "屋外建造方块的耐久系数(0.5=50%)",
        "WorkerRunTotalTimeLimit" => "矮人单次寻路总时间上限(秒)",
        "WorkerRunPerPointTimeLimit" => "经过单个路径点的时间上限(秒)",
        "InvalidTaskLifeTime" => "不可达任务自动删除时间(秒)",
        "DiaryMaxViewQuests" => "日志同时显示最大激活任务数",
        "BlockSize" => "单个方块像素尺寸(慎改)",
        "DayTime" => "白天持续时间(秒)",
        "NightTime" => "夜晚持续时间(秒)",
        "RiseFallTime" => "昼夜交替过渡时间(秒)",
        "ChanceOfBreak" => "摔落/滑落基础概率(%)",
        "BreakAgainTime" => "再次滑落冷却时间(秒)",
        "DirectControlSpeedRatio" => "直接控制矮人移速倍率",
        "SatietyDecrement" => "空闲时饱食度衰减周期(秒)",
        "SatietyDecrementRun" => "工作时饱食度衰减周期(秒)",
        "HealtRestoreTime" => "饱食度>7时回1点血耗时(秒)",
        "MaxInSeqDigCount" => "单矮人连续挖掘最大格数",
        "AutoSaveTime" => "自动存档间隔(秒)",
        "HouseMinArea" => "判定为房屋的最小面积(格)",
        "HouseTotemRadius" => "图腾作用覆盖半径(格)",
        "ManaRestoreTime" => "回1点法力耗时(秒，改小更快)",
        "WaterSlowDown" => "水中移动速度系数",
        "LiftCapacity" => "电梯单次最大载重/人数",
        "MinMoneyStart" => "关卡开局最少初始金币",
        "ItemsCollectDistance" => "矮人自动拾取装备距离",
        "DefaultMagicPortalTime" => "魔法传送门默认持续时间(秒)",
        "MonstersCrashMaxCount" => "同时破坏同一方块怪物上限",
        _ => return None,
    })
}

fn creature_param_cn(tag: &str) -> Option<&'static str> {
    Some(match tag {
        "ai" => "AI行为类型",
        "path_code" => "寻路通行编码(慎改)",
        "height" => "碰撞高度(像素)",
        "width" => "碰撞宽度(像素)",
        "scale" => "动画缩放比例",
        "healt" => "最大生命值",
        "satiety" => "最大饱食度",
        "walk_speed" => "行走速度(矮人建议<=2倍，过高易卡墙)",
        "climbs_speed" => "爬墙速度(建议<=2倍)",
        "climbs_ladder_speed" => "爬梯速度(建议<=2倍)",
        "laden_speed" => "负重移速",
        "radius" => "碰撞/交互半径",
        "fall_height" => "无伤摔落高度(格)",
        "capacity" => "背包/搬运容量",
        "rest_healt" => "低血线回去休息百分比",
        "attack" => "基础攻击力",
        "base_armor" => "基础护甲系数",
        "shot_time" => "攻击间隔(秒)",
        "water_die_time" => "水下窒息时间(秒)",
        "resources" => "击杀掉落：格式=物品-数量-概率%",
        _ => return None,
    })
}

pub fn skill_cn(name: &str) -> &'static str {
    match name {
        "logger" => "伐木",
        "miner" => "采矿",
        "fisher" => "钓鱼",
        "swordsman" => "战斗",
        "archer" => "射击",
        "cook" => "烹饪",
        "smith" => "锻造",
        "carpenter" => "木工",
        "mage" => "法师",
        "miller" => "碾磨",
        "hunter" => "狩猎",
        "climber" => "攀爬",
        "swimmer" => "游泳",
        "stonecutter" => "石匠",
        _ => "",
    }
}

fn skill_note(name: &str) -> Option<&'static str> {
    Some(match name {
        "logger" => "伐木：按技能%提高砍树速度",
        "miner" => "采矿：按技能%提高挖矿速度（默认1）",
        "fisher" => "钓鱼：按技能%提高钓鱼速度",
        "swordsman" => "战斗：按技能%提高近战伤害加成",
        "archer" => "射击：按技能%提高远程射击加成",
        "cook" => "烹饪：按技能%×2提高做菜速度",
        "smith" => "锻造：按技能%×2提高锻造速度",
        "carpenter" => "木工：按技能%×2提高木工制造速度",
        "mage" => "法师：按技能%提高魔法加成",
        "miller" => "碾磨：按技能%×2提高碾磨速度",
        "hunter" => "狩猎：按技能%×2提高狩猎效率",
        "climber" => "攀爬：提高徒手攀爬速度并降低滑落概率",
        "swimmer" => "游泳：按技能%×3减慢溺水掉血",
        "stonecutter" => "石匠：按技能%提高石材加工速度",
        _ => return None,
    })
}

fn has_cyrillic(s: &str) -> bool {
    s.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))
}

fn translate_comments(text: &str, ru_zh: &HashMap<String, String>) -> (String, usize) {
    let re = Regex::new(r"(?s)<!--(.*?)-->").unwrap();
    let ws = Regex::new(r"\s+").unwrap();
    let mut rep = 0usize;
    let out = re
        .replace_all(text, |caps: &regex::Captures| {
            let raw = &caps[1];
            if !has_cyrillic(raw) {
                return caps[0].to_string();
            }
            let key = ws.replace_all(raw, " ").trim().to_string();
            if let Some(zh) = ru_zh.get(&key) {
                rep += 1;
                safe_comment(zh)
            } else {
                caps[0].to_string()
            }
        })
        .to_string();
    (out, rep)
}

fn build_line_comment(
    base: &str,
    line: &str,
    dicts: &LocaleDicts,
    tag_re: &Regex,
    attr_re: &Regex,
) -> Option<String> {
    let tcap = tag_re.captures(line)?;
    let tag = &tcap[1];
    let attrs_s = &tcap[2];
    let mut attrs: HashMap<&str, &str> = HashMap::new();
    for ac in attr_re.captures_iter(attrs_s) {
        attrs.insert(ac.get(1).unwrap().as_str(), ac.get(2).unwrap().as_str());
    }

    let msg = match base {
        "exp.xml" if tag == "exp" => {
            let cmd = attrs.get("cmd").copied().unwrap_or("");
            format!("经验：{} | first=首次经验 value=重复经验", exp_cmd_cn(cmd))
        }
        "exp.xml" if tag == "achi" => {
            let cmd = attrs.get("cmd").copied().unwrap_or("");
            format!("成就经验：{} | count=次数 first=奖励经验", exp_cmd_cn(cmd))
        }
        "world.xml" if tag == "param" => {
            let n = attrs.get("name").copied().unwrap_or("");
            let desc = world_param_cn(n).unwrap_or(n);
            format!("世界参数：{desc}")
        }
        "quests.xml" if tag == "quest" => {
            let cn = dicts.lookup_name(
                attrs.get("name").copied().unwrap_or(""),
                attrs.get("title").copied().unwrap_or(""),
            );
            let nm = if cn.is_empty() {
                attrs.get("name").copied().unwrap_or("")
            } else {
                cn.as_str()
            };
            format!("任务：{nm} | 可在其下加 <awards exp=\"99999\" resources=\"物品-数量\"/> 改奖励")
        }
        "initial_equipment.xml" if tag == "equip" => {
            let n = attrs.get("name").copied().unwrap_or("");
            let cn = dicts.lookup_name(n, "");
            format!("开局物品：{} | count=数量 levels=生效关卡", if cn.is_empty() { n } else { &cn })
        }
        "wave.xml" if tag == "ratio" => {
            let n = attrs.get("name").copied().unwrap_or("");
            let cn = dicts.lookup_name(n, "");
            format!("波次怪物：{} | weight=权重", if cn.is_empty() { n } else { &cn })
        }
        "beastiary.xml" if tag == "beast" => {
            let c = attrs.get("creature").copied().unwrap_or("");
            let cn = dicts.beast.get(c).map(|s| s.as_str()).unwrap_or(c);
            format!("图鉴：{cn}")
        }
        "blocks.xml" if tag == "block" => {
            let n = attrs.get("name").copied().unwrap_or("");
            let cn = dicts.lookup_name(n, attrs.get("title").copied().unwrap_or(""));
            let mut parts = vec![format!("方块：{}", if cn.is_empty() { n } else { &cn })];
            if let Some(ex) = attrs.get("extract") {
                parts.push(format!("extract=挖掘耗时({ex}，改小秒挖)"));
            }
            if let Some(r) = attrs.get("resource") {
                if !r.is_empty() {
                    parts.push(format!("resource掉落:{r}（名-量-概率%）"));
                }
            }
            parts.join(" | ")
        }
        "craft_resources.xml" if tag == "resource" => {
            let n = attrs.get("name").copied().unwrap_or("");
            let cn = dicts.lookup_name(n, attrs.get("title").copied().unwrap_or(""));
            let mut parts = vec![format!("物品：{}", if cn.is_empty() { n } else { &cn })];
            if let Some(sc) = attrs.get("shop_cost") {
                let cnt = attrs.get("shop_count").copied().unwrap_or("1");
                parts.push(format!("商店:{cnt}个/{sc}币"));
            }
            parts.join(" | ")
        }
        "creatures.xml" if tag == "creature" => {
            let n = attrs.get("name").copied().unwrap_or("");
            let cn = if n == "worker" {
                "矮人矿工(worker)".to_string()
            } else {
                let x = dicts.lookup_name(n, "");
                if x.is_empty() { n.to_string() } else { x }
            };
            format!("生物：{cn}")
        }
        "creatures.xml" => {
            let desc = creature_param_cn(tag)?;
            format!("{tag}：{desc}")
        }
        "items.xml" if tag == "item" => {
            let n = attrs.get("name").copied().unwrap_or("");
            let cn = dicts.lookup_name(n, attrs.get("title").copied().unwrap_or(""));
            format!("场景物体：{}", if cn.is_empty() { n } else { &cn })
        }
        "recipes.xml" if tag == "recipe" => {
            let n = attrs.get("name").copied().unwrap_or("");
            let prod = attrs.get("produce").copied().unwrap_or("");
            let pb = prod.split('=').next().unwrap_or(n);
            let cn = dicts.lookup_name(pb, "");
            format!(
                "配方：{} | produce=产出({prod}，改=后数字增产)",
                if cn.is_empty() { n } else { &cn }
            )
        }
        _ => return None,
    };

    Some(safe_comment(&msg))
}

pub fn annotate_xml_text(
    fname: &str,
    raw: &str,
    dicts: &LocaleDicts,
    ru_zh: &HashMap<String, String>,
) -> (String, usize, usize) {
    let base = strip_numeric_suffix(fname);
    let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let (translated_text, tr_count) = translate_comments(raw, ru_zh);

    let tag_re = Regex::new(r"^\s*<([A-Za-z_][\w:.\-]*)\s+([^>]*?)/?>\s*(?:<!--.*-->)?\s*$").unwrap();
    let attr_re = Regex::new(r#"([A-Za-z_][\w:.\-]*)\s*=\s*"([^"]*)""#).unwrap();

    let mut out = Vec::new();
    let mut inserted = 0usize;
    let mut in_comment = false;

    for line in translated_text.split('\n') {
        let line_clean = line.trim_end_matches('\r');
        out.push(line_clean.to_string());

        let trimmed = line_clean.trim();
        if in_comment {
            if trimmed.contains("-->") {
                in_comment = false;
            }
            continue;
        }
        if trimmed.starts_with("<!--") {
            if !trimmed.contains("-->") {
                in_comment = true;
            }
            continue;
        }
        if let Some(comment) = build_line_comment(&base, line_clean, dicts, &tag_re, &attr_re) {
            let indent: String = line_clean
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            out.push(format!("{indent}{comment}"));
            inserted += 1;
        }
    }

    let mut final_text = out.join(nl);
    // Normalize legacy windows-1251 XML header to UTF-8
    let hdr_re = Regex::new(r#"(?i)(<\?xml[^>]*?encoding=["'])windows-1251(["'])"#).unwrap();
    final_text = hdr_re.replace(&final_text, "${1}utf-8${2}").to_string();

    (final_text, inserted, tr_count)
}

pub fn copy_docs_to_game(game_dir: &Path, logs: &mut Vec<String>) {
    let _ = fs::write(game_dir.join("TXT和CSV参数中文说明.md"), DOC_TXT_CSV);
    let _ = fs::write(game_dir.join("其他可修改文件与说明.md"), DOC_OTHER);
    logs.push("已写入 2 份中文参数说明 MD 文档到游戏根目录。".to_string());
}

pub fn run_annotation_pipeline(game_dir: &Path, logs: &mut Vec<String>) -> Result<(usize, usize, usize), String> {
    let data_dir = game_dir.join("data");
    if !data_dir.is_dir() {
        return Err("未找到 data/ 目录，如为 main.pak 请先解包。".to_string());
    }
    ensure_backups(game_dir, logs)?;

    let bak_data = game_dir.join("data_backup_orig");
    let ru_zh = load_ru_zh_dict();
    let dicts = LocaleDicts::load(&game_dir.join("lang"));
    logs.push(format!(
        "已加载本地词典：物品={} 任务={} 生物={} 科技={} | 俄中词典={}",
        dicts.res.len(),
        dicts.quests.len(),
        dicts.beast.len(),
        dicts.tech.len(),
        ru_zh.len()
    ));

    let mut xml_files = 0usize;
    let mut total_ins = 0usize;
    let mut total_tr = 0usize;

    let rd = fs::read_dir(&bak_data).map_err(|e| e.to_string())?;
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();

    for src in entries {
        let Some(fname) = src.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !is_target_xml(fname) {
            continue;
        }
        let Ok(raw_bytes) = fs::read(&src) else {
            continue;
        };
        let has_bom = raw_bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
        let txt = String::from_utf8_lossy(if has_bom { &raw_bytes[3..] } else { &raw_bytes });
        let (new_txt, ins, tr) = annotate_xml_text(fname, &txt, &dicts, &ru_zh);
        let mut out_bytes = Vec::with_capacity(new_txt.len() + 3);
        if has_bom {
            out_bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        }
        out_bytes.extend_from_slice(new_txt.as_bytes());
        fs::write(data_dir.join(fname), out_bytes).map_err(|e| e.to_string())?;
        xml_files += 1;
        total_ins += ins;
        total_tr += tr;
    }

    // Components Russian comments
    let comp_bak = bak_data.join("Components");
    if comp_bak.is_dir() {
        let mut stack = vec![comp_bak.clone()];
        while let Some(dir) = stack.pop() {
            if let Ok(rd) = fs::read_dir(&dir) {
                for ent in rd.flatten() {
                    let p = ent.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else if p.extension().and_then(|e| e.to_str()) == Some("xml") {
                        if let Ok(raw) = fs::read_to_string(&p) {
                            if has_cyrillic(&raw) {
                                let (nt, tr) = translate_comments(&raw, &ru_zh);
                                if tr > 0 {
                                    if let Ok(rel) = p.strip_prefix(&comp_bak) {
                                        let dst = data_dir.join("Components").join(rel);
                                        if let Some(parent) = dst.parent() {
                                            let _ = fs::create_dir_all(parent);
                                        }
                                        let _ = fs::write(&dst, nt);
                                        total_tr += tr;
                                        xml_files += 1;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // skills.xml
    let skills_bak = game_dir
        .join("extras_backup_orig")
        .join("lang_Chinese_data")
        .join("skills.xml");
    let skills_dst = game_dir
        .join("lang")
        .join("Chinese")
        .join("data")
        .join("skills.xml");
    if skills_bak.is_file() {
        if let Ok(raw) = fs::read_to_string(&skills_bak) {
            let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
            let (t, tr) = translate_comments(&raw, &ru_zh);
            total_tr += tr;
            let re = Regex::new(r#"<skill\s+name="([^"]+)""#).unwrap();
            let mut lines = Vec::new();
            for line in t.lines() {
                lines.push(line.to_string());
                if let Some(cap) = re.captures(line) {
                    if let Some(note) = skill_note(&cap[1]) {
                        let indent: String = line
                            .chars()
                            .take_while(|c| *c == ' ' || *c == '\t')
                            .collect();
                        lines.push(format!("{indent}<!-- {note} -->"));
                        total_ins += 1;
                    }
                }
            }
            let _ = fs::write(&skills_dst, lines.join(nl));
            xml_files += 1;
        }
    }

    // Lua scripts
    let lua_headers = [
        ("common.lua", "-- 【公共工具脚本】提供 searchPlatform 与 deepcompare\n"),
        ("game.lua", "-- 【关卡生命周期脚本】控制地下/奇境水位限制等\n"),
        ("generate.lua", "-- 【世界生成脚本】生成沙漠神庙、灯塔与地下 kraken Boss\n"),
        ("lighthouse.lua", "-- 【灯塔生成脚本】生成灯塔与宝箱\n"),
        ("lighthouse_chest_OnCrash.lua", "-- 【灯塔宝箱掉落】掉落 lighthouse_part1/2/3\n"),
        ("rat_drop.lua", "-- 【老鼠事件】生成 1 只 rat\n"),
        ("skeleton_drop.lua", "-- 【骷髅事件】20%概率生成 5 只 tf_skeleton\n"),
        ("ww_bullet_drop.lua", "-- 【奇境事件】按等级/5概率生成 ww_bullet\n"),
        ("ww_warrior_drop.lua", "-- 【奇境事件】按等级/5概率生成 ww_warrior\n"),
    ];
    let lua_bak = game_dir.join("extras_backup_orig").join("scripts");
    for (name, hdr) in lua_headers {
        let src = lua_bak.join(name);
        let dst = game_dir.join("scripts").join(name);
        if src.is_file() {
            if let Ok(raw) = fs::read_to_string(&src) {
                let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
                let _ = fs::write(dst, format!("{}{}", hdr.replace('\n', nl), raw));
            }
        }
    }

    copy_docs_to_game(game_dir, logs);
    logs.push(format!(
        "完成！处理 XML={xml_files} 个，新增中文注释={total_ins} 条，汉化俄文={total_tr} 条。"
    ));
    Ok((xml_files, total_ins, total_tr))
}
