# -*- coding: utf-8 -*-
"""
Auto-discovery for Craft The World installations on Windows,
plus safe backup / restore / main.pak extraction utilities.
Zero third-party dependencies.
"""

from __future__ import annotations

import os
import re
import shutil
import string
import zipfile
from dataclasses import dataclass
from pathlib import Path
from typing import List, Optional

try:
    import winreg
except ImportError:  # non-Windows fallback for testing
    winreg = None


@dataclass
class GameInstall:
    path: Path
    source: str
    has_data_dir: bool
    has_main_pak: bool
    has_backup: bool
    has_extras_backup: bool
    exe_size: int = 0

    @property
    def mode_label(self) -> str:
        if self.has_data_dir and self.has_main_pak:
            return "散装data + main.pak"
        if self.has_data_dir:
            return "散装 data"
        if self.has_main_pak:
            return "打包 main.pak"
        return "未找到 data"

    @property
    def backup_label(self) -> str:
        return "已备份" if self.has_backup else "未备份"

    def display_text(self) -> str:
        mb = f"{self.exe_size / (1024 * 1024):.1f}MB" if self.exe_size else "?"
        return f"[{self.source}] {self.path}  ({self.mode_label} | {self.backup_label} | exe:{mb})"


def _is_ctw_data_dir(data_dir: Path) -> bool:
    """Confirm data/ truly belongs to Craft The World (not a generic app's data/)."""
    if not data_dir.is_dir():
        return False
    markers = ("blocks.xml", "creatures.xml", "exp.xml", "recipes.xml", "char_levels.txt")
    hits = sum(1 for m in markers if (data_dir / m).is_file())
    return hits >= 2


def inspect_install(path: Path, source: str = "手动") -> Optional[GameInstall]:
    p = path.resolve()
    if not p.is_dir():
        return None
    exe = p / "CraftWorld.exe"
    data_dir = p / "data"
    main_pak = p / "main.pak"
    valid_data = _is_ctw_data_dir(data_dir)
    valid_pak = main_pak.is_file()
    # Require CraftWorld.exe PLUS either real CTW data/ markers or main.pak
    if not exe.is_file() or (not valid_data and not valid_pak):
        return None
    return GameInstall(
        path=p,
        source=source,
        has_data_dir=valid_data,
        has_main_pak=valid_pak,
        has_backup=(p / "data_backup_orig").is_dir(),
        has_extras_backup=(p / "extras_backup_orig").is_dir(),
        exe_size=exe.stat().st_size,
    )


def _steam_roots_from_registry() -> List[Path]:
    roots: List[Path] = []
    if winreg is None:
        return roots
    candidates = [
        (winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"),
        (winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\Valve\Steam", "InstallPath"),
        (winreg.HKEY_CURRENT_USER, r"SOFTWARE\Valve\Steam", "SteamPath"),
    ]
    for hive, subkey, val_name in candidates:
        try:
            with winreg.OpenKey(hive, subkey) as k:
                val, _ = winreg.QueryValueEx(k, val_name)
                if val:
                    p = Path(str(val))
                    if p.is_dir() and p not in roots:
                        roots.append(p)
        except OSError:
            continue
    return roots


def _parse_library_folders(vdf_path: Path) -> List[Path]:
    libs: List[Path] = []
    if not vdf_path.is_file():
        return libs
    try:
        text = vdf_path.read_text(encoding="utf-8", errors="ignore")
    except OSError:
        return libs
    for m in re.finditer(r'"path"\s*"([^"]+)"', text):
        raw = m.group(1).replace("\\\\", "\\")
        p = Path(raw)
        if p.is_dir() and p not in libs:
            libs.append(p)
    return libs


def _fixed_drives() -> List[Path]:
    drives: List[Path] = []
    if os.name == "nt":
        for ch in string.ascii_uppercase:
            d = Path(f"{ch}:\\")
            if d.exists():
                drives.append(d)
    return drives


def scan_game_installs(deep_scan: bool = False) -> List[GameInstall]:
    """Find Craft The World installations via Steam registry, libraryfolders.vdf, and common paths."""
    found: List[GameInstall] = []
    seen: set[str] = set()

    def try_add(candidate: Path, source: str):
        try:
            norm = os.path.normcase(str(candidate.resolve()))
        except OSError:
            return
        if norm in seen:
            return
        inst = inspect_install(candidate, source)
        if inst is not None:
            seen.add(norm)
            found.append(inst)

    # 1. Steam registry + libraryfolders.vdf
    steam_roots = _steam_roots_from_registry()
    for d in _fixed_drives():
        for rel in ("Steam", "Program Files (x86)\\Steam", "Program Files\\Steam", "Games\\Steam"):
            p = d / rel
            if p.is_dir() and p not in steam_roots:
                steam_roots.append(p)

    all_libs: List[Path] = []
    for sr in steam_roots:
        if sr not in all_libs:
            all_libs.append(sr)
        for vdf in (sr / "steamapps" / "libraryfolders.vdf", sr / "config" / "libraryfolders.vdf"):
            for lib in _parse_library_folders(vdf):
                if lib not in all_libs:
                    all_libs.append(lib)

    for lib in all_libs:
        try_add(lib / "steamapps" / "common" / "CraftTheWorld", "Steam")
        try_add(lib / "steamapps" / "common" / "Craft The World", "Steam")

    # 2. Common standalone folders + optional bounded deep scan (depth <= 4)
    skip_names = {
        "windows", "programdata", "$recycle.bin", "system volume information",
        "recovery", "perflogs", "node_modules", ".git", ".vscode", ".idea",
        "appdata", "winsxs", "drivers", "packages", "caches", "cache",
    }
    common_names = ("CraftTheWorld", "Craft The World")
    for d in _fixed_drives():
        for name in common_names:
            try_add(d / name, "本地")
            try_add(d / "Games" / name, "本地")
        if deep_scan:
            stack: List[tuple[Path, int]] = [(d, 0)]
            while stack:
                cur, depth = stack.pop()
                if depth > 4:
                    continue
                try:
                    entries = list(cur.iterdir())
                except OSError:
                    continue
                for entry in entries:
                    if not entry.is_dir():
                        continue
                    el = entry.name.lower()
                    if el.startswith("$") or el in skip_names:
                        continue
                    if el in ("crafttheworld", "craft the world") or (entry / "CraftWorld.exe").is_file():
                        try_add(entry, "扫描")
                        continue
                    if depth < 4:
                        stack.append((entry, depth + 1))

    return found


def ensure_backups(game_dir: Path, log_cb=print) -> None:
    """Create non-destructive backups of data/, scripts/, and lang/Chinese/data/skills.xml."""
    data_dir = game_dir / "data"
    data_bak = game_dir / "data_backup_orig"
    if data_dir.is_dir() and not data_bak.is_dir():
        log_cb(f"正在创建 data 原始备份 -> {data_bak} ...")
        shutil.copytree(data_dir, data_bak)
        log_cb("data 原始备份完成。")
    elif data_bak.is_dir():
        log_cb(f"已存在原始备份，跳过覆盖：{data_bak}")

    extras_bak = game_dir / "extras_backup_orig"
    scripts_dir = game_dir / "scripts"
    if scripts_dir.is_dir() and not (extras_bak / "scripts").is_dir():
        (extras_bak / "scripts").mkdir(parents=True, exist_ok=True)
        for f in scripts_dir.glob("*.lua"):
            shutil.copy2(f, extras_bak / "scripts" / f.name)
        log_cb("已备份 scripts/*.lua。")

    skills_xml = game_dir / "lang" / "Chinese" / "data" / "skills.xml"
    skills_bak = extras_bak / "lang_Chinese_data" / "skills.xml"
    if skills_xml.is_file() and not skills_bak.is_file():
        skills_bak.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(skills_xml, skills_bak)
        log_cb("已备份 lang/Chinese/data/skills.xml。")


def unpack_main_pak(game_dir: Path, move_pak: bool = True, log_cb=print) -> bool:
    """Back up main.pak and extract data/ (or all packed files) into game_dir."""
    pak = game_dir / "main.pak"
    if not pak.is_file():
        log_cb("未找到 main.pak，无需解包。")
        return False

    bak = game_dir / "main.pak.bak"
    if not bak.is_file():
        log_cb(f"正在备份 main.pak -> {bak} ...")
        shutil.copy2(pak, bak)

    log_cb("正在解包 main.pak ...")
    with zipfile.ZipFile(pak, "r") as zf:
        zf.extractall(game_dir)

    if move_pak:
        disabled = game_dir / "main.pak.disabled"
        if disabled.exists():
            disabled.unlink()
        pak.rename(disabled)
        log_cb("已将原 main.pak 重命名为 main.pak.disabled（确保游戏优先读取散装 data/）。")

    log_cb("解包完成！")
    return True


def restore_all_backups(game_dir: Path, log_cb=print) -> bool:
    """Restore original data/, scripts/, skills.xml, and main.pak (if previously disabled)."""
    restored_any = False

    data_bak = game_dir / "data_backup_orig"
    data_dir = game_dir / "data"
    if data_bak.is_dir():
        log_cb("正在从 data_backup_orig 还原 data/ ...")
        # Copy each file back cleanly without destroying unrelated user folders
        for src in data_bak.rglob("*"):
            if src.is_file():
                rel = src.relative_to(data_bak)
                dst = data_dir / rel
                dst.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(src, dst)
        log_cb("data/ 已还原为原始状态。")
        restored_any = True
    else:
        log_cb("未找到 data_backup_orig，跳过 data 还原。")

    extras_bak = game_dir / "extras_backup_orig"
    if (extras_bak / "scripts").is_dir():
        for src in (extras_bak / "scripts").glob("*.lua"):
            shutil.copy2(src, game_dir / "scripts" / src.name)
        log_cb("scripts/*.lua 已还原。")
        restored_any = True

    skills_bak = extras_bak / "lang_Chinese_data" / "skills.xml"
    if skills_bak.is_file():
        dst = game_dir / "lang" / "Chinese" / "data" / "skills.xml"
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(skills_bak, dst)
        log_cb("lang/Chinese/data/skills.xml 已还原。")
        restored_any = True

    pak_disabled = game_dir / "main.pak.disabled"
    pak = game_dir / "main.pak"
    if pak_disabled.is_file() and not pak.is_file():
        pak_disabled.rename(pak)
        log_cb("已将 main.pak.disabled 恢复为 main.pak。")
        restored_any = True

    return restored_any
