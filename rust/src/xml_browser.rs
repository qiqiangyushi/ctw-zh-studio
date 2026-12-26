use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;

use crate::annotator::load_ru_zh_dict;
use crate::app_data_dir;
use crate::catalog::{ItemEntry, LocaleDicts};
use crate::scanner::ensure_backups;

// =========================================================================
// 1. properties="..." Real-time Chinese Translator
// =========================================================================

pub fn translate_single_prop(token: &str) -> (String, String) {
    let t = token.trim();
    if t.is_empty() {
        return (String::new(), String::new());
    }
    if let Some((k, v)) = t.split_once('=') {
        let key = k.trim();
        let val = v.trim();
        let desc = match key {
            "attack" => format!("攻击力 {val}（倍率如 x3 代表 3 倍）"),
            "speed" => format!("攻速/动作速度 {val}（越大越快）"),
            "build" => format!("挖矿/建造速度 {val}（越大越快）"),
            "get_healt" => format!("攻击吸血 {val}（伤害按百分比回血）"),
            "regen_healt" => format!("自动回血 {val}（饰品/装备持续回血）"),
            "generate_mana" => format!("自动回蓝速率 {val}（穿戴后持续回蓝）"),
            "mana" => format!("回复法力值 {val}（法力药水效果）"),
            "healt" => {
                if val.starts_with('-') {
                    format!("扣除/伤害生命值 {val}")
                } else {
                    format!("回复/增加生命值 +{val}")
                }
            }
            "satiety" => format!("回复饱食度 {val}"),
            "armor" => format!("护甲加成 {val}"),
            "max_health_modifier" => format!("生命上限加成 {val}"),
            "mage_skill_armor" => format!("魔法/法师抗性 {val}"),
            "undead_armor" => format!("亡灵抗性 {val}"),
            "fire_armor" => format!("火焰抗性 {val}"),
            "poison_armor" => format!("毒素抗性 {val}"),
            "water_armor" => format!("水下/冰抗性 {val}"),
            "skill" => format!("加成技能类型：{val}"),
            "skill_value" => format!("对应技能经验/效果加成 {val}"),
            "craft_time" => format!("制作耗时倍率 {val}"),
            "tech_ratio" => format!("科技书学习速度倍率 {val}"),
            "use_mana" => format!("施法消耗法力 {val} 点（改 0 免费）"),
            "time" => {
                if val == "-1" {
                    "持续时间：永久 (-1)".to_string()
                } else {
                    format!("持续时间：{val} 秒")
                }
            }
            "radius" => format!("作用范围半径：{val} 格"),
            "range" => format!("生效距离范围：{val}"),
            "distance" => format!("武器射程/攻击距离：{val} 格"),
            "accuracy" => format!("命中率：{val}（1 为必中，0.9 为 90%）"),
            "missile_targets" => format!("弹道穿透目标数：{val} 个"),
            "missile_downgrade" => format!("穿透伤害衰减：{val}（0 为无衰减）"),
            "missile_speed" => format!("弹道飞行速度：{val}"),
            "missile_gravity" => format!("弹道重力下坠：{val}（0 为纯直线）"),
            "missile_effect" => format!("弹道粒子特效：{val}"),
            "count" => format!("数量/次数：{val}"),
            "max_count" => format!("最大数量上限：{val}"),
            "dead_radius" => format!("半径 {val} 格内不长植物/不刷杂物"),
            "dead_radius_x" => format!("横向 {val} 格禁长植物"),
            "dead_radius_y" => format!("纵向 {val} 格禁长植物"),
            "nodig_under" => format!("下方 {val} 格禁止挖掘"),
            "buildonp" => format!("必须建造在 {val} 上"),
            "creature" => format!("作用生物范围：{val}"),
            "exclude_by_name" => format!("排除对象：{val}"),
            "color" => format!("颜色 RGB：{val}"),
            "create_sound" => format!("触发音效：{val}"),
            "ani_items" => format!("手持/装备动画物品：{val}"),
            "dskin" => format!("矮人穿戴皮肤贴图：{val}"),
            "damage" => format!("伤害值：{val}"),
            "light" => format!("发光半径：{val}"),
            "cost" => format!("消耗/价格：{val}"),
            "level" => format!("等级要求/数值：{val}"),
            _ => format!("自定义参数：{val}"),
        };
        return (t.to_string(), desc);
    }

    let flag_desc = match t {
        // Shop & inventory
        "no_shop" => "禁止在商店出售（移除后可上架商店）",
        "no_char_inv" => "不进入矮人个人背包",
        "no_back_craft" => "不可反向拆解/分解",
        "allow_craft" => "允许直接制作",
        "vip" => "VIP/高优先级物资标记",
        "save_profile" => "保存到玩家档案",
        "library_book" => "科技图书馆书籍标记",
        "elixir" => "药剂/消耗品",
        // Weapons & tools
        "base_weapon" => "基础武器标记",
        "base_hair" => "保留基础发型（不完全遮头）",
        "apply_tool1" => "作为采集/工作主工具槽 1",
        "apply_tool2" => "作为采集/工作副工具槽 2",
        "dagger" => "匕首类武器",
        "sword" => "剑类武器",
        "axe" => "斧类工具/武器",
        "pickaxe" => "镐类挖掘工具",
        "hammer" => "锤类工具/武器",
        "bow" => "弓类远程武器",
        "staff" => "法杖类武器",
        "arrow" => "箭矢/弹药",
        "infinity_count" => "无限弹药/不消耗数量",
        "missile_through" => "穿透目标继续飞行",
        "missile_unstuck" => "弹道不卡地形/不钉墙",
        "iron" => "铁质材质标记",
        "wood" => "木质材质标记",
        "stone" => "石质材质标记",
        "silver" => "银质材质标记",
        "gold" => "金质材质标记",
        "mithril" => "秘银材质标记",
        // Armor & slots
        "helmet" => "头盔槽位",
        "armor" => "护甲槽位",
        "boots" => "靴子槽位",
        "shield" => "盾牌槽位",
        "ring" => "戒指饰品",
        "amulet" => "护符饰品",
        "cloak" => "披风槽位",
        // Blocks & world objects
        "wall" => "可作为房屋墙体使用",
        "shine" => "发光/高亮效果",
        "removable" => "可手动拆除回收",
        "dig_machine" => "挖掘机实体标记",
        "can_fall" => "受重力影响可下落",
        "destructable" => "可被破坏",
        "stayin" => "原地常驻不随重力掉落",
        "portal_block" => "主传送门部件标记",
        "server_entity" => "联机/同步实体标记",
        "device" => "功能设施/工作台设备",
        "lab" => "炼金/魔法实验室设备",
        "elevator" => "电梯组件",
        "trolley" => "矿车",
        "trolley_switch" => "矿车道岔",
        "goblins_camp" => "哥布林营地标记",
        "bed" => "床铺/休息家具",
        "chair" => "椅子/坐具",
        "table" => "桌子家具",
        "door" => "门类方块",
        "window" => "窗户类方块",
        "torch" => "火把/照明光源",
        "food" => "可食用食物",
        "drink" => "可饮用饮品",
        "seed" => "种子/种植类",
        // Magic flags
        "magic" => "魔法法术标记（不计入建造检测）",
        "magic_portal" => "魔法传送门效果",
        "magic_portal_biome" => "跨群系传送门（橙）",
        "magic_portal_biome_green" => "跨群系传送门（绿）",
        "magic_light" => "魔法照明光球效果",
        "magic_forest" => "魔法森林催生效果",
        "magic_compas" => "魔法寻宝指南针效果",
        "magic_horn" => "集结号角效果",
        "magic_imp" => "召唤小鬼效果",
        "magic_fireball" => "火球轰炸效果",
        "magic_icearrow" => "冰箭冻结效果",
        "magic_rain" => "降雨/浇水效果",
        "magic_collect" => "魔法一键收集资源效果",
        "magic_explosion" => "大爆炸破坏/伤害效果",
        "mana_generator" => "法力生成器装置",
        "static_portal" => "固定传送门装置",
        "magic_spark" => "电磁/电击火花效果",
        _ => "游戏内置标记（保留即可）",
    };
    (t.to_string(), flag_desc.to_string())
}

pub fn translate_properties_cn(props: &str) -> Vec<(String, String)> {
    props
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(translate_single_prop)
        .collect()
}

// =========================================================================
// 2. Beginner-friendly Chinese File / Tag / Attribute Dictionaries
// =========================================================================

pub fn xml_file_cn(rel_path: &str) -> String {
    let low = rel_path.replace('\\', "/").to_ascii_lowercase();
    let fname = low.rsplit('/').next().unwrap_or(&low);
    if low.starts_with("components/") {
        return "高级组件参数".to_string();
    }
    if low.starts_with("editor/") || low.starts_with("anieditor/") {
        return "编辑器/动画配置".to_string();
    }
    let stem = fname.strip_suffix(".xml").unwrap_or(fname);
    // Strip trailing _N DLC suffix for readable labels
    let (base, dlc_tag) = if let Some(idx) = stem.rfind('_') {
        let suf = &stem[idx + 1..];
        if !suf.is_empty() && suf.chars().all(|c| c.is_ascii_digit()) {
            (&stem[..idx], format!(" (DLC{suf})"))
        } else {
            (stem, String::new())
        }
    } else {
        (stem, String::new())
    };

    let desc = match base {
        "creatures" => "矮人与生物属性/怪物掉落",
        "blocks" => "方块/矿石/树木与挖矿掉落",
        "craft_resources" => "物品/武器/护甲/商店与属性",
        "craft_recipes" | "recipes" => "合成配方与制作需求",
        "items" => "法术蓝耗/工作台/场景物体",
        "world" => "世界规则/回蓝速度/昼夜时长",
        "exp" => "各种行为获得经验值",
        "resource_bind" => "跨地图资源与配方解锁限制",
        "freetoplay" => "钻石消耗/科技解锁系数",
        "initial_equipment" => "新开档初始自带背包",
        "quest_awards" | "quests" => "任务与砍树奖励配置",
        "pandora_events" | "events" => "随机事件/怪物袭击配置",
        "borders" => "地图边界与背景配置",
        "sounds" => "音效路径与音量配置",
        "animations" | "animation" | "backup_full_animations" => "角色与物体动画帧",
        "templates" => "建筑与地形模板",
        "colors" => "游戏颜色与光照配色",
        "beastiary" => "怪物图鉴与分类",
        "achievements" => "成就条件配置",
        "hints" | "tutorial" => "新手提示与教程",
        "shop" | "hero_shop" => "商店与英雄商店配置",
        "skills" => "14 项技能经验倍率",
        "waves" => "怪物波次袭击配置",
        "biomes" => "生物群系与地形规则",
        _ => "游戏数据配置",
    };
    format!("{desc}{dlc_tag}")
}

pub fn translate_drops_cn(raw: &str, catalog: &[ItemEntry]) -> Vec<(String, String)> {
    let mut name_map: HashMap<&str, &str> = HashMap::new();
    for e in catalog {
        if !e.cn_name.is_empty() && e.cn_name != e.item_id {
            name_map.insert(e.item_id.as_str(), e.cn_name.as_str());
        }
    }
    let mut out = Vec::new();
    for tok in raw.split(',') {
        let t = tok.trim();
        if t.is_empty() {
            continue;
        }
        let parts: Vec<&str> = t.split('-').collect();
        let id = parts[0].trim();
        let cn = name_map
            .get(id)
            .copied()
            .or_else(|| creature_fallback_cn(id))
            .unwrap_or(id);
        let desc = match parts.len() {
            1 => format!("{cn} ×1（100%）"),
            2 => format!("{cn} ×{}（100%）", parts[1].trim()),
            _ => format!("{cn} ×{}（概率 {}%）", parts[1].trim(), parts[2].trim()),
        };
        out.push((t.to_string(), desc));
    }
    out
}

pub fn is_tech_or_media_attr(node_tag: &str, attr_name: &str) -> bool {
    is_tech_or_media_param(node_tag, attr_name, "")
}

pub fn is_tech_or_media_param(node_tag: &str, attr_name: &str, param_key: &str) -> bool {
    if !param_key.is_empty() {
        let pk = param_key.to_ascii_lowercase();
        if pk.starts_with("sound_")
            || pk.ends_with("_bone")
            || pk.ends_with("_bones")
            || pk.ends_with("_effect")
            || pk.ends_with("_skin")
            || pk.ends_with("_event")
            || pk.starts_with("effect_")
            || pk.starts_with("ani_")
            || matches!(
                pk.as_str(),
                "draw_offset"
                    | "panel"
                    | "core_slot"
                    | "rail_res"
                    | "bridge_res"
                    | "wheel_radius_coeff"
            )
        {
            return true;
        }
    }
    if matches!(
        node_tag,
        "ani"
            | "hit"
            | "step"
            | "ambient"
            | "die"
            | "skins"
            | "sound"
            | "path_code"
            | "magic_stuff_end_bone"
            | "ai"
            | "die_sound"
            | "attack_sound"
            | "move_sound"
            | "hurt_sound"
            | "voice"
            | "spine"
            | "effect"
            | "particles"
    ) {
        return true;
    }
    matches!(
        attr_name,
        "file"
            | "spine"
            | "spine_ani"
            | "spine_skin"
            | "effect"
            | "effect_scale"
            | "offsety"
            | "offsetx"
            | "align"
            | "layout"
            | "crack"
            | "dskin"
            | "ani_items"
            | "pak"
            | "order"
            | "title"
            | "desc"
            | "bone"
    )
}

pub fn tag_cn(tag: &str) -> &'static str {
    match tag {
        "resource" => "物品/资源",
        "block" => "方块/矿石",
        "creature" => "生物",
        "item" => "物体/法术",
        "recipe" => "合成配方",
        "param" => "世界参数",
        "params" => "基础参数",
        "event" => "事件",
        "quest" => "任务",
        "sound" => "音效",
        "tech_cost" => "科技钻石系数",
        "attack" => "攻击力",
        "healt" => "生命值",
        "satiety" => "饱食度",
        "walk_speed" => "行走速度",
        "climbs_speed" => "爬墙速度",
        "climbs_ladder_speed" => "爬梯速度",
        "fall_height" => "无伤摔落高度",
        "capacity" => "背包/搬运容量",
        "base_armor" => "基础护甲",
        "radius" => "视野/索敌半径",
        "shot_time" => "攻击间隔",
        "rest_healt" => "休息回血比例",
        "attack_healt" => "主动开打血量比例",
        "fatal_attack_healt" => "死战血量比例",
        "escape_alone_healt" => "单挑逃跑血量",
        "escape_most_healt" => "群战逃跑血量",
        "call_help_radius" => "呼救半径",
        "water_die_time" => "溺水死亡时间",
        "retreat" => "投掷后撤距离",
        "height" => "高度(像素)",
        "width" => "宽度(像素)",
        "scale" => "整体缩放",
        "ai" => "AI 行为类型",
        "path_code" => "寻路标记",
        "resources" => "掉落物品列表",
        "extract" => "挖掘耗时",
        "shop_count" => "商店一次卖几个",
        "shop_cost" => "商店单价",
        "spawn" => "刷怪袭击配置",
        "level" => "出现/触发等级",
        "spawn_count" => "刷怪数量/倍率",
        "distance" => "刷怪距离(格)",
        "success_raid_time" => "袭击成功后冷却",
        "killed_raid_time" => "被消灭后冷却",
        "raid_time" => "袭击持续/间隔",
        "properties" => "属性与标记串",
        "ingredients" => "所需材料",
        "produce" => "产出物品",
        "require" => "前置条件",
        "craft_need" => "需要工作台",
        _ => "节点",
    }
}

pub fn attr_cn_and_desc(tag: &str, attr: &str) -> (&'static str, &'static str) {
    attr_cn_and_desc_with_name(tag, attr, "")
}

pub fn attr_cn_and_desc_with_name(tag: &str, attr: &str, name_hint: &str) -> (&'static str, &'static str) {
    match attr {
        "name" if tag == "ani" => ("动作名", "动画状态名，如 idle 待机 / move 移动 / stop 停止（勿改）"),
        "name" => ("名称/ID", "唯一编号，其它文件按它引用，慎改！（改了会导致引用失效）"),
        "id" => ("编号 ID", "唯一标识，慎改！"),
        "value" => {
            let (lbl, d) = match name_hint {
                "ManaRestoreTime" => ("回蓝耗时", "恢复 1 点法力所需秒数（默认 180，改 1 几乎秒回）"),
                "DefaultMagicPortalTime" => ("传送门时长", "魔法传送门默认持续秒数（默认 300）"),
                "HealtRestoreTime" => ("回血耗时", "恢复 1 点生命所需秒数（改小回血更快）"),
                "DayTime" => ("白天时长", "白天时长（秒）"),
                "NightTime" => ("夜晚时长", "夜晚时长（秒）"),
                "SatietyDecrement" => ("空闲饱食衰减", "空闲时饱食衰减间隔（秒，改大更耐饿）"),
                "SatietyDecrementRun" => ("工作饱食衰减", "工作时饱食衰减间隔（秒，改大更耐饿）"),
                "DirectControlSpeedRatio" => ("直控移速倍率", "直控矮人时的移动速度倍率"),
                "HouseMinArea" => ("房屋最小面积", "判定为房屋的最小面积（格）"),
                "HouseTotemRadius" => ("图腾半径", "图腾庇护作用半径（格）"),
                "AutoSaveTime" => ("自动存档间隔", "自动存档间隔（秒）"),
                "MaxInSeqDigCount" => ("连挖上限", "连续挖掘最大格数"),
                "LiftCapacity" => ("电梯载重", "电梯最大载重/人数"),
                "TechTreeV2BaseProcent" => ("科技门槛", "科技树完成门槛比例（默认 0.7，改小解锁更快）"),
                // Boring machine (dig_machine / dig_machine_crystal)
                "dig_ratio" => ("挖掘间隔", "挖一格耗时系数（越小越快！例：0.01 极速 / 0.2 原版）"),
                "start_velocity" => ("起步速度", "挖掘机启动加速速度（越大起步越快，例：60）"),
                "move_velocity" => ("移动速度", "挖掘机前进速度（越大跑得越快，例：40）"),
                "wheel_radius_coeff" => ("轮速系数", "轮子转动动画比例（纯视觉，一般留原值）"),
                "rail_capacity" => ("铁轨容量", "挖掘机最多携带几根铁轨（建议改 999，勿填 -1）"),
                "rail_res" => ("铁轨物品", "自动铺轨消耗的物品 ID（默认 rail）"),
                "bridge_capacity" => ("桥梁容量", "挖掘机最多携带几块桥梁（建议改 999，勿填 -1）"),
                "bridge_res" => ("桥梁物品", "自动铺桥消耗的物品 ID（默认 stone_bridge）"),
                "mana" => ("耗蓝/法力", "每次消耗的法力值（填 0 不耗蓝，勿填 -1）"),
                "mana_interval" => ("扣蓝间隔", "每隔多少秒扣一次蓝（填 9999 基本不扣）"),
                // Portal / devices / dungeon rooms / spells
                "decrease_time" => ("穿过扣秒", "矮人每穿过 1 次传送门扣除秒数（填 0 不扣时）"),
                "efficiency" => ("设备效率", "工作台/锻炉/厨房制作速度倍率（越大越快，例：10）"),
                "product" => ("产出物品", "建筑定期产出的物品 ID（如 wine 葡萄酒）"),
                "drop" => ("掉落物品", "破坏/开启后掉落的物品 ID 列表"),
                "crash_drop" => ("损毁掉落", "打碎后的掉落清单（格式：物品ID-最小|最大）"),
                "baseChance" | "chance" => ("基础概率", "触发或掉落的概率百分比（%）"),
                "low_monsters" => ("低级刷怪", "较低难度时刷出的怪物 ID 列表"),
                "high_monsters" => ("高级刷怪", "较高难度时刷出的怪物 ID 列表"),
                "smoke_bone" | "light_bone" | "wheel_bones" => ("骨骼挂点", "模型动画挂点名（勿改）"),
                "dig_effect" | "smoke_effect" | "effect_done" | "effect_cast" => ("粒子特效", "视觉特效文件名（勿改）"),
                "auger_skin" | "wheel_skin" => ("外观贴图", "钻头/轮子皮肤名（勿改）"),
                "light_on_event" | "light_off_event" | "charge_event" | "attack_event" => ("动画事件", "骨骼内部事件触发名（勿改）"),
                "sound_boring" | "sound_move" | "sound_off" | "sound_cast" | "sound_done" => ("音效代号", "播放的音频文件名（勿改）"),
                "draw_offset" => ("绘制偏移", "画面微调像素坐标（勿改）"),
                "panel" => ("面板名", "游戏内绑定 UI 面板代号（勿改）"),
                "core_slot" => ("炮弹挂槽", "炮塔弹药骨骼插槽名（勿改）"),
                "ani_done" => ("结束动作", "完成时播放的动画动作名（勿改）"),
                _ => match tag {
                    "ai" => ("AI代号", "行为程序名（决定怎么移动/打架/干活，勿乱改）"),
                    "path_code" => ("寻路码", "内部寻路编号（勿乱改）"),
                    "height" => ("高度", "角色/物体高度（像素）"),
                    "width" => ("宽度", "角色/物体宽度（像素）"),
                    "scale" => ("缩放", "整体动画缩放倍率（1 为原大小）"),
                    "healt" => ("生命值", "最大生命值（游戏里少拼一个 h）"),
                    "satiety" => ("饱食度", "最大饱食度，越高越抗饿"),
                    "walk_speed" => ("行走速度", "移动速度（矮人建议 ≤ 原版 2 倍，过高易卡墙）"),
                    "climbs_speed" => ("爬墙速度", "爬墙速度（建议 ≤ 原版 2 倍）"),
                    "climbs_ladder_speed" => ("爬梯速度", "爬梯子速度（建议 ≤ 原版 2 倍）"),
                    "capacity" => ("背包容量", "矮人背包与单次搬运上限"),
                    "attack" => ("攻击力", "空手/基础攻击力"),
                    "fall_height" => ("抗摔高度", "无伤摔落高度（格），调大摔不死"),
                    "base_armor" => ("基础护甲", "基础护甲减伤系数"),
                    "radius" => ("视野半径", "视野/索敌/作用半径（格）"),
                    "shot_time" => ("攻击间隔", "攻击间隔时间，改小打得更快"),
                    "rest_healt" => ("休息血线", "低于该生命比例时回去休息回血"),
                    "attack_healt" => ("迎敌血线", "高于该生命比例才主动迎敌"),
                    "fatal_attack_healt" => ("死战血线", "敌人跑得更快时死战的生命比例"),
                    "escape_alone_healt" => ("单挑逃跑", "单挑时逃跑的生命比例"),
                    "escape_most_healt" => ("群战逃跑", "群战时逃跑的生命比例"),
                    "water_die_time" => ("溺水时间", "水下憋气溺亡时长（秒）"),
                    "call_help_radius" => ("呼救半径", "受袭呼救同伴半径（格）"),
                    "retreat" => ("后撤距离", "使用投掷/远程武器时后撤距离"),
                    "magic_stuff_end_bone" => ("骨骼挂点", "法杖末端特效挂点名（勿乱改）"),
                    "tech_cost" => ("钻石系数", "科技树钻石解锁系数，改小更便宜"),
                    "resources" => ("掉落列表", "死亡掉落串（物品ID-数量-概率%，下方已自动翻译中文）"),
                    "hit" => ("受击音效", "挨打时播放的音频文件名（英文代号，勿乱改）"),
                    "step" => ("脚步音效", "移动时播放的音频文件名（英文代号，勿乱改）"),
                    "ambient" => ("待机音效", "平时播放的背景音频名（英文代号，勿乱改）"),
                    "die" => ("死亡音效", "死亡时播放的音频文件名（英文代号，勿乱改）"),
                    "skins" => ("皮肤代号", "生物贴图/外观资源名（英文代号，勿乱改）"),
                    "vulnerability_mithril" => ("秘银弱点", "受秘银武器攻击的伤害倍率（越大越怕秘银）"),
                    "vulnerability_short_range" => ("近战弱点", "受近战武器攻击的伤害倍率（越大越怕近战）"),
                    "vulnerability_fire" => ("火焰弱点", "受火焰攻击的伤害倍率"),
                    "vulnerability_ice" => ("冰霜弱点", "受冰霜攻击的伤害倍率"),
                    "vulnerability_water" => ("水流弱点", "受水系攻击的伤害倍率"),
                    "vulnerability_poison" => ("毒素弱点", "受毒素攻击的伤害倍率"),
                    "vulnerability_magic" => ("魔法弱点", "受魔法攻击的伤害倍率"),
                    "vulnerability_bow" | "vulnerability_arrow" => ("弓箭弱点", "受远程弓箭攻击的伤害倍率"),
                    "vulnerability_silver" => ("银器弱点", "受银质武器攻击的伤害倍率"),
                    "vulnerability_iron" => ("铁器弱点", "受铁质武器攻击的伤害倍率"),
                    "vulnerability_gold" => ("金器弱点", "受金质武器攻击的伤害倍率"),
                    "vulnerability_axe" => ("斧头弱点", "受斧类武器攻击的伤害倍率"),
                    "vulnerability_hammer" => ("锤子弱点", "受锤类武器攻击的伤害倍率"),
                    "vulnerability_sword" => ("剑类弱点", "受剑类武器攻击的伤害倍率"),
                    t if t.starts_with("vulnerability_") => ("武器弱点", "受对应武器/属性攻击的伤害倍率（数字越大越容易被打疼）"),
                    _ => ("参数值", "当前参数值，改后点「保存并校验」生效"),
                },
            };
            (lbl, d)
        }
        "ani" if tag == "ani" => ("动画路径", "骨骼/动作帧文件路径（英文代号，改乱会卡动作或隐身）"),
        "title" => ("标题键", "游戏内显示名对应的语言包键（如 %StoneT），真正中文在 lang/ 里"),
        "desc" => ("说明键", "物品说明对应的语言包键（如 %StoneD）"),
        "file" => ("图标/贴图", "图片资源路径（一般勿动）"),
        "build" => ("建造对应方块", "使用该资源建造时生成的方块名（对应 blocks.xml）"),
        "application" => ("用途分类", "equip 装备 / block 方块 / mining 采集 / furniture 家具 / halfstuff 半成品"),
        "class" => ("子类", "如 axe 斧 / sword 剑 / armor 护甲 / helmet 头盔 / boots 靴子"),
        "properties" => ("属性标记串", "逗号分隔的属性与标记（下方已自动逐项翻译成中文！）"),
        "shop_count" => ("商店数量", "商店单次购买获得几个（0 或无此项代表商店不卖）"),
        "shop_cost" => ("商店价格", "商店单价（金币；异界/DLC 物品可能是钻石）"),
        "order" => ("排序序号", "决定在商店或制作栏中的显示顺序"),
        "dlc" => ("所属 DLC", "空表示本体，非空表示对应 DLC"),
        "pak" => ("资源包", "所属资源包名称"),
        "extract" => ("挖掘耗时", "敲碎所需时间/强度，改 1 基本秒挖"),
        "resources" => ("掉落列表", "格式：物品ID-数量-概率%，多项用逗号分隔"),
        "ingredients" => ("配方材料", "制作所需材料与数量"),
        "produce" => ("制作产出", "制作完成后得到的物品与数量"),
        "require" => ("前置要求", "解锁该配方所需的前置条件"),
        "craft_need" => ("制作设施", "需要站在哪种工作台旁制作"),
        "light" => ("发光半径", "光照覆盖范围（格）"),
        "size" => ("尺寸", "物体宽高尺寸"),
        "offsety" => ("纵向偏移", "贴图上下微调像素"),
        "align" => ("对齐方式", "贴图对齐基准（如 down 底对齐）"),
        "spine" => ("骨骼动画", "Spine 动画文件名（慎改）"),
        "spine_ani" => ("默认动作", "播放的动画动作名"),
        "effect" => ("特效名", "视觉粒子特效名称"),
        "through" => ("可穿过", "true 表示矮人和怪物可直接穿过"),
        "crack" => ("裂纹阶段", "挖掘破损显示样式"),
        "group" => ("所属分组", "如 animal 动物 / worker 矮人"),
        "spawn_time" => ("刷新时间", "重新生成所需时间"),
        "life_time" => ("存活时间", "存在多久后消失"),
        "chance" | "prob" => ("触发概率", "出现或掉落概率"),
        "count" => ("数量", "一次生成或触发的数量"),
        "all" => ("全图通用", "true 表示所有地图均启用"),
        "level" => ("触发等级", "玩家达到该等级后才会刷新/出现"),
        "spawn_count" => ("刷怪数量", "单次刷怪数量或百分比倍率（如 120%）"),
        "distance" => ("刷怪距离", "距离基地/矮人的刷新距离（格）"),
        "success_raid_time" => ("成功冷却", "该怪物袭击成功后下次间隔时间"),
        "killed_raid_time" => ("击杀冷却", "消灭该波袭击后的下次间隔时间"),
        "raid_time" => ("袭击间隔", "两波袭击之间的时间范围（最小-最大）"),
        _ => ("属性", "XML 原始属性（修改后会自动原地替换，保留原文件格式）"),
    }
}

// =========================================================================
// 3. Multi-level Chinese Name Lookup (including ≈ suffix inference)
// =========================================================================

fn to_camel(s: &str) -> String {
    s.split('_')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut ch = p.chars();
            match ch.next() {
                None => String::new(),
                Some(f) => f.to_ascii_uppercase().to_string() + ch.as_str(),
            }
        })
        .collect()
}

fn creature_fallback_cn(name: &str) -> Option<&'static str> {
    Some(match name {
        "worker" => "矮人",
        "worker_female" => "女矮人",
        "vampire_guard" => "吸血守卫",
        "dead_lord" => "死亡领主",
        "scorpion" => "蝎子",
        "larva" => "幼虫",
        "frostling" => "冰霜人",
        "frostling_knight" => "冰霜人长老",
        "black_fluffy" => "洞穴毒雾",
        "beholder" => "眼魔",
        "beholder_terrible" => "可怕的巨眼怪",
        "zombie" => "僵尸",
        "zombie_fire" => "火焰僵尸",
        "zombie_boss" => "僵尸头目",
        "zombie_boss_santa" => "圣诞僵尸王",
        "yeti" => "雪人",
        "yeti_boss" => "大雪人",
        "mummy" => "木乃伊",
        "mummy_reptilian" => "爬行木乃伊",
        "mummy_boss" => "木乃伊之王",
        "mummy_boss_reptilian" => "蜥蜴木乃伊王",
        "ghost" => "鬼魂",
        "walk_pumpkin" => "行走南瓜怪",
        "banshee" => "哀嚎女妖",
        "madness_rider" => "疯狂骑士",
        "slug" => "蛞蝓",
        "toad" => "牛蛙",
        "slug2" => "小毛虫",
        "skeleton" => "骷髅兵",
        "skeleton_archer" => "骷髅射手",
        "skeleton_shielder" => "带盾骷髅兵",
        "skeleton_king" => "骷髅王",
        "imp" => "小鬼",
        "gargoyle" => "石像鬼",
        "rat" => "老鼠",
        "sheep" => "绵羊",
        "boar" => "野猪",
        "deer" => "鹿",
        "snail" => "蜗牛",
        "spider" => "蜘蛛",
        "goblin" => "哥布林",
        "dragon" => "巨龙",
        _ => return None,
    })
}

pub fn lookup_entry_cn(
    name_attr: &str,
    title_attr: &str,
    dicts: &LocaleDicts,
    catalog_map: &HashMap<String, String>,
) -> (String, String) {
    // 0. Common creature names fallback (creatures.xml worker -> 矮人 etc.)
    if let Some(cn) = creature_fallback_cn(name_attr) {
        return (cn.to_string(), "生物中文名表".to_string());
    }
    // 1. Exact via title="%Key" or name via LocaleDicts
    if !title_attr.is_empty() || !name_attr.is_empty() {
        let hit = dicts.lookup_name(name_attr, title_attr);
        if !hit.is_empty() && hit != name_attr && hit != title_attr.trim_start_matches('%') {
            return (hit, "语言包/title 精确匹配".to_string());
        }
    }
    // 2. Direct catalog lookup
    if !name_attr.is_empty() {
        if let Some(cn) = catalog_map.get(name_attr) {
            if !cn.is_empty() && cn != name_attr {
                return (cn.clone(), "物品表精确匹配".to_string());
            }
        }
        // 3. CamelCase key lookup handled inside dicts already; try suffix stripping inference (≈)
        let stripped_num = name_attr.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
        if !stripped_num.is_empty() && stripped_num != name_attr {
            if let Some(cn) = catalog_map.get(stripped_num) {
                if !cn.is_empty() && cn != stripped_num {
                    return (format!("≈{cn}"), format!("按 {stripped_num} 近似推断"));
                }
            }
            let d = dicts.lookup_name(stripped_num, &format!("%{}T", to_camel(stripped_num)));
            if !d.is_empty() && d != stripped_num && d != format!("{}T", to_camel(stripped_num)) {
                return (format!("≈{d}"), format!("按 {stripped_num} 近似推断"));
            }
        }
        // 4. Strip common positional/variant suffixes
        for suf in [
            "_under", "_top", "_bottom", "_middle", "_left", "_right", "_trunk", "_pillar",
            "_roots", "_part", "_big", "_small", "_fake", "_green", "_red", "_blue", "_old",
            "_new", "_alt", "_var", "_icon", "_broken",
        ] {
            if let Some(base) = name_attr.strip_suffix(suf) {
                let base_clean = base.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
                if !base_clean.is_empty() {
                    if let Some(cn) = catalog_map.get(base_clean) {
                        if !cn.is_empty() && cn != base_clean {
                            return (format!("≈{cn}"), format!("按 {base_clean} 近似推断"));
                        }
                    }
                }
            }
        }
    }
    (String::new(), "lang 语言包里查不到中文名".to_string())
}

// =========================================================================
// 4. Lightweight Offset-preserving XML Parser & In-place Editor
// =========================================================================

#[derive(Clone, Debug)]
pub struct XmlFileInfo {
    pub rel_path: String, // relative to data/, e.g. "creatures.xml" or "Components/Shop.xml"
    pub cn_label: String,
    pub size_kb: u64,
    pub is_subdir: bool,
}

#[derive(Clone, Debug)]
pub struct XmlAttrSpan {
    pub group: String,     // e.g. "(本体)" or "params（基础参数）"
    pub node_tag: String,  // e.g. "creature" or "healt"
    pub attr_name: String, // e.g. "value" or "properties"
    pub param_key: String, // e.g. "dig_ratio" for <param name="dig_ratio" value="0.01"/>
    pub value: String,
    pub val_start: usize,  // byte offset inside raw string
    pub val_end: usize,
    pub cn_label: String,
    pub desc: String,
}

#[derive(Clone, Debug)]
pub struct XmlEntry {
    pub tag: String,
    pub name_attr: String,
    pub cn_name: String,
    pub cn_source: String,
    pub comment_above: String,
    pub attrs: Vec<XmlAttrSpan>,
}

#[derive(Clone, Debug)]
pub struct XmlDoc {
    pub rel_path: String,
    pub raw: String,
    pub entries: Vec<XmlEntry>,
    pub comment_count: usize,
    pub disabled_comment_count: usize,
}

pub fn list_data_xml_files(game_dir: &Path, include_subdirs: bool) -> Vec<XmlFileInfo> {
    let data = game_dir.join("data");
    let mut out = Vec::new();
    walk_data_xmls(&data, &data, include_subdirs, &mut out);
    // Put well-known frequently edited files near the top!
    let rank = |p: &str| -> u8 {
        match p {
            "creatures.xml" => 0,
            "world.xml" => 1,
            "items.xml" => 2,
            "craft_resources.xml" => 3,
            "blocks.xml" => 4,
            "exp.xml" => 5,
            "craft_recipes.xml" | "recipes.xml" => 6,
            "resource_bind.xml" => 7,
            "freetoplay.xml" => 8,
            _ if !p.contains('/') => 20,
            _ => 40,
        }
    };
    out.sort_by(|a, b| rank(&a.rel_path).cmp(&rank(&b.rel_path)).then(a.rel_path.cmp(&b.rel_path)));
    out
}

fn walk_data_xmls(root: &Path, cur: &Path, recurse: bool, out: &mut Vec<XmlFileInfo>) {
    let Ok(rd) = fs::read_dir(cur) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if recurse {
                walk_data_xmls(root, &p, true, out);
            }
        } else if p.extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("xml")).unwrap_or(false) {
            if let Ok(rel) = p.strip_prefix(root) {
                let rel_s = rel.to_string_lossy().replace('\\', "/");
                let sz = e.metadata().map(|m| (m.len() + 512) / 1024).unwrap_or(0);
                out.push(XmlFileInfo {
                    is_subdir: rel_s.contains('/'),
                    cn_label: xml_file_cn(&rel_s),
                    rel_path: rel_s,
                    size_kb: sz,
                });
            }
        }
    }
}

fn find_comments(raw: &str) -> (Vec<(usize, usize, String, bool)>, usize, usize) {
    let mut out = Vec::new();
    let mut real_cnt = 0usize;
    let mut disabled_cnt = 0usize;
    let mut cur = 0usize;
    while let Some(rel) = raw[cur..].find("<!--") {
        let st = cur + rel;
        let ed = raw[st + 4..]
            .find("-->")
            .map(|i| st + 4 + i + 3)
            .unwrap_or(raw.len());
        let end_inner = if ed >= st + 7 { ed - 3 } else { ed };
        let inner = raw[st + 4..end_inner].trim();
        let is_disabled = inner.starts_with('<') && inner.ends_with('>');
        let cleaned = inner
            .lines()
            .map(|l| l.trim().trim_matches('*').trim())
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if is_disabled {
            disabled_cnt += 1;
        } else if !cleaned.is_empty() {
            real_cnt += 1;
        }
        out.push((st, ed, cleaned, is_disabled));
        cur = ed;
    }
    (out, real_cnt, disabled_cnt)
}

fn in_comment(pos: usize, comments: &[(usize, usize, String, bool)]) -> bool {
    comments.iter().any(|(s, e, _, _)| pos >= *s && pos < *e)
}

fn prev_real_comment(pos: usize, raw: &str, comments: &[(usize, usize, String, bool)]) -> String {
    let mut best: Option<&(usize, usize, String, bool)> = None;
    for c in comments {
        if c.1 <= pos && !c.3 && !c.2.is_empty() {
            best = Some(c);
        } else if c.0 >= pos {
            break;
        }
    }
    if let Some(c) = best {
        let between = &raw[c.1..pos];
        // Strictly match comments directly above this entry (only whitespace between comment and tag)
        if between.len() < 80 && between.chars().all(|ch| ch.is_whitespace()) {
            return c.2.clone();
        }
    }
    String::new()
}

pub fn read_xml_raw(game_dir: &Path, rel_path: &str) -> Result<String, String> {
    let p = game_dir.join("data").join(rel_path);
    let bytes = fs::read(&p).map_err(|e| format!("读取失败 {}: {e}", p.display()))?;
    let body = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        &bytes[3..]
    } else {
        &bytes
    };
    Ok(String::from_utf8_lossy(body).to_string())
}

pub fn parse_xml_doc(
    rel_path: &str,
    raw: String,
    catalog: &[ItemEntry],
    dicts: &LocaleDicts,
) -> XmlDoc {
    let mut catalog_map: HashMap<String, String> = HashMap::new();
    for it in catalog {
        if !it.cn_name.is_empty() && it.cn_name != it.item_id {
            catalog_map.insert(it.item_id.clone(), it.cn_name.clone());
        }
    }

    let (comments, comment_count, disabled_comment_count) = find_comments(&raw);
    let ru_zh = load_ru_zh_dict();
    let attr_re = Regex::new(r#"([A-Za-z_][\w:-]*)\s*=\s*"([^"]*)""#).unwrap();
    // Lazy match so trailing `/` of self-closing tags isn't swallowed into attrs!
    let tag_re = Regex::new(r#"<(/?)([A-Za-z_][\w:-]*)(\s[^>]*?)?\s*(/?)>"#).unwrap();

    let mut entries: Vec<XmlEntry> = Vec::new();
    let mut depth = 0i32;
    let mut cur_entry: Option<XmlEntry> = None;
    let mut cur_group = "(本体)".to_string();

    for cap in tag_re.captures_iter(&raw) {
        let full = cap.get(0).unwrap();
        let st = full.start();
        if in_comment(st, &comments) {
            continue;
        }
        let is_close = !cap[1].is_empty();
        let tname = &cap[2];
        let attrs_str = cap.get(3).map(|m| (m.start(), m.as_str()));
        let self_close = !cap[4].is_empty()
            || attrs_str
                .map(|(_, s)| s.trim_end().ends_with('/'))
                .unwrap_or(false);

        // Skip root XML declaration/processing or DOCTYPE
        if tname.starts_with('?') || tname.starts_with('!') {
            continue;
        }

        if is_close {
            if depth == 2 {
                if let Some(ent) = cur_entry.take() {
                    entries.push(ent);
                }
                cur_group = "(本体)".to_string();
            } else if depth == 3 {
                cur_group = "(本体)".to_string();
            }
            depth = (depth - 1).max(0);
            continue;
        }

        depth += 1;
        if depth == 2 {
            // Translate Russian comments into Chinese if possible, avoid showing raw cryptic header notes
            let raw_cmt = prev_real_comment(st, &raw, &comments);
            let translated_cmt = if let Some(zh) = ru_zh.get(raw_cmt.trim()) {
                zh.clone()
            } else if raw_cmt.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c)) {
                String::new()
            } else {
                raw_cmt
            };
            // Start of an entry
            let mut ent = XmlEntry {
                tag: tname.to_string(),
                name_attr: String::new(),
                cn_name: String::new(),
                cn_source: String::new(),
                comment_above: translated_cmt,
                attrs: Vec::new(),
            };
            let mut title_attr = String::new();
            if let Some((base_off, astr)) = attrs_str {
                // First pass to grab entry name for smarter `value` descriptions (e.g. world.xml <param name="ManaRestoreTime" value="180"/>)
                let mut row_name = String::new();
                for ac in attr_re.captures_iter(astr) {
                    if &ac[1] == "name" {
                        row_name = ac[2].to_string();
                        break;
                    }
                }
                for ac in attr_re.captures_iter(astr) {
                    let aname = &ac[1];
                    let aval_m = ac.get(2).unwrap();
                    let aval = aval_m.as_str();
                    if aname == "name" || (ent.name_attr.is_empty() && aname == "id") {
                        ent.name_attr = aval.to_string();
                    } else if aname == "title" {
                        title_attr = aval.to_string();
                    }
                    let (cl, ds) = attr_cn_and_desc_with_name(tname, aname, &row_name);
                    ent.attrs.push(XmlAttrSpan {
                        group: "(本体)".to_string(),
                        node_tag: tname.to_string(),
                        attr_name: aname.to_string(),
                        param_key: String::new(),
                        value: aval.to_string(),
                        val_start: base_off + aval_m.start(),
                        val_end: base_off + aval_m.end(),
                        cn_label: cl.to_string(),
                        desc: ds.to_string(),
                    });
                }
            }
            let (cn, src) = lookup_entry_cn(&ent.name_attr, &title_attr, dicts, &catalog_map);
            ent.cn_name = cn;
            ent.cn_source = src;

            if self_close {
                entries.push(ent);
                depth -= 1;
            } else {
                cur_entry = Some(ent);
                cur_group = "(本体)".to_string();
            }
        } else if depth >= 3 {
            if let Some(ref mut ent) = cur_entry {
                if depth == 3 && !self_close {
                    cur_group = format!("{}（{}）", tname, tag_cn(tname));
                }
                if let Some((base_off, astr)) = attrs_str {
                    let mut row_name = String::new();
                    for ac in attr_re.captures_iter(astr) {
                        if &ac[1] == "name" {
                            row_name = ac[2].to_string();
                            break;
                        }
                    }
                    for ac in attr_re.captures_iter(astr) {
                        let aname = &ac[1];
                        let aval_m = ac.get(2).unwrap();
                        let (cl, ds) = attr_cn_and_desc_with_name(tname, aname, &row_name);
                        let g = if depth == 3 && self_close {
                            "(参数)".to_string()
                        } else {
                            cur_group.clone()
                        };
                        let pkey = if !row_name.is_empty() && aname == "value" {
                            row_name.clone()
                        } else {
                            String::new()
                        };
                        ent.attrs.push(XmlAttrSpan {
                            group: g,
                            node_tag: tname.to_string(),
                            attr_name: aname.to_string(),
                            param_key: pkey,
                            value: aval_m.as_str().to_string(),
                            val_start: base_off + aval_m.start(),
                            val_end: base_off + aval_m.end(),
                            cn_label: cl.to_string(),
                            desc: ds.to_string(),
                        });
                    }
                }
            }
            if self_close {
                depth -= 1;
            }
        } else if self_close {
            depth -= 1;
        }
    }
    if let Some(ent) = cur_entry.take() {
        entries.push(ent);
    }

    XmlDoc {
        rel_path: rel_path.to_string(),
        raw,
        entries,
        comment_count,
        disabled_comment_count,
    }
}

/// Applies a single in-place attribute value replacement by exact byte span,
/// preserving comments, indentation, attribute order, and line endings untouched.
pub fn replace_attr_in_place(raw: &str, val_start: usize, val_end: usize, new_val: &str) -> Result<String, String> {
    if val_start > val_end || val_end > raw.len() {
        return Err("属性偏移越界，请点「刷新」重新载入该文件".to_string());
    }
    let sanitized = new_val.replace('"', "'");
    let mut out = String::with_capacity(raw.len() + sanitized.len());
    out.push_str(&raw[..val_start]);
    out.push_str(&sanitized);
    out.push_str(&raw[val_end..]);
    Ok(out)
}

// =========================================================================
// 5. Timestamped Backups (in APPDATA/_xml_backup, zero game-dir clutter!)
//    + Write & Read-back Verification
// =========================================================================

pub fn backup_root_dir() -> Option<PathBuf> {
    Some(app_data_dir()?.join("_xml_backup"))
}

fn safe_bak_prefix(rel_path: &str) -> String {
    rel_path.replace(['/', '\\', ':'], "__")
}

fn now_stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        + 8 * 3600; // UTC+8 readable local timestamp
    let mut z = (secs / 86400) as i64;
    let rem = secs % 86400;
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;
    // Howard Hinnant civil-from-days algorithm
    z += 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    format!("{y:04}{m:02}{d:02}_{hh:02}{mm:02}{ss:02}")
}

#[derive(Clone, Debug)]
pub struct XmlBackupInfo {
    pub path: PathBuf,
    pub label: String,
    pub size_bytes: u64,
}

pub fn list_xml_backups(rel_path: &str) -> Vec<XmlBackupInfo> {
    let mut out = Vec::new();
    let Some(root) = backup_root_dir() else {
        return out;
    };
    let prefix = format!("{}.bak_", safe_bak_prefix(rel_path));
    if let Ok(rd) = fs::read_dir(&root) {
        for e in rd.flatten() {
            let nm = e.file_name().to_string_lossy().to_string();
            if nm.starts_with(&prefix) {
                let sz = e.metadata().map(|m| m.len()).unwrap_or(0);
                let ts = nm.strip_prefix(&prefix).unwrap_or(&nm).to_string();
                out.push(XmlBackupInfo {
                    path: e.path(),
                    label: ts,
                    size_bytes: sz,
                });
            }
        }
    }
    out.sort_by(|a, b| b.label.cmp(&a.label));
    out
}

pub fn save_xml_with_backup_verify(
    game_dir: &Path,
    rel_path: &str,
    new_raw: &str,
) -> Result<String, String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;

    let target = game_dir.join("data").join(rel_path);
    let mut bak_note = String::new();
    if target.is_file() {
        if let Some(root) = backup_root_dir() {
            let _ = fs::create_dir_all(&root);
            let bak_name = format!("{}.bak_{}", safe_bak_prefix(rel_path), now_stamp());
            let bak_path = root.join(&bak_name);
            if fs::copy(&target, &bak_path).is_ok() {
                bak_note = format!("备份: _xml_backup/{bak_name}");
            }
        }
    }

    let hdr_re = Regex::new(r#"(?i)(<\?xml[^>]*?encoding=["'])windows-1251(["'])"#).unwrap();
    let final_txt = hdr_re.replace(new_raw, "${1}utf-8${2}").to_string();
    fs::write(&target, final_txt.as_bytes())
        .map_err(|e| format!("写入失败（请先退出游戏防占用）: {e}"))?;

    // Read-back verification
    let verify = fs::read_to_string(&target)
        .map_err(|e| format!("写入完成但回读校验失败: {e}"))?;
    if verify != final_txt {
        return Err("回读校验内容不一致，请立即从历史备份还原！".to_string());
    }
    Ok(if bak_note.is_empty() {
        "保存并回读校验通过".to_string()
    } else {
        format!("保存并回读校验通过（{bak_note}）")
    })
}

pub fn restore_xml_from_backup(
    game_dir: &Path,
    rel_path: &str,
    bak_path: &Path,
) -> Result<String, String> {
    let bytes = fs::read(bak_path).map_err(|e| format!("读取备份失败: {e}"))?;
    let target = game_dir.join("data").join(rel_path);
    fs::write(&target, &bytes).map_err(|e| format!("恢复写入失败: {e}"))?;
    Ok(String::from_utf8_lossy(&bytes).to_string())
}
