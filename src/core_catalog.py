# -*- coding: utf-8 -*-
"""
Local Craft The World item catalog & icon loader.
Reads item definitions from data/craft_resources*.xml, official Chinese names
from lang/craft_resources*.csv, and PNG icons straight from the player's own gfx/ folder.
No copyrighted assets are bundled in this repository.
"""

from __future__ import annotations

import csv
import xml.etree.ElementTree as ET
from dataclasses import dataclass
from pathlib import Path
from typing import Dict, List, Optional

try:
    from PIL import Image, ImageTk
    HAS_PIL = True
except ImportError:
    Image = None
    ImageTk = None
    HAS_PIL = False

import tkinter as tk


CATEGORY_LABELS = [
    ("all", "全部"),
    ("res", "资源/材料"),
    ("equip", "装备/工具"),
    ("food", "食物"),
    ("block", "方块"),
    ("furniture", "家具"),
]


@dataclass
class ItemEntry:
    item_id: str
    cn_name: str
    desc: str
    category: str      # res | equip | food | block | furniture
    application: str
    item_class: str
    icon_path: Optional[Path]
    order: int


def _classify(application: str, item_class: str) -> str:
    app = application.lower()
    if app in ("mining", "money", "halfstuff"):
        return "res"
    if app == "equip" or item_class in ("weapon", "helmet", "armor", "boots", "axe", "pick", "tool"):
        return "equip"
    if app == "food":
        return "food"
    if app == "block":
        return "block"
    if app == "furniture":
        return "furniture"
    return "res"


def _load_res_locale(lang_dir: Path) -> Dict[str, str]:
    loc: Dict[str, str] = {}
    if not lang_dir.is_dir():
        return loc
    for p in sorted(lang_dir.glob("craft_resources*.csv")):
        try:
            with p.open("r", encoding="utf-8-sig", errors="replace", newline="") as f:
                reader = csv.reader(f, delimiter=";")
                header = next(reader, None)
                if not header:
                    continue
                hl = [h.strip().lower() for h in header]
                if "key" not in hl or "chinese" not in hl:
                    continue
                ki, ci = hl.index("key"), hl.index("chinese")
                for row in reader:
                    if len(row) > max(ki, ci):
                        k = row[ki].strip()
                        v = row[ci].strip()
                        if k and v:
                            loc.setdefault(k, v)
        except OSError:
            continue
    return loc


def _resolve_icon(game_dir: Path, file_attr: str) -> Optional[Path]:
    if not file_attr:
        return None
    rel = file_attr.replace("\\", "/").lstrip("/")
    cand = game_dir / rel
    if cand.is_file():
        return cand
    if not rel.lower().endswith(".png"):
        cand_png = game_dir / (rel + ".png")
        if cand_png.is_file():
            return cand_png
    return None


def load_item_catalog(game_dir: Path) -> List[ItemEntry]:
    """Load deduplicated items from data/craft_resources*.xml with Chinese names & local icons."""
    data_dir = game_dir / "data"
    if not data_dir.is_dir():
        return []

    loc = _load_res_locale(game_dir / "lang")
    seen: Dict[str, ItemEntry] = {}

    for xml_path in sorted(data_dir.glob("craft_resources*.xml")):
        try:
            root = ET.parse(xml_path).getroot()
        except ET.ParseError:
            continue
        for el in root.findall("./resource"):
            item_id = el.attrib.get("name", "").strip()
            if not item_id:
                continue
            title_raw = el.attrib.get("title", "").strip()
            desc_raw = el.attrib.get("desc", "").strip()
            tk_key = title_raw[1:] if title_raw.startswith("%") else title_raw
            dk_key = desc_raw[1:] if desc_raw.startswith("%") else desc_raw
            cn_name = loc.get(tk_key, "") or loc.get(item_id.capitalize() + "T", "") or item_id
            desc = loc.get(dk_key, "")
            app = el.attrib.get("application", "").strip()
            cls = el.attrib.get("class", "").strip()
            icon_path = _resolve_icon(game_dir, el.attrib.get("file", "").strip())
            try:
                order = int(el.attrib.get("order", "999999"))
            except ValueError:
                order = 999999

            entry = ItemEntry(
                item_id=item_id,
                cn_name=cn_name,
                desc=desc,
                category=_classify(app, cls),
                application=app,
                item_class=cls,
                icon_path=icon_path,
                order=order,
            )
            # Prefer entries that have both an icon and a localized Chinese name
            prev = seen.get(item_id)
            if prev is None or (prev.icon_path is None and icon_path is not None):
                seen[item_id] = entry

    items = list(seen.values())
    # Sort: items with icon + Chinese name first, then by game order
    items.sort(key=lambda e: (0 if (e.icon_path and e.cn_name != e.item_id) else 1, e.order, e.cn_name))
    return items


class IconCache:
    """Caches scaled Tk PhotoImage thumbnails (uses Pillow if available, pure Tk fallback otherwise)."""

    def __init__(self, size: int = 38):
        self.size = size
        self._cache: Dict[str, Optional[tk.PhotoImage]] = {}

    def get(self, icon_path: Optional[Path]) -> Optional[tk.PhotoImage]:
        if icon_path is None:
            return None
        key = str(icon_path)
        if key in self._cache:
            return self._cache[key]
        img_obj = None
        try:
            if HAS_PIL and Image is not None and ImageTk is not None:
                im = Image.open(icon_path).convert("RGBA")
                im.thumbnail((self.size, self.size), Image.Resampling.LANCZOS)
                canvas = Image.new("RGBA", (self.size, self.size), (0, 0, 0, 0))
                ox = (self.size - im.width) // 2
                oy = (self.size - im.height) // 2
                canvas.paste(im, (ox, oy), im)
                img_obj = ImageTk.PhotoImage(canvas)
            else:
                raw = tk.PhotoImage(file=str(icon_path))
                w, h = raw.width(), raw.height()
                if max(w, h) > self.size:
                    factor = max(1, (max(w, h) + self.size - 1) // self.size)
                    raw = raw.subsample(factor, factor)
                img_obj = raw
        except Exception:
            img_obj = None
        self._cache[key] = img_obj
        return img_obj

    def clear(self):
        self._cache.clear()
