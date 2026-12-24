# -*- coding: utf-8 -*-
"""
Visual value reader/writer for Craft The World data files.
All multiplier transforms read from data_backup_orig/ to prevent compounding,
while preserving Chinese comments whenever possible and validating every XML write.
"""

from __future__ import annotations

import re
import xml.etree.ElementTree as ET
from pathlib import Path
from typing import Dict, List, Tuple

from core_scanner import ensure_backups

EXP_ITEMS = [
    ("crash_block", "挖掘方块"),
    ("dig_inclusion", "挖掘矿脉/内含物"),
    ("new_recipe", "发现新配方"),
    ("kill_animal", "击杀动物"),
    ("kill_monster", "击杀怪物"),
    ("craft_recipe", "合成配方"),
    ("build_block", "建造方块"),
]

WORKER_PARAMS = [
    ("healt", "生命值"),
    ("satiety", "饱食度"),
    ("walk_speed", "行走速度 (建议≤2倍)"),
    ("climbs_speed", "爬墙速度 (建议≤2倍)"),
    ("climbs_ladder_speed", "爬梯速度 (建议≤2倍)"),
    ("capacity", "背包/搬运容量"),
    ("attack", "空手攻击力"),
    ("fall_height", "无伤摔落高度(格)"),
]

WORLD_QUICK_PARAMS = [
    ("DayTime", "白天时长(秒)"),
    ("NightTime", "夜晚时长(秒)"),
    ("ManaRestoreTime", "回1点法力耗时(秒)"),
    ("HealtRestoreTime", "回1点生命耗时(秒)"),
    ("SatietyDecrement", "空闲饱食衰减周期(秒)"),
    ("SatietyDecrementRun", "工作饱食衰减周期(秒)"),
    ("DirectControlSpeedRatio", "直控矮人移速倍率"),
    ("HouseMinArea", "房屋最小面积(格)"),
    ("HouseTotemRadius", "图腾作用半径(格)"),
    ("AutoSaveTime", "自动存档间隔(秒)"),
    ("MaxInSeqDigCount", "单次连续挖掘格数"),
    ("LiftCapacity", "电梯载重/人数"),
]

SKILL_LABELS = {
    "logger": "伐木",
    "miner": "采矿",
    "fisher": "钓鱼",
    "swordsman": "战斗",
    "archer": "射击",
    "cook": "烹饪",
    "smith": "锻造",
    "carpenter": "木工",
    "mage": "法师",
    "miller": "碾磨",
    "hunter": "狩猎",
    "climber": "攀爬",
    "swimmer": "游泳",
    "stonecutter": "石匠",
}

DIFF_LABELS = ["极易 (0)", "简单 (1)", "普通 (2)", "困难 (3)", "极难 (4)", "噩梦 (5)"]

FAST_LEVELS_2_15 = {
    2: 10, 3: 50, 4: 125, 5: 250, 6: 500, 7: 600, 8: 700,
    9: 800, 10: 900, 11: 1000, 12: 1100, 13: 1200, 14: 1500, 15: 1600,
}


def _validate_and_write(path: Path, text: str, had_bom: bool) -> None:
    # Normalize windows-1251 declaration before saving UTF-8
    text = re.sub(
        r'(<\?xml[^>]*?encoding=["\'])windows-1251(["\'])',
        r"\1utf-8\2",
        text,
        count=1,
        flags=re.IGNORECASE,
    )
    ET.fromstring(text)
    raw = (b"\xef\xbb\xbf" if had_bom else b"") + text.encode("utf-8")
    path.write_bytes(raw)


def _read_text(path: Path) -> Tuple[str, bool]:
    raw = path.read_bytes()
    has_bom = raw.startswith(b"\xef\xbb\xbf")
    return raw.decode("utf-8-sig"), has_bom


# ---------------------------------------------------------------------------
# 1. exp.xml
# ---------------------------------------------------------------------------

def read_exp(game_dir: Path) -> Dict[str, Tuple[str, str]]:
    p = game_dir / "data" / "exp.xml"
    if not p.is_file():
        return {}
    root = ET.parse(p).getroot()
    out = {}
    for el in root.findall("./experience/exp"):
        cmd = el.attrib.get("cmd", "")
        out[cmd] = (el.attrib.get("first", "0"), el.attrib.get("value", "0"))
    return out


def save_exp(game_dir: Path, values: Dict[str, Tuple[str, str]]) -> None:
    ensure_backups(game_dir, log_cb=lambda *_: None)
    p = game_dir / "data" / "exp.xml"
    text, bom = _read_text(p)
    for cmd, (first_v, val_v) in values.items():
        pat = re.compile(rf'(<exp\s+[^>]*cmd="{re.escape(cmd)}"[^>]*?)(/?>)')
        def repl(m):
            tag = m.group(1)
            tag = re.sub(r'first="[^"]*"', f'first="{first_v}"', tag)
            tag = re.sub(r'value="[^"]*"', f'value="{val_v}"', tag)
            return tag + m.group(2)
        text = pat.sub(repl, text, count=1)
    _validate_and_write(p, text, bom)


# ---------------------------------------------------------------------------
# 2. char_levels.txt
# ---------------------------------------------------------------------------

def read_levels(game_dir: Path) -> List[Tuple[int, str, str]]:
    p = game_dir / "data" / "char_levels.txt"
    if not p.is_file():
        return []
    rows = []
    for line in p.read_text(encoding="utf-8-sig", errors="replace").splitlines():
        parts = line.split()
        if len(parts) >= 3 and parts[0].isdigit():
            rows.append((int(parts[0]), parts[1], parts[2]))
    return rows


def save_levels(game_dir: Path, rows: List[Tuple[int, str, str]]) -> None:
    ensure_backups(game_dir, log_cb=lambda *_: None)
    p = game_dir / "data" / "char_levels.txt"
    raw = p.read_bytes()
    nl = "\r\n" if b"\r\n" in raw else "\n"
    content = nl.join(f"{lv} {exp} {coef}" for lv, exp, coef in rows)
    p.write_text(content, encoding="utf-8")


# ---------------------------------------------------------------------------
# 3. creatures.xml -> worker
# ---------------------------------------------------------------------------

def _worker_block_span(text: str) -> Tuple[int, int]:
    m = re.search(r'<creature\s+name="worker"\s*>', text)
    if not m:
        raise ValueError("未在 creatures.xml 中找到 worker 定义")
    end = text.find("</creature>", m.end())
    if end == -1:
        raise ValueError("worker 标签未闭合")
    return m.start(), end


def read_worker(game_dir: Path) -> Dict[str, str]:
    p = game_dir / "data" / "creatures.xml"
    if not p.is_file():
        return {}
    text, _ = _read_text(p)
    s, e = _worker_block_span(text)
    block = text[s:e]
    out = {}
    for key, _ in WORKER_PARAMS:
        m = re.search(rf'<{re.escape(key)}\s+value="([^"]*)"\s*/>', block)
        if m:
            out[key] = m.group(1)
    return out


def save_worker(game_dir: Path, values: Dict[str, str]) -> None:
    ensure_backups(game_dir, log_cb=lambda *_: None)
    p = game_dir / "data" / "creatures.xml"
    text, bom = _read_text(p)
    s, e = _worker_block_span(text)
    block = text[s:e]
    for key, val in values.items():
        val = val.strip()
        if not val:
            continue
        block = re.sub(
            rf'(<{re.escape(key)}\s+value=")[^"]*("\s*/>)',
            rf'\g<1>{val}\g<2>',
            block,
            count=1,
        )
    new_text = text[:s] + block + text[e:]
    _validate_and_write(p, new_text, bom)


# ---------------------------------------------------------------------------
# 4. lang/Chinese/data/skills.xml
# ---------------------------------------------------------------------------

def read_skills(game_dir: Path) -> Dict[str, str]:
    p = game_dir / "lang" / "Chinese" / "data" / "skills.xml"
    if not p.is_file():
        return {}
    root = ET.parse(p).getroot()
    out = {}
    for el in root.findall("./skills/skill"):
        name = el.attrib.get("name", "")
        props = el.attrib.get("properties", "")
        m = re.search(rf'{re.escape(name)}=([\-0-9.]+)', props)
        if m:
            out[name] = m.group(1)
    return out


def save_skills(game_dir: Path, values: Dict[str, str]) -> None:
    ensure_backups(game_dir, log_cb=lambda *_: None)
    p = game_dir / "lang" / "Chinese" / "data" / "skills.xml"
    text, bom = _read_text(p)
    for name, val in values.items():
        val = val.strip()
        if not val:
            continue
        pat = re.compile(rf'(<skill\s+name="{re.escape(name)}"[^>]*?properties="[^"]*?{re.escape(name)}=)[\-0-9.]+([^"]*")')
        text = pat.sub(rf'\g<1>{val}\g<2>', text, count=1)
    _validate_and_write(p, text, bom)


# ---------------------------------------------------------------------------
# 5. difficulty.csv
# ---------------------------------------------------------------------------

def read_difficulty(game_dir: Path) -> List[Tuple[str, str]]:
    p = game_dir / "data" / "difficulty.csv"
    if not p.is_file():
        return []
    rows = []
    for line in p.read_text(encoding="utf-8-sig").splitlines()[1:]:
        parts = line.strip().split(";")
        if len(parts) >= 2:
            rows.append((parts[0], parts[1]))
    return rows


def save_difficulty(game_dir: Path, rows: List[Tuple[str, str]]) -> None:
    ensure_backups(game_dir, log_cb=lambda *_: None)
    p = game_dir / "data" / "difficulty.csv"
    lines = ["damage;healt"] + [f"{d};{h}" for d, h in rows]
    p.write_text("\r\n".join(lines), encoding="utf-8")


# ---------------------------------------------------------------------------
# 6. world.xml quick params
# ---------------------------------------------------------------------------

def read_world_quick(game_dir: Path) -> Dict[str, str]:
    p = game_dir / "data" / "world.xml"
    if not p.is_file():
        return {}
    root = ET.parse(p).getroot()
    found = {el.attrib.get("name", ""): el.attrib.get("value", "") for el in root.findall("./param")}
    return {k: found[k] for k, _ in WORLD_QUICK_PARAMS if k in found}


def save_world_quick(game_dir: Path, values: Dict[str, str]) -> None:
    ensure_backups(game_dir, log_cb=lambda *_: None)
    p = game_dir / "data" / "world.xml"
    text, bom = _read_text(p)
    for key, val in values.items():
        val = val.strip()
        if not val:
            continue
        # Only replace uncommented <param ... />
        text = re.sub(
            rf'(?m)^([ \t]*<param\s+name="{re.escape(key)}"\s+value=")[^"]*("\s*/>)',
            rf'\g<1>{val}\g<2>',
            text,
            count=1,
        )
    _validate_and_write(p, text, bom)


# ---------------------------------------------------------------------------
# 7. initial_equipment.xml (starting money)
# ---------------------------------------------------------------------------

def read_starting_money(game_dir: Path) -> Tuple[bool, str]:
    p = game_dir / "data" / "initial_equipment.xml"
    if not p.is_file():
        return False, "9999"
    root = ET.parse(p).getroot()
    for el in root.findall("./equip"):
        if el.attrib.get("name") == "money":
            return True, el.attrib.get("count", "9999")
    return False, "9999"


def read_starting_items(game_dir: Path) -> List[Tuple[str, int]]:
    """Read custom starting items (including money) added via CTW-ZH-Studio or money entry."""
    p = game_dir / "data" / "initial_equipment.xml"
    if not p.is_file():
        return []
    text, _ = _read_text(p)
    items: List[Tuple[str, int]] = []
    # Match money entry + any entry tagged with CTW-ZH-START
    for m in re.finditer(r'(?m)^[ \t]*<equip\s+name="([^"]+)"[^>]*?count="(\d+)"[^>]*/>(.*)$', text):
        name, cnt, tail = m.group(1), int(m.group(2)), m.group(3)
        if name == "money" or "CTW-ZH-START" in tail:
            items.append((name, cnt))
    return items


def save_starting_items(game_dir: Path, items: List[Tuple[str, int]]) -> None:
    """Replace custom starting items (money + CTW-ZH-START tagged) safely, preserving official lines."""
    ensure_backups(game_dir, log_cb=lambda *_: None)
    p = game_dir / "data" / "initial_equipment.xml"
    text, bom = _read_text(p)
    # Remove previous money entries and CTW-ZH-START entries (plus their auto comments)
    text = re.sub(
        r'(?m)^[ \t]*<equip\s+name="money"[^>]*/>[^\r\n]*(?:\r?\n[ \t]*<!--[^>]*金币[^>]*-->)?\r?\n?',
        "",
        text,
    )
    text = re.sub(
        r'(?m)^[ \t]*<equip\s+[^>]*/>\s*<!--\s*CTW-ZH-START\s*-->\r?\n?',
        "",
        text,
    )
    nl = "\r\n" if "\r\n" in text else "\n"
    lines = []
    for name, qty in items:
        clean_name = name.strip()
        clean_qty = max(1, int(qty))
        if not clean_name:
            continue
        lines.append(
            f'    <equip name="{clean_name}" levels="1" include="all" exclude="" slot="-1" count="{clean_qty}" enable_recipe="false" /> <!-- CTW-ZH-START -->{nl}'
        )
    if lines:
        text = text.replace("</root>", "".join(lines) + "</root>", 1)
    _validate_and_write(p, text, bom)


def save_starting_money(game_dir: Path, enabled: bool, count: str) -> None:
    cur = [(n, q) for n, q in read_starting_items(game_dir) if n != "money"]
    if enabled:
        cur.insert(0, ("money", max(1, int(float(count)))))
    save_starting_items(game_dir, cur)


def parse_resource_list(res_str: str) -> List[Tuple[str, int]]:
    out: List[Tuple[str, int]] = []
    for tok in (res_str or "").split(","):
        tok = tok.strip()
        if not tok:
            continue
        name, sep, q = tok.partition("-")
        qty = int(q) if (sep and q.isdigit()) else 1
        out.append((name.strip(), max(1, qty)))
    return out


def format_resource_list(items: List[Tuple[str, int]]) -> str:
    return ",".join(f"{n}-{max(1, int(q))}" for n, q in items if n.strip())


# ---------------------------------------------------------------------------
# 8. quests.xml (first quest cut_tree award)
# ---------------------------------------------------------------------------

def read_first_quest_award(game_dir: Path) -> Tuple[bool, str, str]:
    p = game_dir / "data" / "quests.xml"
    if not p.is_file():
        return False, "99999", "chopper_iron-2,pick_iron-3"
    text, _ = _read_text(p)
    m = re.search(r'<quest\s+name="cut_tree"[^>]*>.*?</quest>', text, re.S)
    if not m:
        return False, "99999", ""
    # Strip XML comments so we only detect truly active <awards ... /> tags
    blk = re.sub(r"<!--.*?-->", "", m.group(0), flags=re.S)
    act = re.search(r'<awards\s+[^>]*?exp="(\d+)"(?:\s+resources="([^"]*)")?[^>]*/>', blk)
    if act:
        return True, act.group(1), act.group(2) or ""
    return False, "99999", "chopper_iron-2,pick_iron-3"


def save_first_quest_award(game_dir: Path, enabled: bool, exp_val: str, res_val: str) -> None:
    ensure_backups(game_dir, log_cb=lambda *_: None)
    p = game_dir / "data" / "quests.xml"
    text, bom = _read_text(p)
    m = re.search(r'<quest\s+name="cut_tree"[^>]*>.*?</quest>', text, re.S)
    if not m:
        raise ValueError("未在 quests.xml 中找到 cut_tree 任务")
    blk = m.group(0)
    # Remove any previous injected active award tagged with marker comment
    blk = re.sub(r'\s*<awards\s+[^>]*/>\s*<!--\s*CTW-ZH-AWARD\s*-->', "", blk)
    if enabled:
        nl = "\r\n" if "\r\n" in text else "\n"
        exp_clean = str(max(0, int(float(exp_val))))
        res_clean = res_val.strip()
        if res_clean:
            tag = f'    <awards exp="{exp_clean}" resources="{res_clean}" /> <!-- CTW-ZH-AWARD -->'
        else:
            tag = f'    <awards exp="{exp_clean}" /> <!-- CTW-ZH-AWARD -->'
        blk = blk.replace("</quest>", f"{nl}{tag}{nl}  </quest>", 1)
    new_text = text[: m.start()] + blk + text[m.end() :]
    _validate_and_write(p, new_text, bom)


# ---------------------------------------------------------------------------
# 9. Batch multipliers (ALWAYS computed from data_backup_orig to avoid compounding!)
# ---------------------------------------------------------------------------

def _scale_drop_string(drop_str: str, mult: float) -> str:
    if not drop_str.strip():
        return drop_str
    out = []
    for tok in drop_str.split(","):
        tok = tok.strip()
        if not tok:
            continue
        segs = tok.split("-")
        name = segs[0]
        if len(segs) == 1:
            qty = max(1, round(1 * mult))
            out.append(f"{name}-{qty}" if qty != 1 else name)
        elif len(segs) == 2:
            qpart = segs[1]
            if qpart.isdigit():
                qty = max(1, round(int(qpart) * mult))
                out.append(f"{name}-{qty}")
            elif "|" in qpart:
                # e.g. dirt-1|2
                rng = []
                for x in qpart.split("|"):
                    rng.append(str(max(1, round(int(x) * mult))) if x.isdigit() else x)
                out.append(f"{name}-{'|'.join(rng)}")
            else:
                out.append(tok)
        else:
            qpart = segs[1]
            if qpart.isdigit():
                segs[1] = str(max(1, round(int(qpart) * mult)))
            out.append("-".join(segs))
    return ",".join(out)


def _scale_produce_string(prod_str: str, mult: float) -> str:
    if not prod_str.strip() or mult == 1.0:
        return prod_str
    pb, sep, pq = prod_str.partition("=")
    base_qty = int(pq) if (sep and pq.isdigit()) else 1
    new_qty = max(1, round(base_qty * mult))
    return f"{pb}={new_qty}" if new_qty != 1 else pb


def apply_batch_multipliers(
    game_dir: Path,
    extract_speed_mult: float = 1.0,
    block_drop_mult: float = 1.0,
    creature_drop_mult: float = 1.0,
    recipe_out_mult: float = 1.0,
    re_annotate: bool = True,
    log_cb=print,
) -> Dict[str, int]:
    """
    Apply global multipliers cleanly from data_backup_orig/ so repeated calls never compound.
    Preserves current worker stats in creatures.xml and re-applies Chinese comments if enabled.
    """
    ensure_backups(game_dir, log_cb=log_cb)
    bak = game_dir / "data_backup_orig"
    dst_dir = game_dir / "data"
    counts = {"blocks": 0, "creatures": 0, "recipes": 0}

    # Preserve current customized dwarf worker params before regenerating creatures.xml
    saved_worker = read_worker(game_dir)

    dicts = None
    ru_zh = None
    if re_annotate:
        from core_annotator import load_locales, load_ru_zh_dict, annotate_xml_text
        dicts = load_locales(game_dir / "lang")
        ru_zh = load_ru_zh_dict()

    def _finish(src_name: str, text: str, bom: bool) -> str:
        if re_annotate and dicts is not None and ru_zh is not None:
            nl = "\r\n" if "\r\n" in text else "\n"
            text, _, _ = annotate_xml_text(src_name, text, nl, dicts, ru_zh)
        return text

    # Blocks
    for src in sorted(bak.glob("blocks*.xml")):
        dst = dst_dir / src.name
        text, bom = _read_text(src)
        if extract_speed_mult != 1.0:
            def ext_repl(m):
                orig = float(m.group(2))
                if orig <= 0:
                    return m.group(0)
                new_v = max(1, round(orig / extract_speed_mult))
                return f'{m.group(1)}{new_v}{m.group(3)}'
            text = re.sub(r'(extract=")([0-9.]+)(")', ext_repl, text)
        if block_drop_mult != 1.0:
            def res_repl(m):
                return f'{m.group(1)}{_scale_drop_string(m.group(2), block_drop_mult)}{m.group(3)}'
            text = re.sub(r'(\bresource=")([^"]+)(")', res_repl, text)
        _validate_and_write(dst, _finish(src.name, text, bom), bom)
        counts["blocks"] += 1

    # Creatures drop
    for src in sorted(bak.glob("creatures*.xml")):
        dst = dst_dir / src.name
        text, bom = _read_text(src)
        if creature_drop_mult != 1.0:
            def cd_repl(m):
                return f'{m.group(1)}{_scale_drop_string(m.group(2), creature_drop_mult)}{m.group(3)}'
            text = re.sub(r'(<resources\s+value=")([^"]+)(")', cd_repl, text)
        _validate_and_write(dst, _finish(src.name, text, bom), bom)
        counts["creatures"] += 1

    # Restore customized worker stats on top of regenerated creatures.xml
    if saved_worker:
        save_worker(game_dir, saved_worker)

    # Recipes output
    for src in sorted(bak.glob("recipes*.xml")):
        dst = dst_dir / src.name
        text, bom = _read_text(src)
        if recipe_out_mult != 1.0:
            def rp_repl(m):
                return f'{m.group(1)}{_scale_produce_string(m.group(2), recipe_out_mult)}{m.group(3)}'
            text = re.sub(r'(\bproduce=")([^"]+)(")', rp_repl, text)
        _validate_and_write(dst, _finish(src.name, text, bom), bom)
        counts["recipes"] += 1

    log_cb(
        f"倍率已基于原备份重新应用（保留中文注释与矮人自定义属性）：方块={counts['blocks']}，生物={counts['creatures']}，配方={counts['recipes']}。"
    )
    return counts
