# -*- coding: utf-8 -*-
"""
Lossless Chinese comment injector and Russian-to-Chinese comment translator
for Craft The World XML & Lua data files.
Zero third-party dependencies. Compatible with PyInstaller (_MEIPASS).
"""

from __future__ import annotations

import csv
import json
import os
import re
import shutil
import sys
import xml.etree.ElementTree as ET
from pathlib import Path
from typing import Callable, Dict, List, Tuple

from core_scanner import ensure_backups

TARGET_XML_RE = re.compile(
    r"^(exp|quests|world|initial_equipment|wave|wishes|pandora_events|beastiary|"
    r"freetoplay|blocks|craft_resources|creatures|items|recipes)(_\d+)?\.xml$"
)
ATTR_RE = re.compile(r'([A-Za-z_][\w:.\-]*)\s*=\s*(?:"([^"]*)"|\'([^\']*)\')')
CYR_RE = re.compile(r"[А-Яа-яЁё]")
COM_RE = re.compile(r"<!--(.*?)-->", re.S)


def resource_path(rel: str) -> Path:
    base = Path(getattr(sys, "_MEIPASS", Path(__file__).resolve().parent.parent))
    p = base / rel
    if p.exists():
        return p
    return Path(__file__).resolve().parent / rel


def load_ru_zh_dict() -> Dict[str, str]:
    for cand in (resource_path("src/ru_zh_dict.json"), resource_path("ru_zh_dict.json")):
        if cand.is_file():
            return json.loads(cand.read_text(encoding="utf-8"))
    return {}


# ---------------------------------------------------------------------------
# Reference Chinese descriptions
# ---------------------------------------------------------------------------

EXP_CMD_CN = {
    "crash_block": "破坏/挖掘任意方块",
    "dig_inclusion": "挖掘矿脉/内含物",
    "new_recipe": "首次发现新配方",
    "kill_animal": "击杀动物",
    "kill_monster": "击杀怪物",
    "craft_recipe": "合成配方",
    "build_block": "建造方块",
    "build_house": "建成庇护所/房屋",
}

WORLD_PARAM_CN = {
    "pointAndClickRadius": "鼠标点选/指令交互半径",
    "SkillTaskMinCount": "触发优先指派对应技能矮人的同类任务最少数量（默认5）",
    "HouseOutBlocksDurabilityRatio": "矮人在房屋外建造方块的耐久系数（0.5=50%）",
    "WorkerRunTotalTimeLimit": "矮人单次寻路/奔跑总时间上限（秒），超时停止",
    "WorkerRunPerPointTimeLimit": "矮人经过单个路径点（方块）的时间上限（秒）",
    "InvalidTaskLifeTime": "不可达/无效任务的自动删除时间（秒）",
    "DiaryMaxViewQuests": "任务日志同时显示的最大激活任务数",
    "BlockSize": "单个方块像素尺寸（慎改，会影响画面布局）",
    "DayTime": "白天持续时间（秒）",
    "NightTime": "夜晚持续时间（秒）",
    "RiseFallTime": "昼夜交替/黄昏黎明过渡时间（秒）",
    "ChanceOfBreak": "矮人摔落/失手滑落基础概率（%）",
    "BreakAgainTime": "矮人失手滑落后再次可能滑落的冷却时间（秒）",
    "DirectControlSpeedRatio": "玩家直接控制矮人时的移动速度倍率",
    "SatietyDecrement": "矮人空闲时的饱食度衰减周期（秒）",
    "SatietyDecrementRun": "矮人工作时的饱食度衰减周期（秒）",
    "HealtRestoreTime": "饱食度>7时恢复1点生命值所需时间（秒）",
    "MaxInSeqDigCount": "单个矮人一次连续挖掘方块的最大数量",
    "MaxTreeCountProcent": "最大树木数量占地图宽度的百分比",
    "TreeFelledTime": "砍树后原位置禁止长出新树的时间（秒）",
    "ChanceNearTreeProcent": "现有树木附近长出新树的概率（%）",
    "RadiusNearTree": "计算新树生成概率的搜索半径",
    "TreesGrowthTime": "关卡内树木全部长成所需时间（秒）",
    "NewTreeNearHomeRadius": "仓库/基地附近长出新树的半径",
    "NewTreeNearHomeChanceProcent": "仓库/基地附近长出新树的概率（%）",
    "NewTreeNearHomeCount": "基地附近超过该树数量后不再自动刷树",
    "TreesNearHome": "地图生成时基地附近的初始树木数量",
    "MaxTreeHeightOverHorizont": "超过地平线该高度后不再自然长树",
    "GroveMaxNumber": "单片树林的最大树木数量",
    "GroveBetweenDistance": "树林之间的最小间距",
    "WorldScrollSpeed": "开局镜头滚动速度",
    "HouseCheckTime": "检测房屋判定条件的间隔时间（秒）",
    "HouseCheckCount": "房屋有效性检测次数",
    "HouseEffectFor": "房屋星光特效每隔多少周长方块生成1个",
    "HouseMinArea": "判定为房屋的最小面积（方块数）",
    "HouseTotemRadius": "图腾生效的房屋覆盖半径",
    "RestTimeInterval": "矮人两次睡觉的最小间隔时间（秒）",
    "RespawnWorkerTimeInterval": "矮人阵亡后开始补充新矮人的间隔时间（秒）",
    "RespawnWorkerTimeFreq": "阵亡后每次补充新矮人的频率（秒）",
    "DoAgainTime": "矮人尝试失败后的重试间隔（秒）",
    "EatBetweenTime": "矮人吃地上掉落食物的间隔时间（秒）",
    "ShopStuffSpawnIntervalInRecipes": "商店购买物品在新关卡通过挖掘触发邮件送达的方块间隔",
    "EventValidTimeBattle": "战斗事件提示持续时间（秒）",
    "EventValidTimeBuildHouse": "建房事件提示持续时间（秒）",
    "EventValidTimeCrashHouse": "房屋受损事件提示持续时间（秒）",
    "EventValidTimeHunger": "饥饿事件提示持续时间（秒）",
    "EventRepeat": "事件提示重复显示间隔（秒）",
    "WorkerFearDistanceFromDoor": "矮人逃跑躲进屋时距门的距离",
    "WaterSlowDown": "在水中移动的速度系数（0.5=减速一半）",
    "PredefinedRoomsAreaProcent": "预设密室/地牢面积占地图百分比",
    "BeholderOnBlocks": "预设区域内每多少个方块生成1只眼魔",
    "mrainDownfall": "蘑菇雨生成水滴间隔范围（秒）",
    "rainDownfall": "普通下雨生成水滴间隔范围（秒）",
    "stormDownfall": "暴风雨生成水滴间隔范围（秒）",
    "stormWidth": "暴风雨宽度范围",
    "rainWidth": "普通雨宽度范围",
    "mrainWidth": "蘑菇雨宽度范围",
    "stormSpeed": "暴风雨移动速度",
    "rainSpeed": "普通雨移动速度",
    "mrainSpeed": "蘑菇雨移动速度",
    "AutoSaveTime": "自动存档间隔时间（秒）",
    "GiveMeTaskDistance": "矮人拾取资源后在多大半径内自动找新任务",
    "DebugPath": "开发者调试存档路径（无实际作用）",
    "BlinkTime": "闪烁动画单次周期（秒）",
    "BlinkCount": "闪烁动画次数",
    "ResourceSize": "地上掉落资源的显示尺寸",
    "MaxMonoResEat": "矮人连续吃同一种食物的最大次数",
    "NoFallHeight": "低于/高于此高度不会从悬崖和桥滑落的安全阈值",
    "PauseGrownPlant": "开始砍伐灌木后暂停其生长的时间（秒）",
    "GrownNewPlantTime": "旧灌木位置禁止长出新灌木的时间（秒）",
    "GrownNewPlantDistance": "新灌木与现有灌木的最小间距",
    "FearListValidTime": "恐惧状态持续时间（秒），结束后换任务",
    "FearListChangeTaskCount": "连续受惊多少次后暂时放弃当前任务",
    "FearExcludeTaskTime": "受惊后暂时忽略该任务的时间（秒）",
    "ManaRestoreTime": "恢复1点法力值所需时间（秒），改小回蓝更快",
    "DefaultMagicPortalTime": "魔法传送门默认持续时间（秒）",
    "RadiusSpeechNoTool": "缺乏采集工具时矮人在目标多大半径内会冒泡提示",
    "CancelMissCount": "远程武器连续未命中多少次后取消攻击任务",
    "GenerosityRatio": "金币掉落慷慨度系数",
    "GreedDegree": "金币掉落贪婪指数",
    "MountainBase": "山地底部宽度范围",
    "MountainMaxHeight": "山地最大高度范围",
    "MountainElevation": "山地高度起伏范围",
    "MountainDirtHeight": "山地表面覆盖泥土/黏土高度范围",
    "MountainRockBase": "山地岩石基底占比范围（%）",
    "HillBase": "丘陵底部宽度范围",
    "HillMaxHeight": "丘陵最大高度范围",
    "HillElevation": "丘陵高度起伏",
    "TColdLine": "低温结冰温度阈值",
    "TNormalLine": "常温冻结阈值",
    "THotLine": "高温/炎热阈值",
    "MinMoneyStart": "关卡开局最少初始金币数",
    "LiftCapacity": "电梯单次最大载客/载重数",
    "QuestActivateDelay": "初始任务激活延迟时间（秒）",
    "SkillScrollProportion": "技能书/卷轴出现比例",
    "MonstersCrashMaxCount": "同时攻击/破坏同一方块的怪物数量上限",
    "TechTreeV2BaseProcent": "新版科技树基础进度比例",
    "CollectGuardTime": "收集保护冷却时间（秒）",
    "PlayerDefenceLevel": "玩家防御判定等级阈值",
    "PlayerDefenceRadius": "玩家防御触发半径",
    "FisherSkillStep": "钓鱼技能升级步长",
    "LoggerGrownRadius": "伐木工周围树木生长影响半径",
    "PickEnemyDuration": "选中/锁定敌人的持续判定时间（秒）",
    "PathCalcIterations": "寻路单次迭代次数（影响性能与寻路精度）",
    "PathCalcCount": "单帧同时计算的寻路数量（影响性能）",
    "ItemsCollectDistance": "矮人自动拾取武器/装备/物品的最大距离",
    "DynamicRevalidTime": "掉落资源重新变为可拾取状态的间隔（秒）",
    "PathRecalcRadius": "打开传送门时重算回仓矮人路径的半径",
    "PathCalcWarehousesMax": "寻路同时考虑的最大仓库数量",
}

FTP_TAG_CN = {
    "first_gift": "首次进入游戏赠送钻石数（F2P遗留）",
    "every_day_gift": "每日登录赠送钻石数",
    "new_tech_gift": "解锁新科技奖励钻石数",
    "kill_vampire_gift": "击杀守卫/吸血鬼奖励钻石数",
    "finish_biome_gift": "通关单个生态奖励钻石数",
    "finish_level_gift": "通关关卡/建成传送门奖励钻石数",
    "craft_time_ingredient": "工作台每1个原料增加的制造时间（秒）",
    "craft_ratio": "其它制作台制造时间放大系数",
    "level_exp_ratio": "升级所需经验增长系数（默认3）",
    "max_energy": "单个矮人精力上限（默认100）",
    "energy_restore_speed_first": "低精力阶段睡觉回能速度（点/分钟）",
    "energy_restore_speed_second": "过阈值后睡觉回能速度（点/分钟）",
    "dig_ratio": "全局挖掘/建造/砍树速度系数（默认2）",
    "skill_ratio": "矮人技能加成放大系数（默认2）",
    "mana_restore_time": "恢复1点法力所需时间",
    "dismount": "拆解时间占制造时间的比例（默认0.3）",
    "base_soul_restore_time": "矮人阵亡基础复活时间（分钟）",
    "bonus_soul_restore_time": "灵魂守护者复活加速加成（%）",
}

PANDORA_EVENT_CN = {
    "treasure_found": "发现宝藏（正面）",
    "evil_nest": "邪恶巢穴（负面）",
    "heavenly_abyss": "天降洪水（负面）",
    "prodigal_son": "浪子回头（正面）",
    "reinforcement": "援军抵达（正面）",
    "map_deposits": "发现矿脉地图（正面）",
    "insight": "灵光一闪（正面）",
    "sclerosis": "健忘症（负面）",
    "miner_luck": "矿工好运（正面）",
    "general_health": "全员康复（正面）",
    "fire_event": "火灾事件（负面）",
    "abnormal_warming": "异常升温",
    "nothing_event": "无事发生",
    "neighbors_party": "邻居派对",
    "dragon_event": "巨龙来袭（负面）",
    "seism_event": "地震事件（负面）",
    "grocery_stock": "粮仓补给（正面）",
    "mana_event_empty": "法力枯竭（负面）",
    "mana_event_full": "法力充盈（正面）",
    "global_warming": "全球变暖",
    "glacial_period": "冰河时期",
    "sudden_thaw": "突然解冻",
    "sudden_frost": "突然霜冻",
    "child_of_nature": "自然之子",
    "airborne_assault": "空降突袭（负面）",
    "pack_of_imps": "小恶魔群",
    "remains_of_the_library": "图书馆遗迹（正面）",
    "scroll_ancient_knowledge": "远古知识卷轴（正面）",
    "deposits_found": "发现新矿床（正面）",
    "its_trap": "这是个陷阱！（负面）",
    "midas_touch": "点石成金（正面）",
    "walking_dead": "行尸走肉（负面）",
    "good_season": "丰收季（正面）",
    "powerful_explosion": "剧烈爆炸（负面）",
    "they_are_close": "它们逼近了（负面）",
    "they_late": "它们来迟了",
    "its_water_trap": "水陷阱（负面）",
    "dwarf_shield": "矮人护盾（正面）",
    "metropolis_help": "主城援助（正面）",
    "mole_hole": "鼹鼠洞穴",
    "collector": "收集者/拾荒者",
    "rat_infestation": "鼠患（负面）",
    "pandora_sale": "潘多拉特卖",
}

WISH_CN = {
    "idle_day1": "白天闲置心情气泡1",
    "idle_day2": "白天闲置心情气泡2",
    "idle_night1": "夜晚闲置心情气泡",
    "idle_common1": "日常心情气泡1",
    "idle_common2": "日常心情气泡2",
    "idle_common3": "日常心情气泡3",
    "idle_common4": "日常心情气泡4",
    "idle_common5": "日常心情气泡5",
    "nobed": "没有床气泡",
    "hangry": "饥饿气泡",
    "inwater": "落水气泡",
    "want_sleep": "困倦想睡气泡",
    "waiting": "等待任务气泡",
    "need_home": "需要庇护所气泡",
    "thinking": "寻路思考中气泡",
    "noway": "无路可走气泡",
    "cant_dive": "无法潜水气泡",
    "scared": "受惊害怕气泡",
    "low_energy": "精力不足气泡",
}

CREATURE_PARAM_CN = {
    "ai": "AI行为类型",
    "path_code": "寻路通行编码（慎改）",
    "height": "碰撞高度（像素）",
    "width": "碰撞宽度（像素）",
    "scale": "动画缩放比例",
    "healt": "最大生命值",
    "satiety": "最大饱食度",
    "walk_speed": "行走/移动速度（矮人建议≤2倍，过高会卡墙/梯子）",
    "climbs_speed": "爬墙速度（过高易卡住）",
    "climbs_ladder_speed": "爬梯速度（过高易卡梯子）",
    "laden_speed": "负重搬运时的移动速度",
    "radius": "碰撞/交互半径",
    "fall_height": "无伤摔落最大高度（格）",
    "capacity": "背包/搬运容量",
    "rest_healt": "生命低于该百分比时回去休息",
    "attack": "基础攻击力",
    "attack_healt": "生命低于该比例时仍主动迎战",
    "fatal_attack_healt": "面对移速更高敌人时的迎战血线比例",
    "escape_alone_healt": "单挑逃跑血线比例",
    "escape_most_healt": "群殴逃跑血线比例",
    "call_help_radius": "战斗呼救半径（格）",
    "water_die_time": "水下窒息死亡时间（秒）",
    "retreat": "远程后撤安全距离（格）",
    "base_armor": "基础护甲值/防御参与系数",
    "shot_time": "攻击间隔/出手冷却（秒）",
    "healt_restore": "回血速度/自愈值",
    "fear_radius": "警戒/恐惧触发半径",
    "tour_distance": "巡逻/游荡距离",
    "attack_push": "击退力度",
    "life_time": "存在时长/寿命（秒）",
    "targets": "攻击目标类型列表",
    "targets_exclude": "忽略的目标类型",
    "target_clan": "敌对阵营",
    "through_dwarfs_blocks": "是否可穿过矮人建造的方块",
    "through_doors": "是否可穿过门",
    "through_blocks": "是否可穿墙/穿方块",
    "day_not_kill": "白天是否不会被阳光烧死/自动死亡",
    "escape_distance": "逃跑距离",
    "over_high": "越障高度",
    "jump_down": "允许跳下的高度",
    "path_iterations": "该生物单次寻路迭代次数",
    "arrow_resist": "远程箭矢抗性",
    "resources": "死亡/击杀掉落：格式=物品-数量-概率%（不写概率默认100%）",
}

HOSTILITY_CN = {"harmless": "无害", "nodanger": "低危/中立", "danger": "危险/敌对", "verydanger": "极度危险/Boss"}

BLOCK_PROP_CN = {
    "extract_random": "挖掘时随机掉落指定数量",
    "resource": "资源类方块",
    "comfort": "舒适度加成",
    "light": "照明半径",
    "water_permeable": "透水",
    "can_fall": "受重力下落",
    "no_break": "不可破坏",
    "grave": "刷怪墓碑",
    "plant": "植物生长阶段数",
    "trap": "陷阱",
    "door": "门",
    "switch": "可开关",
    "ore_spawner": "矿脉再生源",
    "spawn_resource": "可再生矿点",
}

RES_PROP_CN = {
    "comfort": "舒适度",
    "speed": "移动速度倍率",
    "attack": "攻击力加成/倍率",
    "build": "建造速度倍率",
    "satiety": "恢复饱食度",
    "healt": "恢复/增加生命",
    "armor": "护甲/防御",
    "craft_time": "制造耗时倍率",
    "dig": "挖掘速度倍率",
    "mine": "采矿速度倍率",
    "capacity": "背包容量加成",
    "no_back_craft": "不可拆解回收",
    "no_shop": "不在商店出售",
    "money": "货币",
    "infinity_count": "无限堆叠",
    "shine": "发光/闪亮",
    "light": "照明",
    "wall": "可作墙/方块摆放",
    "wood": "木材类",
    "water": "水资源",
    "rune": "符文",
    "seed": "种子",
}

SKILL_CN = {
    "logger": "伐木：按技能%提高砍树速度（properties中改数字可放大倍率）",
    "miner": "采矿：按技能%提高挖矿速度（默认1，改大挖得更快）",
    "fisher": "钓鱼：按技能%提高钓鱼速度",
    "swordsman": "战斗：按技能%提高近战伤害/技能加成",
    "archer": "射击：按技能%提高远程射击加成",
    "cook": "烹饪：按技能%×2提高做菜速度",
    "smith": "锻造：按技能%×2提高锻造速度",
    "carpenter": "木工：按技能%×2提高木工制造速度",
    "mage": "法师：按技能%提高魔法技能加成",
    "miller": "碾磨：按技能%×2提高碾磨速度",
    "hunter": "狩猎：按技能%×2提高狩猎效率",
    "climber": "攀爬：按技能%×0.5提高徒手攀爬速度，break=-1降低滑落概率",
    "swimmer": "游泳：按技能%×3减慢水下窒息掉血速度",
    "stonecutter": "石匠：按技能%提高石材加工速度",
}

LUA_HEADERS = {
    "common.lua": "-- 【公共工具脚本】提供 searchPlatform（寻找平坦地形）与 deepcompare（表深度比较）函数\n",
    "game.lua": (
        "-- 【关卡生命周期脚本】create()创建关卡、start()开局执行、update(delta)每帧更新\n"
        "-- 可改项：setWaterDeadline(23) 控制地下/奇境水位限制；底部注释的 disallowResource 可禁用指定资源\n"
    ),
    "generate.lua": (
        "-- 【世界生成脚本】planetId==1沙漠神庙；2/3森林寒冬灯塔；4地下kraken Boss\n"
    ),
    "lighthouse.lua": "-- 【灯塔生成脚本】在指定坐标清理区域、铺石底座并生成 lighthouse 与宝箱\n",
    "lighthouse_chest_OnCrash.lua": "-- 【灯塔宝箱破坏掉落】掉落 lighthouse_part1/2/3 三张配方卷轴\n",
    "rat_drop.lua": "-- 【老鼠事件掉落】触发时生成 1 只 rat\n",
    "skeleton_drop.lua": "-- 【骷髅事件掉落】20%概率刷出 5 只 tf_skeleton；改循环上限可调刷怪数量\n",
    "ww_bullet_drop.lua": "-- 【奇境DLC事件】按关卡等级/5概率刷出 1 个 ww_bullet\n",
    "ww_warrior_drop.lua": "-- 【奇境DLC事件】按关卡等级/5概率刷出 1 个 ww_warrior\n",
}


# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------

def safe_comment(text: str) -> str:
    text = text.replace("\r", " ").replace("\n", " ").replace("\t", " ")
    text = re.sub(r"\s+", " ", text).strip()
    while "--" in text:
        text = text.replace("--", "—")
    if text.endswith("-"):
        text += " "
    return f"<!-- {text} -->"


def load_locales(lang_dir: Path):
    res_map, quest_map, beast_map, tech_map, local_map = {}, {}, {}, {}, {}

    def read_csv_cn(path: Path, target: dict):
        if not path.is_file():
            return
        with path.open("r", encoding="utf-8-sig", errors="replace", newline="") as f:
            reader = csv.reader(f, delimiter=";")
            header = next(reader, None)
            if not header:
                return
            hl = [h.strip().lower() for h in header]
            if "key" not in hl or "chinese" not in hl:
                return
            ki, ci = hl.index("key"), hl.index("chinese")
            for row in reader:
                if len(row) > max(ki, ci) and row[ki].strip() and row[ci].strip():
                    target.setdefault(row[ki].strip(), row[ci].strip())

    if lang_dir.is_dir():
        for p in sorted(lang_dir.glob("craft_resources*.csv")):
            read_csv_cn(p, res_map)
        read_csv_cn(lang_dir / "quests.csv", quest_map)
        read_csv_cn(lang_dir / "beastiary_locale.csv", beast_map)
        read_csv_cn(lang_dir / "tech_locale.csv", tech_map)
        for p in sorted(lang_dir.glob("local*.csv")):
            read_csv_cn(p, local_map)
    return res_map, quest_map, beast_map, tech_map, local_map


def lookup_cn(name_attr: str, title_attr: str, dicts) -> str:
    res_map, quest_map, beast_map, _, local_map = dicts
    if title_attr:
        k = title_attr[1:] if title_attr.startswith("%") else title_attr
        for m in (res_map, quest_map, local_map, beast_map):
            if k in m:
                return m[k]
    if name_attr:
        for m in (beast_map, res_map, local_map):
            if name_attr in m:
                return m[name_attr]
        cand = name_attr.capitalize() + "T"
        if cand in res_map:
            return res_map[cand]
    return ""


def prop_hints(prop_str: str, mapping: dict) -> str:
    if not prop_str:
        return ""
    out = []
    for tok in prop_str.split(","):
        tok = tok.strip()
        if not tok:
            continue
        k, v = (tok.split("=", 1) + [""])[:2]
        k, v = k.strip(), v.strip()
        if k in mapping:
            v_clean = re.sub(r"[А-Яа-яЁё]+", "", v) if v else v
            out.append(f"{mapping[k]}={v_clean}" if v_clean else mapping[k])
    return "；".join(out[:6])


def summarize_drop(drop_str: str, dicts) -> str:
    if not drop_str:
        return ""
    parts = [p.strip() for p in drop_str.split(",") if p.strip()]
    out = []
    for p in parts[:6]:
        segs = p.split("-")
        item_id = segs[0]
        cn = lookup_cn(item_id, "", dicts)
        label = f"{cn}({item_id})" if cn else item_id
        if len(segs) >= 3:
            out.append(f"{label}x{segs[1]}({segs[2]}%)")
        elif len(segs) == 2:
            out.append(f"{label}x{segs[1]}")
        else:
            out.append(f"{label}x1")
    if len(parts) > 6:
        out.append(f"等共{len(parts)}项")
    return "、".join(out)


def build_comment(filename: str, tag: str, attrs: dict, dicts) -> str | None:
    _, _, beast_map, tech_map, _ = dicts
    base = re.sub(r"_\d+(?=\.xml$)", "", filename)
    parts: List[str] = []

    if base == "exp.xml":
        if tag == "exp":
            parts.append(f"经验：{EXP_CMD_CN.get(attrs.get('cmd', ''), attrs.get('cmd', ''))} | first=首次经验 value=重复经验")
        elif tag == "achi":
            parts.append(f"成就经验：{EXP_CMD_CN.get(attrs.get('cmd', ''), attrs.get('cmd', ''))} | count=次数 first=奖励经验")
    elif base == "quests.xml":
        if tag == "quest":
            cn = lookup_cn(attrs.get("name", ""), attrs.get("title", ""), dicts)
            t = tech_map.get(attrs.get("tech", ""), attrs.get("tech", ""))
            msg = f"任务：{cn or attrs.get('name', '')}"
            if t:
                msg += f" | 解锁科技:{t}"
            msg += ' | 可在其下加 <awards exp="99999" resources="物品-数量"/> 改奖励'
            parts.append(msg)
        elif tag in ("dig_property", "dig_tunnel", "kill", "build_block", "house_area", "deep", "food_to_table"):
            for k, lbl in (("count", "数量"), ("area", "房屋面积"), ("deep", "深度"), ("series", "连续格数")):
                if k in attrs:
                    parts.append(f"任务目标：{lbl}={attrs[k]}")
                    break
    elif base == "world.xml" and tag == "param":
        n = attrs.get("name", "")
        v = attrs.get("value", "")
        parts.append(f"世界参数：{WORLD_PARAM_CN.get(n, f'{n}（value={v}）')}")
    elif base == "freetoplay.xml" and tag in FTP_TAG_CN:
        parts.append(f"系数：{FTP_TAG_CN[tag]}")
    elif base == "initial_equipment.xml" and tag == "equip":
        n = attrs.get("name", "")
        cn = lookup_cn(n, "", dicts)
        parts.append(f"开局物品：{cn or n} | count=数量 levels=生效关卡")
    elif base == "wave.xml" and tag == "ratio":
        n = attrs.get("name", "")
        cn = lookup_cn(n, "", dicts)
        parts.append(f"波次怪物：{cn or n} | weight=权重")
    elif base == "wishes.xml" and tag == "wish":
        n = attrs.get("name", "")
        parts.append(f"气泡：{WISH_CN.get(n, n)} | before=延迟 show=时长 interval=间隔")
    elif base == "pandora_events.xml":
        if tag in PANDORA_EVENT_CN:
            parts.append(f"潘多拉事件：{PANDORA_EVENT_CN[tag]} | weight=权重")
        elif tag == "behaviour" and ("_count" in attrs or "_resources" in attrs or "_units" in attrs):
            parts.append("事件效果：可调 _count / _resources / _units")
    elif base == "beastiary.xml" and tag == "beast":
        c = attrs.get("creature", "")
        h = HOSTILITY_CN.get(attrs.get("hostility", ""), attrs.get("hostility", ""))
        parts.append(f"图鉴：{beast_map.get(c, c)} | 敌对度:{h}")
    elif base == "blocks.xml" and tag == "block":
        n = attrs.get("name", "")
        cn = lookup_cn(n, attrs.get("title", ""), dicts)
        items = [f"方块：{cn or n}"]
        if "extract" in attrs:
            items.append(f"extract=挖掘耗时({attrs['extract']}，改小秒挖)")
        if "build" in attrs and attrs["build"] != "0":
            items.append(f"build=建造耗时({attrs['build']})")
        if attrs.get("resource"):
            items.append(f"resource掉落:{summarize_drop(attrs['resource'], dicts)}")
        ph = prop_hints(attrs.get("properties", ""), BLOCK_PROP_CN)
        if ph:
            items.append(ph)
        if len(items) > 1 or cn:
            parts.append(" | ".join(items))
    elif base == "craft_resources.xml" and tag == "resource":
        n = attrs.get("name", "")
        cn = lookup_cn(n, attrs.get("title", ""), dicts)
        items = [f"物品：{cn or n}"]
        if "shop_cost" in attrs:
            items.append(f"商店:{attrs.get('shop_count', '1')}个/{attrs['shop_cost']}币")
        if "build" in attrs:
            items.append(f"可建造:{attrs['build']}")
        ph = prop_hints(attrs.get("properties", ""), RES_PROP_CN)
        if ph:
            items.append(ph)
        parts.append(" | ".join(items))
    elif base == "creatures.xml":
        if tag == "creature":
            n = attrs.get("name", "")
            cn = "矮人矿工(worker)" if n == "worker" else (beast_map.get(n) or lookup_cn(n, "", dicts) or n)
            parts.append(f"生物：{cn}")
        elif tag in CREATURE_PARAM_CN:
            desc = CREATURE_PARAM_CN[tag]
            if tag == "resources" and attrs.get("value"):
                s = summarize_drop(attrs["value"], dicts)
                if s:
                    desc += f" -> {s}"
            parts.append(f"{tag}：{desc}")
    elif base == "items.xml" and tag == "item":
        n = attrs.get("name", "")
        cn = lookup_cn(n, attrs.get("title", ""), dicts)
        items = [f"场景物体：{cn or n}"]
        for k, lbl in (("light", "光照半径"), ("prize", "奖励"), ("spawn", "生成生物")):
            if k in attrs:
                items.append(f"{k}={lbl}({attrs[k]})")
        ph = prop_hints(attrs.get("properties", ""), {**BLOCK_PROP_CN, "healt": "血量", "warehouse": "仓库", "nodig_under": "下方禁挖范围", "removable": "可拆除"})
        if ph:
            items.append(ph)
        if len(items) > 1 or cn:
            parts.append(" | ".join(items))
    elif base == "recipes.xml" and tag == "recipe":
        n = attrs.get("name", "")
        prod = attrs.get("produce", "")
        pb, _, pq = prod.partition("=")
        cn = lookup_cn(pb or n, "", dicts) or lookup_cn(n, "", dicts)
        items = [f"配方：{cn or n}"]
        if prod:
            items.append(f"produce=产出({pb}×{pq or '1'}，改=后数字增产)")
        if attrs.get("craft_need"):
            items.append(f"工作台:{lookup_cn(attrs['craft_need'], '', dicts) or attrs['craft_need']}")
        if attrs.get("group"):
            items.append(f"group={attrs['group']}")
        parts.append(" | ".join(items))

    return safe_comment("；".join(parts)) if parts else None


def _scan_tokens(text: str):
    n = len(text)
    i = 0
    while i < n:
        lt = text.find("<", i)
        if lt == -1:
            yield ("text", text[i:])
            break
        if lt > i:
            yield ("text", text[i:lt])
        if text.startswith("<!--", lt):
            end = text.find("-->", lt + 4)
            end = n if end == -1 else end + 3
            yield ("comment", text[lt:end])
            i = end
        elif text.startswith("<![CDATA[", lt):
            end = text.find("]]>", lt + 9)
            end = n if end == -1 else end + 3
            yield ("cdata", text[lt:end])
            i = end
        elif text.startswith("<?", lt):
            end = text.find("?>", lt + 2)
            end = n if end == -1 else end + 2
            yield ("decl", text[lt:end])
            i = end
        else:
            j = lt + 1
            quote = None
            while j < n:
                ch = text[j]
                if quote:
                    if ch == quote:
                        quote = None
                else:
                    if ch in ('"', "'"):
                        quote = ch
                    elif ch == ">":
                        j += 1
                        break
                j += 1
            yield ("tag", text[lt:j])
            i = j


def _parse_tag(raw: str):
    s = raw[1:-1].strip()
    if s.startswith("/"):
        return s[1:].strip().split()[0], {}, True, False
    is_self = s.endswith("/")
    if is_self:
        s = s[:-1].strip()
    m = re.match(r"([A-Za-z_][\w:.\-]*)", s)
    if not m:
        return "", {}, False, is_self
    rest = s[m.end():]
    attrs = {}
    for am in ATTR_RE.finditer(rest):
        v = am.group(2) if am.group(2) is not None else am.group(3)
        attrs[am.group(1)] = v
    return m.group(1), attrs, False, is_self


def _translate_comments(text: str, ru_zh: Dict[str, str]) -> Tuple[str, int]:
    rep = 0

    def repl(m):
        nonlocal rep
        raw = m.group(1)
        if not CYR_RE.search(raw):
            return m.group(0)
        key = re.sub(r"\s+", " ", raw).strip()
        if key in ru_zh:
            rep += 1
            return safe_comment(ru_zh[key])
        return m.group(0)

    return COM_RE.sub(repl, text), rep


def annotate_xml_text(filename: str, text: str, nl: str, dicts, ru_zh: Dict[str, str]) -> Tuple[str, int, int]:
    text, translated = _translate_comments(text, ru_zh)
    tokens = list(_scan_tokens(text))
    out: List[str] = []
    inserted = 0
    last_indent = ""
    i = 0
    total = len(tokens)

    while i < total:
        kind, raw = tokens[i]
        if kind == "text":
            if "\n" in raw:
                tail = raw.rsplit("\n", 1)[1]
                if tail.strip() == "":
                    last_indent = tail
            elif not out and raw.strip() == "":
                last_indent = raw
            out.append(raw)
            i += 1
            continue
        if kind != "tag":
            out.append(raw)
            i += 1
            continue

        tag, attrs, is_close, is_self = _parse_tag(raw)
        if not tag or is_close:
            out.append(raw)
            i += 1
            continue

        cur_indent = last_indent
        comment = build_comment(filename, tag, attrs, dicts)
        out.append(raw)

        if is_self and comment:
            k = i + 1
            placed = False
            while k < total:
                tk, tr = tokens[k]
                if tk == "comment" and "\n" not in tr:
                    out.append(tr)
                    k += 1
                    continue
                if tk == "text":
                    if "\n" in tr:
                        before_nl, rest = tr.split("\n", 1)
                        out.append(before_nl + "\n")
                        out.append(f"{cur_indent}{comment}{nl}")
                        tokens[k] = ("text", rest)
                        inserted += 1
                        i = k - 1
                        placed = True
                        break
                    elif tr.strip() == "":
                        out.append(tr)
                        k += 1
                        continue
                break
            if not placed:
                out.append(f"{nl}{cur_indent}{comment}")
                inserted += 1
                i = k - 1
        elif not is_self and comment:
            if i + 1 < total and tokens[i + 1][0] == "text" and "\n" in tokens[i + 1][1]:
                before_nl, rest = tokens[i + 1][1].split("\n", 1)
                if before_nl.strip() == "":
                    out.append(before_nl + "\n")
                    out.append(f"{cur_indent}  {comment}{nl}")
                    tokens[i + 1] = ("text", rest)
                    inserted += 1
        i += 1

    return "".join(out), inserted, translated


def canonical_tree(path: Path):
    root = ET.parse(path).getroot()

    def norm(el):
        return (el.tag, tuple(sorted(el.attrib.items())), (el.text or "").strip(), (el.tail or "").strip(), tuple(norm(c) for c in el))

    return norm(root)


def copy_docs_to_game(game_dir: Path, log_cb: Callable[[str], None] = print) -> int:
    copied = 0
    for doc_name in ("TXT和CSV参数中文说明.md", "其他可修改文件与说明.md"):
        src = resource_path(f"docs/{doc_name}")
        if src.is_file():
            shutil.copy2(src, game_dir / doc_name)
            copied += 1
    if copied:
        log_cb(f"已写入 {copied} 份中文参数说明文档到游戏根目录。")
    return copied


def run_annotation_pipeline(game_dir: Path, log_cb: Callable[[str], None] = print) -> Dict[str, int]:
    """Back up and annotate XMLs, translate Russian comments, annotate skills.xml & Lua scripts."""
    data_dir = game_dir / "data"
    if not data_dir.is_dir():
        raise FileNotFoundError("未找到 data/ 目录，如为 main.pak 请先执行解包。")

    ensure_backups(game_dir, log_cb=log_cb)
    bak_data = game_dir / "data_backup_orig"
    ru_zh = load_ru_zh_dict()
    dicts = load_locales(game_dir / "lang")
    log_cb(f"已加载本地词典：物品={len(dicts[0])} 任务={len(dicts[1])} 生物={len(dicts[2])} 科技={len(dicts[3])} | 俄中词典={len(ru_zh)}")

    stats = {"xml_ok": 0, "xml_err": 0, "comments": 0, "translated": 0, "lua": 0}

    # 1. Core 95 gameplay XMLs (annotated from clean backup so always idempotent)
    files = sorted(f for f in os.listdir(bak_data) if TARGET_XML_RE.match(f))
    for fname in files:
        src = bak_data / fname
        dst = data_dir / fname
        raw = src.read_bytes()
        has_bom = raw.startswith(b"\xef\xbb\xbf")
        txt = raw.decode("utf-8-sig")
        nl = "\r\n" if "\r\n" in txt else "\n"
        new_txt, ins, tr = annotate_xml_text(fname, txt, nl, dicts, ru_zh)
        new_txt = re.sub(
            r'(<\?xml[^>]*?encoding=["\'])windows-1251(["\'])',
            r"\1utf-8\2",
            new_txt,
            count=1,
            flags=re.IGNORECASE,
        )
        dst.write_bytes((b"\xef\xbb\xbf" if has_bom else b"") + new_txt.encode("utf-8"))
        try:
            if canonical_tree(src) != canonical_tree(dst):
                raise ValueError("结构或数值不一致")
            stats["xml_ok"] += 1
            stats["comments"] += ins
            stats["translated"] += tr
        except Exception as exc:
            dst.write_bytes(raw)
            stats["xml_err"] += 1
            log_cb(f"[回滚] {fname}: {exc}")

    # 2. data/Components/**/*.xml Russian comments
    comp_bak = bak_data / "Components"
    if comp_bak.is_dir():
        for src in sorted(comp_bak.rglob("*.xml")):
            rel = src.relative_to(comp_bak)
            dst = data_dir / "Components" / rel
            raw = src.read_bytes()
            has_bom = raw.startswith(b"\xef\xbb\xbf")
            txt = raw.decode("utf-8-sig")
            if not CYR_RE.search(txt):
                continue
            new_txt, tr = _translate_comments(txt, ru_zh)
            if tr == 0:
                continue
            new_txt = re.sub(
                r'(<\?xml[^>]*?encoding=["\'])windows-1251(["\'])',
                r"\1utf-8\2",
                new_txt,
                count=1,
                flags=re.IGNORECASE,
            )
            dst.parent.mkdir(parents=True, exist_ok=True)
            dst.write_bytes((b"\xef\xbb\xbf" if has_bom else b"") + new_txt.encode("utf-8"))
            try:
                if canonical_tree(src) != canonical_tree(dst):
                    raise ValueError("结构不一致")
                stats["xml_ok"] += 1
                stats["translated"] += tr
            except Exception as exc:
                dst.write_bytes(raw)
                stats["xml_err"] += 1
                log_cb(f"[回滚] Components/{rel}: {exc}")

    # 3. lang/Chinese/data/skills.xml
    skills_bak = game_dir / "extras_backup_orig" / "lang_Chinese_data" / "skills.xml"
    skills_dst = game_dir / "lang" / "Chinese" / "data" / "skills.xml"
    if skills_bak.is_file():
        txt = skills_bak.read_text(encoding="utf-8-sig")
        nl = "\r\n" if "\r\n" in txt else "\n"
        txt, tr = _translate_comments(txt, ru_zh)
        lines = []
        for line in txt.splitlines():
            lines.append(line)
            m = re.search(r'<skill\s+name="([^"]+)"', line)
            if m and m.group(1) in SKILL_CN:
                indent = line[: len(line) - len(line.lstrip())]
                lines.append(f"{indent}<!-- {SKILL_CN[m.group(1)]} -->")
        skills_dst.write_text(nl.join(lines), encoding="utf-8")
        if canonical_tree(skills_bak) == canonical_tree(skills_dst):
            stats["xml_ok"] += 1
            stats["translated"] += tr
            stats["comments"] += len(SKILL_CN)
        else:
            shutil.copy2(skills_bak, skills_dst)
            stats["xml_err"] += 1
            log_cb("[回滚] skills.xml 结构校验失败")

    # 4. scripts/*.lua
    lua_bak = game_dir / "extras_backup_orig" / "scripts"
    if lua_bak.is_dir():
        for name, hdr in LUA_HEADERS.items():
            src = lua_bak / name
            dst = game_dir / "scripts" / name
            if src.is_file():
                raw = src.read_text(encoding="utf-8-sig")
                nl = "\r\n" if "\r\n" in raw else "\n"
                dst.write_text(hdr.replace("\n", nl) + raw, encoding="utf-8")
                stats["lua"] += 1

    copy_docs_to_game(game_dir, log_cb=log_cb)
    log_cb(
        f"完成！校验通过 XML={stats['xml_ok']} 个，失败回滚={stats['xml_err']} 个，"
        f"新增中文注释={stats['comments']} 条，汉化俄文={stats['translated']} 条，Lua脚本={stats['lua']} 个。"
    )
    return stats
