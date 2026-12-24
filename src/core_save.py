# -*- coding: utf-8 -*-
"""
Reader & safe in-place editor for Craft The World save file inventory arrays (.sav).
Leaves file length, offsets, headers, and unrelated sections 100% untouched.
Always creates a non-destructive .orig backup on first edit and verifies buffer integrity before writing.
"""

from __future__ import annotations

import os
import shutil
import struct
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Dict, List, Optional, Tuple

LEVEL_CN_MAP = {
    "dlc_temples": "神庙 DLC",
    "two_fortress": "双堡 DLC",
    "lonely_mountain": "孤山 DLC",
    "wonderwood": "奇境 DLC",
    "primalcraft": "原始世界 DLC",
    "underground": "地下世界",
    "desert": "沙漠世界",
    "winter": "寒冬世界",
    "forest": "森林世界",
    "usual_medium": "森林世界",
    "usual_cold": "寒冬世界",
    "usual_desert": "沙漠世界",
}


@dataclass
class SaveFileInfo:
    path: Path
    slot_name: str
    level_raw: str
    level_cn: str
    version: int
    size: int
    mtime: datetime
    item_count: int
    nonzero_count: int
    has_orig_backup: bool

    def display_text(self) -> str:
        t = self.mtime.strftime("%Y-%m-%d %H:%M")
        bak = "已备份" if self.has_orig_backup else "未备份"
        return f"[{self.slot_name}] {self.path.name} — {self.level_cn} (库存{self.nonzero_count}种 | {t} | {bak})"


@dataclass
class SaveItemRecord:
    item_id: str
    count: int
    count_offset: int
    flags_offset: int
    orig_flags: bytes


def default_saves_root() -> Path:
    appdata = os.environ.get("APPDATA", "")
    if appdata:
        return Path(appdata) / "dekovir" / "crafttheworld" / "saves"
    return Path.home() / "AppData" / "Roaming" / "dekovir" / "crafttheworld" / "saves"


def _friendly_level_name(level_raw: str) -> str:
    low = level_raw.lower()
    for key, cn in LEVEL_CN_MAP.items():
        if key in low:
            return cn
    return level_raw or "未知世界"


def _find_inventory_header(data: bytes) -> Tuple[int, int]:
    """Return (array_start_offset, array_count) for the inventory section."""
    needle = struct.pack("<I", 5) + b"dirt\x00"
    pos = 0
    while True:
        idx = data.find(needle, pos)
        if idx == -1:
            raise ValueError("未在存档中找到资源库存段（dirt 锚点缺失）")
        if idx >= 4:
            arr_count = struct.unpack_from("<I", data, idx - 4)[0]
            # Sanity check: Craft The World inventory has ~500..10000 item slots, followed by 'sand'
            sand_needle = struct.pack("<I", 5) + b"sand\x00"
            if 100 <= arr_count <= 20000 and idx + len(needle) + 14 < len(data):
                if data[idx + len(needle) + 14 : idx + len(needle) + 14 + len(sand_needle)] == sand_needle:
                    return idx, arr_count
        pos = idx + 1


def _parse_header_meta(data: bytes) -> Tuple[int, int, str]:
    if len(data) < 20:
        return 0, 0, ""
    ver, lvl = struct.unpack_from("<II", data, 0)
    slen = struct.unpack_from("<I", data, 12)[0]
    level_raw = ""
    if 0 < slen < 260 and 16 + slen <= len(data):
        level_raw = data[16 : 16 + slen].decode("ascii", errors="replace").rstrip("\x00")
    return ver, lvl, level_raw


def parse_save_inventory(sav_path: Path) -> Tuple[SaveFileInfo, List[SaveItemRecord]]:
    """Parse all inventory item slots from a .sav file."""
    data = sav_path.read_bytes()
    ver, _lvl, level_raw = _parse_header_meta(data)
    start_off, arr_count = _find_inventory_header(data)

    records: List[SaveItemRecord] = []
    cur = start_off
    for _ in range(arr_count):
        if cur + 4 > len(data):
            raise ValueError("存档资源段意外截断")
        nlen = struct.unpack_from("<I", data, cur)[0]
        if nlen < 2 or nlen > 100 or cur + 4 + nlen + 14 > len(data):
            raise ValueError(f"存档资源段格式异常（offset={cur}, nlen={nlen}）")
        raw_name = data[cur + 4 : cur + 4 + nlen]
        if not raw_name.endswith(b"\x00"):
            raise ValueError(f"资源名未以 \\0 结尾（offset={cur}）")
        name = raw_name[:-1].decode("ascii", errors="strict")
        count_off = cur + 4 + nlen
        flags_off = count_off + 4
        count = struct.unpack_from("<I", data, count_off)[0]
        flags = data[flags_off : flags_off + 10]
        records.append(
            SaveItemRecord(
                item_id=name,
                count=count,
                count_offset=count_off,
                flags_offset=flags_off,
                orig_flags=flags,
            )
        )
        cur = flags_off + 10

    st = sav_path.stat()
    orig_bak = _orig_backup_path(sav_path)
    nonzero = sum(1 for r in records if r.count > 0)
    info = SaveFileInfo(
        path=sav_path,
        slot_name=sav_path.parent.name,
        level_raw=level_raw,
        level_cn=_friendly_level_name(level_raw),
        version=ver,
        size=st.st_size,
        mtime=datetime.fromtimestamp(st.st_mtime),
        item_count=len(records),
        nonzero_count=nonzero,
        has_orig_backup=orig_bak.is_file(),
    )
    return info, records


def scan_save_files(saves_root: Optional[Path] = None) -> List[SaveFileInfo]:
    """Scan Craft The World saves folder for .sav files (newest first)."""
    root = saves_root or default_saves_root()
    if not root.is_dir():
        return []
    found: List[SaveFileInfo] = []
    for p in root.rglob("*.sav"):
        if not p.is_file():
            continue
        try:
            info, _ = parse_save_inventory(p)
            found.append(info)
        except Exception:
            continue
    found.sort(key=lambda i: i.mtime, reverse=True)
    return found


def _orig_backup_path(sav_path: Path) -> Path:
    return sav_path.with_name(sav_path.name + ".ctwzh_orig")


def save_inventory_changes(sav_path: Path, updates: Dict[str, int]) -> int:
    """
    Safely apply {item_id: new_count} edits in-place inside a .sav file.
    - Creates a non-destructive .ctwzh_orig backup on first edit.
    - Clears the first 2 'unseen/locked' flag bytes to 0 when raising an item from 0 to >0.
    - Preserves exact file size & verifies full re-parse before writing to disk.
    """
    if not updates:
        return 0

    _info, records = parse_save_inventory(sav_path)
    rec_map = {r.item_id: r for r in records}

    buf = bytearray(sav_path.read_bytes())
    orig_len = len(buf)
    changed = 0

    for item_id, raw_qty in updates.items():
        rec = rec_map.get(item_id)
        if rec is None:
            continue
        new_qty = max(0, min(99999999, int(raw_qty)))
        if new_qty == rec.count:
            continue
        struct.pack_into("<I", buf, rec.count_offset, new_qty)
        # Clear unseen/locked flags when granting an item the player didn't own yet
        if rec.count == 0 and new_qty > 0:
            buf[rec.flags_offset] = 0
            buf[rec.flags_offset + 1] = 0
        changed += 1

    if changed == 0:
        return 0

    assert len(buf) == orig_len, "存档大小异常变化，已中止写入"

    # Verify in-memory parse before overwriting
    start_off, arr_count = _find_inventory_header(bytes(buf))
    assert arr_count == len(records), "存档数组长度校验失败"

    # Non-destructive original backup
    orig_bak = _orig_backup_path(sav_path)
    if not orig_bak.is_file():
        shutil.copy2(sav_path, orig_bak)

    # Atomic-style write via temp file
    tmp = sav_path.with_name(sav_path.name + ".ctwzh_tmp")
    tmp.write_bytes(buf)
    try:
        # Re-verify written file
        parse_save_inventory(tmp)
        os.replace(tmp, sav_path)
    except Exception:
        if tmp.exists():
            tmp.unlink()
        raise

    return changed


def restore_save_backup(sav_path: Path) -> bool:
    orig_bak = _orig_backup_path(sav_path)
    if not orig_bak.is_file():
        return False
    shutil.copy2(orig_bak, sav_path)
    return True
