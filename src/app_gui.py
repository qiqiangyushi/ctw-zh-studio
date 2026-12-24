# -*- coding: utf-8 -*-
"""
Craft The World Chinese Comment & Visual Mod Studio (CTW-ZH-Studio)
Zero third-party dependencies (standard library Tkinter).
"""

from __future__ import annotations

import os
import sys
import threading
import tkinter as tk
from pathlib import Path
from tkinter import filedialog, messagebox, scrolledtext, ttk
from typing import Dict, List, Optional

# Ensure sibling imports work when run as script or PyInstaller bundle
_SRC_DIR = Path(__file__).resolve().parent
if str(_SRC_DIR) not in sys.path:
    sys.path.insert(0, str(_SRC_DIR))

from core_annotator import copy_docs_to_game, run_annotation_pipeline
from core_catalog import (
    CATEGORY_LABELS,
    IconCache,
    ItemEntry,
    load_item_catalog,
)
from core_save import (
    DwarfRecord,
    SaveFileInfo,
    SaveItemRecord,
    default_saves_root,
    parse_save_dwarves,
    parse_save_inventory,
    restore_save_backup,
    save_inventory_changes,
    scan_save_files,
)
from core_scanner import (
    GameInstall,
    inspect_install,
    restore_all_backups,
    scan_game_installs,
    unpack_main_pak,
)
from core_tweaker import (
    DIFF_LABELS,
    EXP_ITEMS,
    FAST_LEVELS_2_15,
    SKILL_LABELS,
    WORKER_PARAMS,
    WORLD_QUICK_PARAMS,
    apply_batch_multipliers,
    format_resource_list,
    parse_resource_list,
    read_difficulty,
    read_exp,
    read_first_quest_award,
    read_levels,
    read_skills,
    read_starting_items,
    read_worker,
    read_world_quick,
    save_difficulty,
    save_exp,
    save_first_quest_award,
    save_levels,
    save_skills,
    save_starting_items,
    save_worker,
    save_world_quick,
)

APP_TITLE = "《打造世界》中文注释与可视化修改器 v1.3.0"


class ScrollableFrame(ttk.Frame):
    def __init__(self, parent, bg: Optional[str] = None, **kwargs):
        super().__init__(parent, **kwargs)
        canvas_kw = {"highlightthickness": 0, "borderwidth": 0}
        if bg:
            canvas_kw["bg"] = bg
        self.canvas = tk.Canvas(self, **canvas_kw)
        vbar = ttk.Scrollbar(self, orient="vertical", command=self.canvas.yview)
        if bg:
            self.inner = tk.Frame(self.canvas, bg=bg)
        else:
            self.inner = ttk.Frame(self.canvas)
        self.inner.bind(
            "<Configure>", lambda _e: self.canvas.configure(scrollregion=self.canvas.bbox("all"))
        )
        canvas_window = self.canvas.create_window((0, 0), window=self.inner, anchor="nw")
        self.canvas.bind(
            "<Configure>", lambda e: self.canvas.itemconfigure(canvas_window, width=e.width)
        )
        self.canvas.configure(yscrollcommand=vbar.set)
        self.canvas.pack(side="left", fill="both", expand=True)
        vbar.pack(side="right", fill="y")

    def scroll_units(self, units: int):
        self.canvas.yview_scroll(units, "units")

    def scroll_to_top(self):
        self.canvas.yview_moveto(0.0)


class _ToolTip:
    def __init__(self, widget, text: str):
        self.widget = widget
        self.text = text
        self.tip: Optional[tk.Toplevel] = None
        widget.bind("<Enter>", self._show, add="+")
        widget.bind("<Leave>", self._hide, add="+")

    def _show(self, _e=None):
        if self.tip or not self.text:
            return
        x = self.widget.winfo_rootx() + 24
        y = self.widget.winfo_rooty() + self.widget.winfo_height() + 4
        self.tip = tk.Toplevel(self.widget)
        self.tip.wm_overrideredirect(True)
        self.tip.wm_geometry(f"+{x}+{y}")
        lbl = tk.Label(
            self.tip, text=self.text, justify="left", wraplength=280,
            background="#1f2937", foreground="#f9fafb",
            relief="solid", borderwidth=1, padx=8, pady=5,
            font=("Microsoft YaHei UI", 8),
        )
        lbl.pack()

    def _hide(self, _e=None):
        if self.tip:
            self.tip.destroy()
            self.tip = None


class CTWStudioApp(tk.Tk):
    def __init__(self):
        super().__init__()
        self.title(APP_TITLE)
        self.geometry("1160x760")
        self.minsize(980, 660)

        self.installs: List[GameInstall] = []
        self.current_dir: Optional[Path] = None
        self.status_var = tk.StringVar(value="正在扫描本机《打造世界》安装目录…")
        self.install_var = tk.StringVar()

        # Visual item backpack state
        self.catalog: List[ItemEntry] = []
        self.catalog_map: Dict[str, ItemEntry] = {}
        self.filtered_catalog: List[ItemEntry] = []
        self.icon_cache_grid = IconCache(size=36)
        self.icon_cache_small = IconCache(size=24)
        self.bp_cat_var = tk.StringVar(value="all")
        self.bp_search_var = tk.StringVar(value="")
        self.bp_target_var = tk.StringVar(value="quest")  # quest | start
        self.bp_qty_var = tk.StringVar(value="1")
        self.bp_page = 0
        self.bp_page_size = 32  # 4 cols x 8 rows
        self.bp_selected_id: Optional[str] = None
        self.start_items_state: List[tuple[str, int]] = []
        self.quest_items_state: List[tuple[str, int]] = []
        self._grid_img_refs: list = []
        self._list_img_refs_map: Dict[str, list] = {"quest": [], "start": []}

        # Save inventory editor state
        self.save_infos: List[SaveFileInfo] = []
        self.current_sav_path: Optional[Path] = None
        self.sav_records: Dict[str, SaveItemRecord] = {}
        self.sav_order: List[str] = []
        self.sav_pending: Dict[str, int] = {}
        self.sav_filtered: List[str] = []
        self.sav_combo_var = tk.StringVar()
        self.sav_only_owned = tk.BooleanVar(value=True)
        self.sav_search_var = tk.StringVar(value="")
        self.sav_cat_var = tk.StringVar(value="all")
        self.sav_page = 0
        self.sav_page_size = 48  # 6 cols x 8 rows
        self.sav_selected_id: Optional[str] = None
        self.sav_qty_var = tk.StringVar(value="0")
        self._sav_img_refs: list = []

        # Dwarf equipment viewer state
        self.dwarves: List[DwarfRecord] = []
        self.selected_dwarf_idx: int = 0
        self.dwarf_info_var = tk.StringVar(value="请先选择存档")
        self._dwarf_img_refs: list = []

        self._setup_style()
        self._build_top_bar()
        self._build_tabs()
        self._build_status_bar()

        # Smart global mouse-wheel routing: scroll whichever ScrollableFrame is under cursor
        self.bind_all("<MouseWheel>", self._on_global_mousewheel, add="+")

        # Run initial auto-scan shortly after UI renders
        self.after(150, lambda: self.rescan(deep=False))

    def _on_global_mousewheel(self, event):
        w = self.winfo_containing(event.x_root, event.y_root)
        while w is not None:
            if isinstance(w, ScrollableFrame):
                delta = int(-1 * (event.delta / 120))
                if delta == 0:
                    delta = -1 if event.delta > 0 else 1
                w.scroll_units(delta)
                return "break"
            if isinstance(w, (ttk.Treeview, tk.Text, scrolledtext.ScrolledText)):
                return
            w = getattr(w, "master", None)

    def _setup_style(self):
        style = ttk.Style(self)
        for theme in ("vista", "clam", "default"):
            if theme in style.theme_names():
                style.theme_use(theme)
                break
        default_font = ("Microsoft YaHei UI", 9)
        self.option_add("*Font", default_font)
        style.configure("Header.TLabel", font=("Microsoft YaHei UI", 12, "bold"))
        style.configure("Section.TLabelframe.Label", font=("Microsoft YaHei UI", 9, "bold"))
        style.configure("Accent.TButton", padding=(10, 5))

    def _build_top_bar(self):
        bar = ttk.Frame(self, padding=(12, 10, 12, 6))
        bar.pack(fill="x")

        ttk.Label(bar, text="游戏目录：", font=("Microsoft YaHei UI", 9, "bold")).pack(side="left")
        self.install_combo = ttk.Combobox(
            bar, textvariable=self.install_var, state="readonly", width=62
        )
        self.install_combo.pack(side="left", fill="x", expand=True, padx=(4, 8))
        self.install_combo.bind("<<ComboboxSelected>>", self._on_select_install)

        ttk.Button(bar, text="重新扫描", command=lambda: self.rescan(deep=True)).pack(side="left", padx=2)
        ttk.Button(bar, text="手动选择…", command=self._browse_dir).pack(side="left", padx=2)
        ttk.Button(bar, text="打开目录", command=self._open_game_dir).pack(side="left", padx=2)

        sep = ttk.Separator(self, orient="horizontal")
        sep.pack(fill="x")

    def _build_tabs(self):
        self.nb = ttk.Notebook(self, padding=8)
        self.nb.pack(fill="both", expand=True)

        self._build_tab_comments()
        self._build_tab_exp()
        self._build_tab_worker_skills()
        self._build_tab_multipliers()
        self._build_tab_world_rewards()
        self._build_tab_save_editor()
        self._build_tab_dwarves()

    def _build_status_bar(self):
        bar = ttk.Frame(self, padding=(12, 4, 12, 8))
        bar.pack(fill="x")
        ttk.Label(bar, textvariable=self.status_var).pack(side="left")
        ttk.Label(
            bar,
            text="提示：所有修改前自动创建 data_backup_orig 备份，随时可一键还原",
            foreground="#666666",
        ).pack(side="right")

    # ------------------------------------------------------------------
    # Tab 1: Comments & Backup
    # ------------------------------------------------------------------

    def _build_tab_comments(self):
        tab = ttk.Frame(self.nb, padding=12)
        self.nb.add(tab, text="  中文注释与备份  ")

        info = ttk.LabelFrame(tab, text="当前游戏状态与操作", style="Section.TLabelframe", padding=10)
        info.pack(fill="x", pady=(0, 8))

        self.info_label = ttk.Label(info, text="请选择或扫描一个《打造世界》游戏目录。")
        self.info_label.pack(anchor="w", pady=(0, 8))

        btns = ttk.Frame(info)
        btns.pack(fill="x")
        ttk.Button(
            btns, text="① 一键添加中文注释 + 汉化俄文", style="Accent.TButton",
            command=self._action_annotate,
        ).pack(side="left", padx=(0, 8))
        ttk.Button(
            btns, text="解包 main.pak（仅打包版）", style="Accent.TButton",
            command=self._action_unpack,
        ).pack(side="left", padx=(0, 8))
        ttk.Button(
            btns, text="写入 MD 参数说明", style="Accent.TButton",
            command=self._action_copy_docs,
        ).pack(side="left", padx=(0, 8))
        ttk.Button(
            btns, text="一键还原原版", style="Accent.TButton",
            command=self._action_restore,
        ).pack(side="right")

        log_box = ttk.LabelFrame(tab, text="执行日志与校验结果", style="Section.TLabelframe", padding=6)
        log_box.pack(fill="both", expand=True)
        self.log_text = scrolledtext.ScrolledText(log_box, height=18, wrap="word", state="disabled")
        self.log_text.pack(fill="both", expand=True)

    # ------------------------------------------------------------------
    # Tab 2: Experience & Levels
    # ------------------------------------------------------------------

    def _build_tab_exp(self):
        tab = ttk.Frame(self.nb, padding=10)
        self.nb.add(tab, text="  经验与等级  ")

        left = ttk.LabelFrame(tab, text="行为经验 (data/exp.xml)", style="Section.TLabelframe", padding=10)
        left.pack(side="left", fill="both", expand=True, padx=(0, 6))

        ttk.Label(left, text="行为").grid(row=0, column=0, sticky="w", padx=4, pady=3)
        ttk.Label(left, text="首次经验 (first)").grid(row=0, column=1, padx=4, pady=3)
        ttk.Label(left, text="重复经验 (value)").grid(row=0, column=2, padx=4, pady=3)

        self.exp_vars: Dict[str, tuple[tk.StringVar, tk.StringVar]] = {}
        for idx, (cmd, label) in enumerate(EXP_ITEMS, start=1):
            ttk.Label(left, text=f"{label} ({cmd})").grid(row=idx, column=0, sticky="w", padx=4, pady=4)
            v1, v2 = tk.StringVar(), tk.StringVar()
            ttk.Entry(left, textvariable=v1, width=10).grid(row=idx, column=1, padx=4, pady=4)
            ttk.Entry(left, textvariable=v2, width=10).grid(row=idx, column=2, padx=4, pady=4)
            self.exp_vars[cmd] = (v1, v2)

        qrow = ttk.Frame(left)
        qrow.grid(row=len(EXP_ITEMS) + 1, column=0, columnspan=3, sticky="w", pady=(12, 6))
        ttk.Label(qrow, text="一键乘倍：").pack(side="left")
        for m in (2, 5, 10):
            ttk.Button(qrow, text=f"×{m}", width=5, command=lambda mul=m: self._scale_exp_ui(mul)).pack(side="left", padx=2)
        ttk.Button(left, text="保存 exp.xml 经验修改", style="Accent.TButton", command=self._save_exp).grid(
            row=len(EXP_ITEMS) + 2, column=0, columnspan=3, sticky="ew", pady=(8, 0)
        )

        right = ttk.LabelFrame(tab, text="升级所需经验表 (data/char_levels.txt)", style="Section.TLabelframe", padding=10)
        right.pack(side="left", fill="both", expand=True, padx=(6, 0))

        self.lv_tree = ttk.Treeview(right, columns=("lv", "exp", "coef"), show="headings", height=16)
        self.lv_tree.heading("lv", text="等级")
        self.lv_tree.heading("exp", text="所需经验")
        self.lv_tree.heading("coef", text="系数")
        self.lv_tree.column("lv", width=55, anchor="center")
        self.lv_tree.column("exp", width=130, anchor="e")
        self.lv_tree.column("coef", width=65, anchor="center")
        lv_scroll = ttk.Scrollbar(right, orient="vertical", command=self.lv_tree.yview)
        self.lv_tree.configure(yscrollcommand=lv_scroll.set)
        self.lv_tree.pack(side="left", fill="both", expand=True)
        lv_scroll.pack(side="left", fill="y")
        self.lv_tree.bind("<<TreeviewSelect>>", self._on_select_level)

        ctrl = ttk.Frame(right, padding=(8, 0, 0, 0))
        ctrl.pack(side="left", fill="y")
        ttk.Label(ctrl, text="选中等级：").pack(anchor="w")
        self.lv_sel_var = tk.StringVar(value="-")
        ttk.Label(ctrl, textvariable=self.lv_sel_var, font=("Microsoft YaHei UI", 10, "bold")).pack(anchor="w", pady=(0, 8))
        ttk.Label(ctrl, text="所需经验：").pack(anchor="w")
        self.lv_exp_var = tk.StringVar()
        ttk.Entry(ctrl, textvariable=self.lv_exp_var, width=14).pack(anchor="w", pady=(0, 8))
        ttk.Button(ctrl, text="更新选中行", width=14, command=self._update_selected_level).pack(pady=3)
        ttk.Separator(ctrl, orient="horizontal").pack(fill="x", pady=10)
        ttk.Button(ctrl, text="2~15级平缓预设", width=14, command=self._preset_fast_levels).pack(pady=3)
        ttk.Button(ctrl, text="保存经验曲线", width=14, style="Accent.TButton", command=self._save_levels).pack(pady=(12, 3))

        self.levels_cache: List[tuple[int, str, str]] = []

    # ------------------------------------------------------------------
    # Tab 3: Worker & Skills
    # ------------------------------------------------------------------

    def _build_tab_worker_skills(self):
        tab = ttk.Frame(self.nb, padding=10)
        self.nb.add(tab, text="  矮人与技能  ")

        left = ttk.LabelFrame(tab, text="矮人基础属性 (creatures.xml → worker)", style="Section.TLabelframe", padding=10)
        left.pack(side="left", fill="both", expand=True, padx=(0, 6))

        self.worker_vars: Dict[str, tk.StringVar] = {}
        for idx, (key, label) in enumerate(WORKER_PARAMS):
            ttk.Label(left, text=f"{label} ({key})").grid(row=idx, column=0, sticky="w", padx=4, pady=5)
            v = tk.StringVar()
            ttk.Entry(left, textvariable=v, width=14).grid(row=idx, column=1, padx=4, pady=5)
            self.worker_vars[key] = v

        ttk.Label(
            left,
            text="注意：行走/爬墙/爬梯速度切勿改太大，建议≤原版2倍，\n否则矮人容易卡梯子、撞墙鬼畜。",
            foreground="#b45309",
        ).grid(row=len(WORKER_PARAMS), column=0, columnspan=2, sticky="w", padx=4, pady=(10, 6))

        ttk.Button(left, text="保存矮人属性", style="Accent.TButton", command=self._save_worker).grid(
            row=len(WORKER_PARAMS) + 1, column=0, columnspan=2, sticky="ew", pady=(6, 0)
        )

        right = ttk.LabelFrame(tab, text="矮人技能加成倍率 (lang/Chinese/data/skills.xml)", style="Section.TLabelframe", padding=10)
        right.pack(side="left", fill="both", expand=True, padx=(6, 0))

        self.skill_vars: Dict[str, tk.StringVar] = {}
        for idx, (key, label) in enumerate(SKILL_LABELS.items()):
            r, c = divmod(idx, 2)
            ttk.Label(right, text=f"{label} ({key})").grid(row=r, column=c * 2, sticky="w", padx=4, pady=5)
            v = tk.StringVar()
            ttk.Entry(right, textvariable=v, width=8).grid(row=r, column=c * 2 + 1, padx=(2, 12), pady=5)
            self.skill_vars[key] = v

        ttk.Button(right, text="保存技能倍率", style="Accent.TButton", command=self._save_skills).grid(
            row=8, column=0, columnspan=4, sticky="ew", pady=(14, 0)
        )

    # ------------------------------------------------------------------
    # Tab 4: Batch Multipliers & Difficulty
    # ------------------------------------------------------------------

    def _build_tab_multipliers(self):
        tab = ttk.Frame(self.nb, padding=12)
        self.nb.add(tab, text="  采集/掉落/合成/难度  ")

        mul_box = ttk.LabelFrame(
            tab,
            text="全局一键倍率（每次均基于原备份重算，绝不会叠加滚雪球，且保留中文注释）",
            style="Section.TLabelframe",
            padding=12,
        )
        mul_box.pack(fill="x", pady=(0, 12))

        self.mul_extract = tk.StringVar(value="1")
        self.mul_bdrop = tk.StringVar(value="1")
        self.mul_cdrop = tk.StringVar(value="1")
        self.mul_recipe = tk.StringVar(value="1")

        rows = [
            ("挖掘速度倍率（blocks*.xml 的 extract 除以倍率）", self.mul_extract, "1=原版，2=快2倍，5=秒挖"),
            ("挖方块/矿石掉落倍率（blocks*.xml 的 resource）", self.mul_bdrop, "1=原版，2=双倍掉落，5=五倍"),
            ("打怪/小动物掉落倍率（creatures*.xml 的 resources）", self.mul_cdrop, "1=原版，2=双倍掉落，5=五倍"),
            ("合成产出倍率（recipes*.xml 的 produce）", self.mul_recipe, "1=原版，2=一次出双份"),
        ]
        for idx, (lbl, var, hint) in enumerate(rows):
            ttk.Label(mul_box, text=lbl).grid(row=idx, column=0, sticky="w", padx=6, pady=6)
            ttk.Entry(mul_box, textvariable=var, width=10).grid(row=idx, column=1, padx=6, pady=6)
            ttk.Label(mul_box, text=hint, foreground="#666666").grid(row=idx, column=2, sticky="w", padx=6, pady=6)

        ttk.Button(
            mul_box, text="应用以上倍率到主文件 + 全部 DLC 分文件", style="Accent.TButton",
            command=self._apply_multipliers,
        ).grid(row=len(rows), column=0, columnspan=3, sticky="ew", pady=(10, 0))

        diff_box = ttk.LabelFrame(tab, text="难度倍率表 (data/difficulty.csv)", style="Section.TLabelframe", padding=12)
        diff_box.pack(fill="x")
        ttk.Label(diff_box, text="难度档位").grid(row=0, column=0, padx=6, pady=3)
        ttk.Label(diff_box, text="怪物伤害倍率 (damage)").grid(row=0, column=1, padx=6, pady=3)
        ttk.Label(diff_box, text="怪物生命倍率 (healt)").grid(row=0, column=2, padx=6, pady=3)

        self.diff_vars: List[tuple[tk.StringVar, tk.StringVar]] = []
        for idx, name in enumerate(DIFF_LABELS, start=1):
            ttk.Label(diff_box, text=name).grid(row=idx, column=0, sticky="w", padx=6, pady=4)
            dv, hv = tk.StringVar(), tk.StringVar()
            ttk.Entry(diff_box, textvariable=dv, width=12).grid(row=idx, column=1, padx=6, pady=4)
            ttk.Entry(diff_box, textvariable=hv, width=12).grid(row=idx, column=2, padx=6, pady=4)
            self.diff_vars.append((dv, hv))

        ttk.Button(diff_box, text="保存难度倍率", style="Accent.TButton", command=self._save_difficulty).grid(
            row=len(DIFF_LABELS) + 1, column=0, columnspan=3, sticky="ew", pady=(10, 0)
        )

    # ------------------------------------------------------------------
    # Tab 5: Visual Backpack + Starting Items / Quest Award / World Params
    # ------------------------------------------------------------------

    def _build_tab_world_rewards(self):
        tab = ttk.Frame(self.nb, padding=8)
        self.nb.add(tab, text="  背包与奖励/世界参数  ")

        paned = ttk.Panedwindow(tab, orient="horizontal")
        paned.pack(fill="both", expand=True)

        # ---- Left pane: Starting Items + Quest Award + World Params ----
        left_sf = ScrollableFrame(paned)
        paned.add(left_sf, weight=5)
        body = ttk.Frame(left_sf.inner, padding=(4, 4, 8, 8))
        body.pack(fill="both", expand=True)

        # 1. Starting equipment (new game)
        m_box = ttk.LabelFrame(
            body,
            text="开局自带道具（仅对新开档生效）— 点右侧背包可直接添加",
            style="Section.TLabelframe",
            padding=8,
        )
        m_box.pack(fill="x", pady=(0, 8))
        m_top = ttk.Frame(m_box)
        m_top.pack(fill="x", pady=(0, 4))
        ttk.Button(m_top, text="+ 快速添加9999金币", command=self._quick_add_gold).pack(side="left")
        ttk.Button(m_top, text="清空列表", command=lambda: self._clear_item_list("start")).pack(side="left", padx=6)
        ttk.Button(m_top, text="保存开局道具", style="Accent.TButton", command=self._save_starting_items).pack(side="right")
        self.start_list_frame = ttk.Frame(m_box)
        self.start_list_frame.pack(fill="x")

        # 2. First quest award (works on old saves too!)
        q_box = ttk.LabelFrame(
            body,
            text="首个任务奖励（砍一棵树，旧存档也能生效）— 点右侧背包可直接添加",
            style="Section.TLabelframe",
            padding=8,
        )
        q_box.pack(fill="x", pady=(0, 8))
        q_row1 = ttk.Frame(q_box)
        q_row1.pack(fill="x", pady=(0, 4))
        self.qa_enabled = tk.BooleanVar(value=False)
        self.qa_exp = tk.StringVar(value="99999")
        ttk.Checkbutton(q_row1, text="启用砍树任务奖励", variable=self.qa_enabled).pack(side="left")
        ttk.Button(q_row1, text="保存任务奖励", style="Accent.TButton", command=self._save_quest_award).pack(side="right")
        q_row2 = ttk.Frame(q_box)
        q_row2.pack(fill="x", pady=(0, 6))
        ttk.Label(q_row2, text="奖励经验：").pack(side="left")
        ttk.Entry(q_row2, textvariable=self.qa_exp, width=12).pack(side="left", padx=(0, 8))
        ttk.Button(q_row2, text="清空物品", command=lambda: self._clear_item_list("quest")).pack(side="left")
        self.quest_list_frame = ttk.Frame(q_box)
        self.quest_list_frame.pack(fill="x")

        # 3. World quick params
        w_box = ttk.LabelFrame(body, text="常用世界参数 (data/world.xml)", style="Section.TLabelframe", padding=8)
        w_box.pack(fill="x")
        self.world_vars: Dict[str, tk.StringVar] = {}
        for idx, (key, label) in enumerate(WORLD_QUICK_PARAMS):
            r, c = divmod(idx, 2)
            ttk.Label(w_box, text=label).grid(row=r, column=c * 2, sticky="w", padx=4, pady=4)
            v = tk.StringVar()
            ttk.Entry(w_box, textvariable=v, width=10).grid(row=r, column=c * 2 + 1, padx=(2, 14), pady=4)
            self.world_vars[key] = v
        ttk.Button(w_box, text="保存世界参数", style="Accent.TButton", command=self._save_world).grid(
            row=(len(WORLD_QUICK_PARAMS) + 1) // 2, column=0, columnspan=4, sticky="ew", pady=(8, 0)
        )

        # ---- Right pane: Game-like Visual Backpack Grid ----
        bp_box = ttk.LabelFrame(
            paned,
            text="游戏物品背包（双击图标直接添加，无需记英文ID）",
            style="Section.TLabelframe",
            padding=8,
        )
        paned.add(bp_box, weight=4)

        # Target selector
        tgt_row = ttk.Frame(bp_box)
        tgt_row.pack(fill="x", pady=(0, 6))
        ttk.Label(tgt_row, text="添加到：", font=("Microsoft YaHei UI", 9, "bold")).pack(side="left")
        ttk.Radiobutton(tgt_row, text="砍树任务奖励", variable=self.bp_target_var, value="quest").pack(side="left", padx=4)
        ttk.Radiobutton(tgt_row, text="开局自带道具", variable=self.bp_target_var, value="start").pack(side="left", padx=4)

        # Search row
        s_row = ttk.Frame(bp_box)
        s_row.pack(fill="x", pady=(0, 6))
        ttk.Label(s_row, text="搜索：").pack(side="left")
        s_entry = ttk.Entry(s_row, textvariable=self.bp_search_var)
        s_entry.pack(side="left", fill="x", expand=True, padx=(2, 6))
        self.bp_search_var.trace_add("write", lambda *_: self._filter_catalog(reset_page=True))
        ttk.Button(s_row, text="清空", width=5, command=lambda: self.bp_search_var.set("")).pack(side="left")

        # Category tabs row
        c_row = ttk.Frame(bp_box)
        c_row.pack(fill="x", pady=(0, 6))
        self._cat_btns: Dict[str, ttk.Button] = {}
        for cid, clbl in CATEGORY_LABELS:
            btn = ttk.Button(c_row, text=clbl, command=lambda c=cid: self._set_bp_category(c))
            btn.pack(side="left", padx=1, expand=True, fill="x")
            self._cat_btns[cid] = btn

        # Pack bottom controls FIRST so they stay pinned and never get pushed off-screen
        sel_row = ttk.Frame(bp_box)
        sel_row.pack(side="bottom", fill="x", pady=(4, 0))
        self.bp_sel_lbl = ttk.Label(sel_row, text="点击选中，双击添加", foreground="#444444")
        self.bp_sel_lbl.pack(side="left", fill="x", expand=True)
        ttk.Label(sel_row, text="数量:").pack(side="left", padx=(4, 2))
        ttk.Entry(sel_row, textvariable=self.bp_qty_var, width=5).pack(side="left", padx=(0, 4))
        for q in (1, 10, 99):
            ttk.Button(sel_row, text=str(q), width=3, command=lambda n=q: self.bp_qty_var.set(str(n))).pack(side="left", padx=1)
        ttk.Button(sel_row, text="添加", style="Accent.TButton", command=self._add_selected_bp_item).pack(side="left", padx=(6, 0))

        p_row = ttk.Frame(bp_box)
        p_row.pack(side="bottom", fill="x", pady=(6, 2))
        ttk.Button(p_row, text="◀ 上一页", width=9, command=lambda: self._turn_bp_page(-1)).pack(side="left")
        self.bp_page_lbl = ttk.Label(p_row, text="0 / 0")
        self.bp_page_lbl.pack(side="left", expand=True)
        ttk.Button(p_row, text="下一页 ▶", width=9, command=lambda: self._turn_bp_page(1)).pack(side="right")

        # Scrollable Icon Grid container (dark game-backpack aesthetic)
        self.bp_grid_sf = ScrollableFrame(bp_box, bg="#262930")
        self.bp_grid_sf.pack(fill="both", expand=True)
        self.bp_grid_wrap = tk.Frame(self.bp_grid_sf.inner, bg="#262930", padx=4, pady=4)
        self.bp_grid_wrap.pack(fill="both", expand=True)

    # ------------------------------------------------------------------
    # Tab 6: Save Inventory Viewer & Direct Editor (.sav)
    # ------------------------------------------------------------------

    def _build_tab_save_editor(self):
        tab = ttk.Frame(self.nb, padding=8)
        self.nb.add(tab, text="  存档背包直改  ")

        # Top save selector row
        top = ttk.Frame(tab)
        top.pack(fill="x", pady=(0, 6))
        ttk.Label(top, text="选择存档：", font=("Microsoft YaHei UI", 9, "bold")).pack(side="left")
        self.sav_combo = ttk.Combobox(top, textvariable=self.sav_combo_var, state="readonly", width=58)
        self.sav_combo.pack(side="left", fill="x", expand=True, padx=(4, 8))
        self.sav_combo.bind("<<ComboboxSelected>>", self._on_select_save)
        ttk.Button(top, text="刷新存档", command=self._refresh_saves).pack(side="left", padx=2)
        ttk.Button(top, text="打开存档目录", command=self._open_saves_dir).pack(side="left", padx=2)
        ttk.Button(top, text="还原此存档", command=self._restore_current_save).pack(side="left", padx=2)

        # Filter row
        frow = ttk.Frame(tab)
        frow.pack(fill="x", pady=(0, 6))
        ttk.Checkbutton(
            frow, text="仅显示当前有库存 (>0)", variable=self.sav_only_owned,
            command=lambda: self._filter_save_items(reset_page=True),
        ).pack(side="left", padx=(0, 10))
        ttk.Label(frow, text="搜索：").pack(side="left")
        se = ttk.Entry(frow, textvariable=self.sav_search_var, width=22)
        se.pack(side="left", padx=(2, 4))
        self.sav_search_var.trace_add("write", lambda *_: self._filter_save_items(reset_page=True))
        ttk.Button(frow, text="清空", width=5, command=lambda: self.sav_search_var.set("")).pack(side="left", padx=(0, 10))

        for cid, clbl in CATEGORY_LABELS:
            ttk.Button(frow, text=clbl, command=lambda c=cid: self._set_sav_category(c)).pack(side="left", padx=1)

        # Pinned bottom editor bar (packed BEFORE scrollable grid so always visible!)
        edit_bar = ttk.LabelFrame(tab, text="选中物品修改（改完务必点右侧「保存修改到存档」；建议先退出游戏或保存后重读档）", style="Section.TLabelframe", padding=8)
        edit_bar.pack(side="bottom", fill="x", pady=(6, 0))
        self.sav_sel_lbl = ttk.Label(edit_bar, text="点击上方任意物品图标修改数量", width=30, anchor="w")
        self.sav_sel_lbl.pack(side="left", padx=(0, 8))
        ttk.Button(edit_bar, text="-1", width=3, command=lambda: self._bump_sav_qty(-1)).pack(side="left", padx=1)
        ttk.Entry(edit_bar, textvariable=self.sav_qty_var, width=9, justify="center").pack(side="left", padx=2)
        ttk.Button(edit_bar, text="+1", width=3, command=lambda: self._bump_sav_qty(1)).pack(side="left", padx=1)
        for q in (0, 50, 99, 999, 9999):
            ttk.Button(edit_bar, text=str(q), width=5, command=lambda n=q: self._set_sav_quick_qty(n)).pack(side="left", padx=1)
        ttk.Button(edit_bar, text="暂存", width=5, command=self._stage_sav_qty).pack(side="left", padx=(6, 8))
        self.sav_pending_lbl = ttk.Label(edit_bar, text="待保存: 0", foreground="#b45309")
        self.sav_pending_lbl.pack(side="left", padx=(0, 8))
        ttk.Button(edit_bar, text="保存修改到存档", style="Accent.TButton", command=self._commit_save_edits).pack(side="right")

        # Pinned pagination bar
        p_row = ttk.Frame(tab)
        p_row.pack(side="bottom", fill="x", pady=(4, 0))
        ttk.Button(p_row, text="◀ 上一页", width=9, command=lambda: self._turn_sav_page(-1)).pack(side="left")
        self.sav_page_lbl = ttk.Label(p_row, text="0 / 0")
        self.sav_page_lbl.pack(side="left", expand=True)
        ttk.Button(p_row, text="下一页 ▶", width=9, command=lambda: self._turn_sav_page(1)).pack(side="right")

        # Scrollable dark backpack grid
        self.sav_grid_sf = ScrollableFrame(tab, bg="#262930")
        self.sav_grid_sf.pack(fill="both", expand=True)
        self.sav_grid_wrap = tk.Frame(self.sav_grid_sf.inner, bg="#262930", padx=6, pady=6)
        self.sav_grid_wrap.pack(fill="both", expand=True)

        # Initial load of saves list
        self.after(250, self._refresh_saves)

    # ------------------------------------------------------------------
    # Tab 7: Dwarf Equipment Paper-Doll Viewer (read-only, zero risk)
    # ------------------------------------------------------------------

    def _build_tab_dwarves(self):
        tab = ttk.Frame(self.nb, padding=8)
        self.nb.add(tab, text="  矮人装备面板  ")

        top = ttk.Frame(tab)
        top.pack(fill="x", pady=(0, 6))
        ttk.Label(top, textvariable=self.dwarf_info_var, font=("Microsoft YaHei UI", 9, "bold")).pack(side="left")
        ttk.Button(top, text="刷新当前存档矮人", command=self._reload_dwarves).pack(side="right")

        main = ttk.Panedwindow(tab, orient="horizontal")
        main.pack(fill="both", expand=True)

        # Left: dwarf list switcher
        left = ttk.LabelFrame(main, text="存档矮人列表（点击切换）", style="Section.TLabelframe", padding=6)
        main.add(left, weight=2)
        self.dwarf_listbox = tk.Listbox(left, activestyle="none", font=("Microsoft YaHei UI", 9), selectmode="single")
        dsb = ttk.Scrollbar(left, orient="vertical", command=self.dwarf_listbox.yview)
        self.dwarf_listbox.configure(yscrollcommand=dsb.set)
        self.dwarf_listbox.pack(side="left", fill="both", expand=True)
        dsb.pack(side="right", fill="y")
        self.dwarf_listbox.bind("<<ListboxSelect>>", self._on_select_dwarf)

        # Right: game-like paper-doll view
        right = ttk.LabelFrame(main, text="矮人装备与状态（纯只读检视 · 零存档风险）", style="Section.TLabelframe", padding=10)
        main.add(right, weight=5)
        self.dwarf_panel = tk.Frame(right, bg="#262930", padx=14, pady=12)
        self.dwarf_panel.pack(fill="both", expand=True)

        note = ttk.Label(
            tab,
            text="说明：玩家可控制矮人仅 2 种（男 worker / 女 worker_female），职业差异来自学习的 14 种技能与穿戴装备；"
                 "如需给矮人换神装，去「存档背包直改」给仓库加上装备，进游戏即可直接穿戴。",
            foreground="#666666",
        )
        note.pack(anchor="w", pady=(6, 0))

    # ------------------------------------------------------------------
    # Logging & threading helpers
    # ------------------------------------------------------------------

    def log(self, msg: str):
        def _append():
            self.log_text.configure(state="normal")
            self.log_text.insert("end", msg + "\n")
            self.log_text.see("end")
            self.log_text.configure(state="disabled")
        self.after(0, _append)

    def _run_bg(self, fn, done_cb=None):
        def worker():
            try:
                res = fn()
                if done_cb:
                    self.after(0, lambda: done_cb(res, None))
            except Exception as exc:
                self.after(0, lambda e=exc: (self.log(f"[错误] {e}"), messagebox.showerror("操作失败", str(e))))
                if done_cb:
                    self.after(0, lambda e=exc: done_cb(None, e))
        threading.Thread(target=worker, daemon=True).start()

    # ------------------------------------------------------------------
    # Directory scanning & loading
    # ------------------------------------------------------------------

    def rescan(self, deep: bool = False):
        self.status_var.set("正在扫描本机《打造世界》目录…")
        def _scan():
            return scan_game_installs(deep_scan=deep)
        def _done(found, err):
            if err or found is None:
                return
            self.installs = found
            if not found:
                self.install_combo["values"] = []
                self.install_var.set("")
                self.status_var.set("未自动发现游戏目录，请点击“手动选择…”指定 CraftTheWorld 文件夹。")
                self.info_label.config(text="未找到《打造世界》安装目录，请手动选择或点击“重新扫描”。")
                return
            self.install_combo["values"] = [i.display_text() for i in found]
            self.install_combo.current(0)
            self._select_game(found[0].path)
            self.status_var.set(f"共发现 {len(found)} 个游戏目录，请确认顶部选中路径。")
        self._run_bg(_scan, _done)

    def _on_select_install(self, _event=None):
        idx = self.install_combo.current()
        if 0 <= idx < len(self.installs):
            self._select_game(self.installs[idx].path)

    def _browse_dir(self):
        d = filedialog.askdirectory(title="选择《打造世界》游戏根目录（含 CraftWorld.exe）")
        if not d:
            return
        inst = inspect_install(Path(d), "手动")
        if inst is None:
            messagebox.showwarning("无效目录", "所选目录不是有效的《打造世界》目录（必须同时包含 CraftWorld.exe 以及有效的 data/ 核心XML或 main.pak）。")
            return
        self.installs.insert(0, inst)
        self.install_combo["values"] = [i.display_text() for i in self.installs]
        self.install_combo.current(0)
        self._select_game(inst.path)

    def _open_game_dir(self):
        if self.current_dir and self.current_dir.is_dir():
            os.startfile(str(self.current_dir))

    def _select_game(self, path: Path):
        self.current_dir = path
        inst = inspect_install(path)
        if inst:
            self.info_label.config(
                text=f"当前目录：{inst.path}\n形态：{inst.mode_label}    |    备份状态：{inst.backup_label}"
            )
        self.reload_all_values()

    def _need_dir(self) -> Optional[Path]:
        if not self.current_dir:
            messagebox.showwarning("提示", "请先在顶部选择《打造世界》游戏目录。")
            return None
        if not (self.current_dir / "data").is_dir():
            messagebox.showwarning("提示", "当前目录没有散装 data/ 文件夹，如为 main.pak 请先点击“解包 main.pak”。")
            return None
        return self.current_dir

    def reload_all_values(self):
        if not self.current_dir or not (self.current_dir / "data").is_dir():
            return
        d = self.current_dir
        try:
            exp = read_exp(d)
            for cmd, (v1, v2) in self.exp_vars.items():
                if cmd in exp:
                    v1.set(exp[cmd][0])
                    v2.set(exp[cmd][1])

            self.levels_cache = read_levels(d)
            self._refresh_levels_tree()

            worker = read_worker(d)
            for k, v in self.worker_vars.items():
                v.set(worker.get(k, ""))

            skills = read_skills(d)
            for k, v in self.skill_vars.items():
                v.set(skills.get(k, ""))

            diff = read_difficulty(d)
            for i, (dv, hv) in enumerate(self.diff_vars):
                if i < len(diff):
                    dv.set(diff[i][0])
                    hv.set(diff[i][1])

            # Load local visual item catalog & icons from player's gfx/
            self.icon_cache_grid.clear()
            self.icon_cache_small.clear()
            self.catalog = load_item_catalog(d)
            self.catalog_map = {it.item_id: it for it in self.catalog}
            self._filter_catalog(reset_page=True)

            self.start_items_state = read_starting_items(d)
            self._render_selected_items("start")

            qe, qx, qr = read_first_quest_award(d)
            self.qa_enabled.set(qe)
            self.qa_exp.set(qx)
            self.quest_items_state = parse_resource_list(qr)
            self._render_selected_items("quest")

            wq = read_world_quick(d)
            for k, v in self.world_vars.items():
                v.set(wq.get(k, ""))

            if self.current_sav_path is not None:
                self._filter_save_items(reset_page=False)
        except Exception as exc:
            self.log(f"[读取提示] 部分参数加载失败：{exc}")

    # ------------------------------------------------------------------
    # Actions
    # ------------------------------------------------------------------

    def _action_annotate(self):
        d = self._need_dir()
        if not d:
            return
        self.log(f"\n=== 开始为 {d} 写入中文注释与俄文汉化 ===")
        self._run_bg(
            lambda: run_annotation_pipeline(d, log_cb=self.log),
            lambda res, err: (self._select_game(d), messagebox.showinfo("完成", "中文注释注入与校验完成！") if not err else None),
        )

    def _action_unpack(self):
        if not self.current_dir:
            messagebox.showwarning("提示", "请先选择游戏目录。")
            return
        d = self.current_dir
        if not messagebox.askyesno("确认解包", "将先备份 main.pak 为 main.pak.bak，再解压出 data/ 并把原包重命名为 main.pak.disabled，继续吗？"):
            return
        self._run_bg(
            lambda: unpack_main_pak(d, move_pak=True, log_cb=self.log),
            lambda res, err: self._select_game(d),
        )

    def _action_copy_docs(self):
        if not self.current_dir:
            return
        copy_docs_to_game(self.current_dir, log_cb=self.log)
        messagebox.showinfo("完成", "两份中文参数说明 MD 文档已写入游戏根目录。")

    def _action_restore(self):
        if not self.current_dir:
            return
        d = self.current_dir
        if not messagebox.askyesno("确认还原", f"确定将\n{d}\n从原始备份完整还原吗？（会覆盖当前修改与注释）"):
            return
        self.log(f"\n=== 正在还原 {d} ===")
        self._run_bg(
            lambda: restore_all_backups(d, log_cb=self.log),
            lambda res, err: (self._select_game(d), messagebox.showinfo("完成", "已从原始备份还原！") if res and not err else None),
        )

    def _scale_exp_ui(self, mul: int):
        for v1, v2 in self.exp_vars.values():
            try:
                v1.set(str(int(round(float(v1.get()) * mul))))
                v2.set(str(int(round(float(v2.get()) * mul))))
            except ValueError:
                pass

    def _save_exp(self):
        d = self._need_dir()
        if not d:
            return
        vals = {cmd: (v1.get().strip(), v2.get().strip()) for cmd, (v1, v2) in self.exp_vars.items()}
        save_exp(d, vals)
        self.log("已保存 data/exp.xml 经验配置。")
        messagebox.showinfo("已保存", "exp.xml 经验修改已保存并通过 XML 校验！")

    def _refresh_levels_tree(self):
        self.lv_tree.delete(*self.lv_tree.get_children())
        for lv, exp, coef in self.levels_cache:
            self.lv_tree.insert("", "end", iid=str(lv), values=(lv, exp, coef))

    def _on_select_level(self, _e=None):
        sel = self.lv_tree.selection()
        if not sel:
            return
        lv = int(sel[0])
        for row in self.levels_cache:
            if row[0] == lv:
                self.lv_sel_var.set(f"{lv} 级")
                self.lv_exp_var.set(row[1])
                break

    def _update_selected_level(self):
        sel = self.lv_tree.selection()
        if not sel:
            return
        lv = int(sel[0])
        new_exp = self.lv_exp_var.get().strip()
        if not new_exp.isdigit():
            messagebox.showwarning("格式错误", "经验值必须是整数。")
            return
        self.levels_cache = [(r[0], new_exp if r[0] == lv else r[1], r[2]) for r in self.levels_cache]
        self._refresh_levels_tree()
        self.lv_tree.selection_set(str(lv))

    def _preset_fast_levels(self):
        self.levels_cache = [
            (r[0], str(FAST_LEVELS_2_15.get(r[0], r[1])), r[2]) for r in self.levels_cache
        ]
        self._refresh_levels_tree()
        self.log("已应用 2~15 级平缓经验预设（点击“保存经验曲线”后生效）。")

    def _save_levels(self):
        d = self._need_dir()
        if not d:
            return
        save_levels(d, self.levels_cache)
        self.log("已保存 data/char_levels.txt 升级经验表。")
        messagebox.showinfo("已保存", "char_levels.txt 经验曲线已保存！")

    def _save_worker(self):
        d = self._need_dir()
        if not d:
            return
        save_worker(d, {k: v.get() for k, v in self.worker_vars.items()})
        self.log("已保存 creatures.xml 中的矮人(worker)属性。")
        messagebox.showinfo("已保存", "矮人属性已保存并通过 XML 校验！")

    def _save_skills(self):
        d = self._need_dir()
        if not d:
            return
        save_skills(d, {k: v.get() for k, v in self.skill_vars.items()})
        self.log("已保存 lang/Chinese/data/skills.xml 技能倍率。")
        messagebox.showinfo("已保存", "技能倍率已保存并通过 XML 校验！")

    def _apply_multipliers(self):
        d = self._need_dir()
        if not d:
            return
        try:
            me = float(self.mul_extract.get())
            mb = float(self.mul_bdrop.get())
            mc = float(self.mul_cdrop.get())
            mr = float(self.mul_recipe.get())
            if min(me, mb, mc, mr) <= 0:
                raise ValueError("倍率必须大于 0")
        except ValueError as exc:
            messagebox.showwarning("参数错误", f"请输入合法的正数倍率：{exc}")
            return
        self.log(f"\n=== 正在应用全局倍率：挖掘×{me} 块掉×{mb} 怪掉×{mc} 合成×{mr} ===")
        self._run_bg(
            lambda: apply_batch_multipliers(d, me, mb, mc, mr, re_annotate=True, log_cb=self.log),
            lambda res, err: messagebox.showinfo("完成", "全局倍率已应用并保留中文注释！") if not err else None,
        )

    def _save_difficulty(self):
        d = self._need_dir()
        if not d:
            return
        rows = [(dv.get().strip(), hv.get().strip()) for dv, hv in self.diff_vars]
        save_difficulty(d, rows)
        self.log("已保存 data/difficulty.csv 难度倍率表。")
        messagebox.showinfo("已保存", "difficulty.csv 已保存！")

    # ------------------------------------------------------------------
    # Visual Backpack Picker logic
    # ------------------------------------------------------------------

    def _set_bp_category(self, cid: str):
        self.bp_cat_var.set(cid)
        self._filter_catalog(reset_page=True)

    def _filter_catalog(self, reset_page: bool = False):
        cat = self.bp_cat_var.get()
        kw = self.bp_search_var.get().strip().lower()
        res = []
        for it in self.catalog:
            if cat != "all" and it.category != cat:
                continue
            if kw and (kw not in it.cn_name.lower() and kw not in it.item_id.lower()):
                continue
            res.append(it)
        self.filtered_catalog = res
        if reset_page:
            self.bp_page = 0
        self._render_bp_grid()

    def _turn_bp_page(self, delta: int):
        total_pages = max(1, (len(self.filtered_catalog) + self.bp_page_size - 1) // self.bp_page_size)
        self.bp_page = max(0, min(total_pages - 1, self.bp_page + delta))
        self._render_bp_grid()
        if hasattr(self, "bp_grid_sf"):
            self.bp_grid_sf.scroll_to_top()

    def _render_bp_grid(self):
        for w in self.bp_grid_wrap.winfo_children():
            w.destroy()
        self._grid_img_refs.clear()

        total = len(self.filtered_catalog)
        total_pages = max(1, (total + self.bp_page_size - 1) // self.bp_page_size)
        if self.bp_page >= total_pages:
            self.bp_page = total_pages - 1
        start = self.bp_page * self.bp_page_size
        page_items = self.filtered_catalog[start : start + self.bp_page_size]
        self.bp_page_lbl.config(text=f"第 {self.bp_page + 1}/{total_pages} 页（共 {total} 件）")

        if not page_items:
            tk.Label(self.bp_grid_wrap, text="没有找到匹配的物品", bg="#262930", fg="#9ca3af").pack(pady=40)
            return

        cols = 4
        for c in range(cols):
            self.bp_grid_wrap.grid_columnconfigure(c, weight=1, uniform="slot")

        for i, it in enumerate(page_items):
            r, c = divmod(i, cols)
            is_sel = (it.item_id == self.bp_selected_id)
            bg = "#3b4e6b" if is_sel else "#343942"
            border = "#60a5fa" if is_sel else "#4b5260"
            slot = tk.Frame(self.bp_grid_wrap, bg=bg, highlightbackground=border, highlightthickness=1, padx=3, pady=4, cursor="hand2")
            slot.grid(row=r, column=c, sticky="nsew", padx=2, pady=2)

            img = self.icon_cache_grid.get(it.icon_path)
            if img is not None:
                self._grid_img_refs.append(img)
                icon_lbl = tk.Label(slot, image=img, bg=bg, cursor="hand2")
            else:
                icon_lbl = tk.Label(slot, text="?", bg=bg, fg="#9ca3af", width=4, height=2, cursor="hand2")
            icon_lbl.pack()

            short = it.cn_name if len(it.cn_name) <= 6 else it.cn_name[:6] + "…"
            name_lbl = tk.Label(slot, text=short, bg=bg, fg="#f3f4f6", font=("Microsoft YaHei UI", 8), cursor="hand2")
            name_lbl.pack()

            tip_txt = f"{it.cn_name} ({it.item_id})"
            if it.desc:
                tip_txt += f"\n{it.desc}"
            for wg in (slot, icon_lbl, name_lbl):
                wg.bind("<Button-1>", lambda _e, item_id=it.item_id: self._select_bp_item(item_id))
                wg.bind("<Double-Button-1>", lambda _e, item_id=it.item_id: self._add_item_to_target(item_id))
                _ToolTip(wg, tip_txt)

    def _select_bp_item(self, item_id: str):
        self.bp_selected_id = item_id
        it = self.catalog_map.get(item_id)
        if it:
            self.bp_sel_lbl.config(text=f"已选：{it.cn_name} ({it.item_id})")
        self._render_bp_grid()

    def _add_selected_bp_item(self):
        if not self.bp_selected_id:
            messagebox.showinfo("提示", "请先在右侧背包中点击一个物品图标。")
            return
        self._add_item_to_target(self.bp_selected_id)

    def _get_quick_qty(self) -> int:
        try:
            return max(1, int(float(self.bp_qty_var.get().strip())))
        except ValueError:
            return 1

    def _add_item_to_target(self, item_id: str, qty: Optional[int] = None):
        add_q = qty if qty is not None else self._get_quick_qty()
        tgt = self.bp_target_var.get()
        lst = self.quest_items_state if tgt == "quest" else self.start_items_state
        for idx, (nid, nq) in enumerate(lst):
            if nid == item_id:
                lst[idx] = (nid, nq + add_q)
                break
        else:
            lst.append((item_id, add_q))
        self._render_selected_items(tgt)
        it = self.catalog_map.get(item_id)
        cn = it.cn_name if it else item_id
        self.status_var.set(f"已添加 {cn} ×{add_q} 到{'砍树任务奖励' if tgt == 'quest' else '开局自带道具'}（别忘了点保存）")

    def _quick_add_gold(self):
        for idx, (nid, _) in enumerate(self.start_items_state):
            if nid == "money":
                self.start_items_state[idx] = ("money", 9999)
                break
        else:
            self.start_items_state.insert(0, ("money", 9999))
        self._render_selected_items("start")

    def _clear_item_list(self, tgt: str):
        if tgt == "quest":
            self.quest_items_state = []
        else:
            self.start_items_state = []
        self._render_selected_items(tgt)

    def _adjust_item_qty(self, tgt: str, item_id: str, delta: int):
        lst = self.quest_items_state if tgt == "quest" else self.start_items_state
        for idx, (nid, nq) in enumerate(lst):
            if nid == item_id:
                new_q = nq + delta
                if new_q <= 0:
                    lst.pop(idx)
                else:
                    lst[idx] = (nid, new_q)
                break
        self._render_selected_items(tgt)

    def _set_item_qty(self, tgt: str, item_id: str, var: tk.StringVar):
        lst = self.quest_items_state if tgt == "quest" else self.start_items_state
        txt = var.get().strip()
        if not txt.isdigit() or int(txt) <= 0:
            return
        for idx, (nid, _) in enumerate(lst):
            if nid == item_id:
                lst[idx] = (nid, int(txt))
                break

    def _remove_item(self, tgt: str, item_id: str):
        if tgt == "quest":
            self.quest_items_state = [(n, q) for n, q in self.quest_items_state if n != item_id]
        else:
            self.start_items_state = [(n, q) for n, q in self.start_items_state if n != item_id]
        self._render_selected_items(tgt)

    def _render_selected_items(self, tgt: str):
        container = self.quest_list_frame if tgt == "quest" else self.start_list_frame
        lst = self.quest_items_state if tgt == "quest" else self.start_items_state
        for w in container.winfo_children():
            w.destroy()
        self._list_img_refs_map[tgt] = []

        if not lst:
            ttk.Label(container, text="（当前为空——在右侧背包双击图标即可加入）", foreground="#777777").pack(anchor="w", pady=4)
            return

        for item_id, qty in lst:
            row = ttk.Frame(container, padding=(2, 2))
            row.pack(fill="x")
            it = self.catalog_map.get(item_id)
            img = self.icon_cache_small.get(it.icon_path) if it else None
            if img is not None:
                self._list_img_refs_map[tgt].append(img)
                ttk.Label(row, image=img).pack(side="left", padx=(0, 6))
            cn = it.cn_name if it else item_id
            ttk.Label(row, text=f"{cn}", width=16, anchor="w").pack(side="left")
            ttk.Button(row, text="-", width=2, command=lambda n=item_id, t=tgt: self._adjust_item_qty(t, n, -1)).pack(side="left")
            qv = tk.StringVar(value=str(qty))
            qe = ttk.Entry(row, textvariable=qv, width=7, justify="center")
            qe.pack(side="left", padx=2)
            qe.bind("<FocusOut>", lambda _e, n=item_id, t=tgt, v=qv: self._set_item_qty(t, n, v))
            qv.trace_add("write", lambda *_a, n=item_id, t=tgt, v=qv: self._set_item_qty(t, n, v))
            ttk.Button(row, text="+", width=2, command=lambda n=item_id, t=tgt: self._adjust_item_qty(t, n, 1)).pack(side="left")
            ttk.Button(row, text="+10", width=4, command=lambda n=item_id, t=tgt: self._adjust_item_qty(t, n, 10)).pack(side="left", padx=2)
            ttk.Button(row, text="删除", width=5, command=lambda n=item_id, t=tgt: self._remove_item(t, n)).pack(side="right")

    def _save_starting_items(self):
        d = self._need_dir()
        if not d:
            return
        save_starting_items(d, self.start_items_state)
        self.log(f"已保存开局自带道具（共 {len(self.start_items_state)} 项，initial_equipment.xml）。")
        messagebox.showinfo("已保存", "开局自带道具已保存并通过 XML 校验！（对新开档生效）")

    def _save_quest_award(self):
        d = self._need_dir()
        if not d:
            return
        res_str = format_resource_list(self.quest_items_state)
        save_first_quest_award(d, self.qa_enabled.get(), self.qa_exp.get(), res_str)
        self.log(f"已更新首个任务(砍树)奖励：exp={self.qa_exp.get()}，物品={len(self.quest_items_state)} 种。")
        messagebox.showinfo("已保存", "首个任务奖励已保存并通过 XML 校验！")

    def _save_world(self):
        d = self._need_dir()
        if not d:
            return
        save_world_quick(d, {k: v.get() for k, v in self.world_vars.items()})
        self.log("已保存 data/world.xml 常用世界参数。")
        messagebox.showinfo("已保存", "world.xml 参数已保存并通过 XML 校验！")

    # ------------------------------------------------------------------
    # Save Inventory Viewer & Editor actions
    # ------------------------------------------------------------------

    def _refresh_saves(self):
        infos = scan_save_files()
        self.save_infos = infos
        if not infos:
            self.sav_combo["values"] = []
            self.sav_combo_var.set("")
            self.sav_page_lbl.config(text="未找到存档")
            return
        self.sav_combo["values"] = [i.display_text() for i in infos]
        keep_idx = 0
        if self.current_sav_path is not None:
            for idx, i in enumerate(infos):
                if i.path == self.current_sav_path:
                    keep_idx = idx
                    break
        self.sav_combo.current(keep_idx)
        self._load_save_file(infos[keep_idx].path)

    def _on_select_save(self, _e=None):
        idx = self.sav_combo.current()
        if 0 <= idx < len(self.save_infos):
            if self.sav_pending and not messagebox.askyesno("未保存修改", "切换存档会丢弃当前未保存的修改，确定继续吗？"):
                return
            self._load_save_file(self.save_infos[idx].path)

    def _load_save_file(self, sav_path: Path):
        try:
            _info, records = parse_save_inventory(sav_path)
        except Exception as exc:
            messagebox.showerror("读取存档失败", str(exc))
            return
        self.current_sav_path = sav_path
        self.sav_records = {r.item_id: r for r in records}
        self.sav_order = [r.item_id for r in records]
        self.sav_pending = {}
        self.sav_selected_id = None
        self.sav_pending_lbl.config(text="待保存: 0")
        self._filter_save_items(reset_page=True)
        self._reload_dwarves()

    def _open_saves_dir(self):
        d = default_saves_root()
        if d.is_dir():
            os.startfile(str(d))

    def _set_sav_category(self, cid: str):
        self.sav_cat_var.set(cid)
        self._filter_save_items(reset_page=True)

    def _effective_sav_qty(self, item_id: str) -> int:
        if item_id in self.sav_pending:
            return self.sav_pending[item_id]
        rec = self.sav_records.get(item_id)
        return rec.count if rec else 0

    def _filter_save_items(self, reset_page: bool = False):
        only_owned = self.sav_only_owned.get()
        cat = self.sav_cat_var.get()
        kw = self.sav_search_var.get().strip().lower()
        out = []
        for item_id in self.sav_order:
            qty = self._effective_sav_qty(item_id)
            if only_owned and qty <= 0 and item_id not in self.sav_pending:
                continue
            it = self.catalog_map.get(item_id)
            if cat != "all" and (it is None or it.category != cat):
                continue
            cn = it.cn_name if it else item_id
            if kw and (kw not in cn.lower() and kw not in item_id.lower()):
                continue
            out.append(item_id)
        self.sav_filtered = out
        if reset_page:
            self.sav_page = 0
        self._render_sav_grid()

    def _turn_sav_page(self, delta: int):
        total_pages = max(1, (len(self.sav_filtered) + self.sav_page_size - 1) // self.sav_page_size)
        self.sav_page = max(0, min(total_pages - 1, self.sav_page + delta))
        self._render_sav_grid()
        self.sav_grid_sf.scroll_to_top()

    def _render_sav_grid(self):
        for w in self.sav_grid_wrap.winfo_children():
            w.destroy()
        self._sav_img_refs.clear()

        total = len(self.sav_filtered)
        total_pages = max(1, (total + self.sav_page_size - 1) // self.sav_page_size)
        if self.sav_page >= total_pages:
            self.sav_page = total_pages - 1
        start = self.sav_page * self.sav_page_size
        page_ids = self.sav_filtered[start : start + self.sav_page_size]
        self.sav_page_lbl.config(text=f"第 {self.sav_page + 1}/{total_pages} 页（共 {total} 项）")

        if not page_ids:
            tk.Label(self.sav_grid_wrap, text="没有符合筛选条件的物品（可取消“仅显示有库存”搜索全部物品）", bg="#262930", fg="#9ca3af").pack(pady=40)
            return

        cols = 6
        for c in range(cols):
            self.sav_grid_wrap.grid_columnconfigure(c, weight=1, uniform="savslot")

        for i, item_id in enumerate(page_ids):
            r, c = divmod(i, cols)
            qty = self._effective_sav_qty(item_id)
            is_sel = (item_id == self.sav_selected_id)
            is_mod = (item_id in self.sav_pending)
            bg = "#3b4e6b" if is_sel else ("#4a3b2a" if is_mod else "#343942")
            border = "#60a5fa" if is_sel else ("#f59e0b" if is_mod else "#4b5260")
            slot = tk.Frame(self.sav_grid_wrap, bg=bg, highlightbackground=border, highlightthickness=1, padx=4, pady=4, cursor="hand2")
            slot.grid(row=r, column=c, sticky="nsew", padx=2, pady=2)

            it = self.catalog_map.get(item_id)
            img = self.icon_cache_grid.get(it.icon_path) if it else None
            if img is not None:
                self._sav_img_refs.append(img)
                icon_lbl = tk.Label(slot, image=img, bg=bg, cursor="hand2")
            else:
                icon_lbl = tk.Label(slot, text="?", bg=bg, fg="#9ca3af", width=4, height=2, cursor="hand2")
            icon_lbl.pack()

            cn = it.cn_name if it else item_id
            short = cn if len(cn) <= 6 else cn[:6] + "…"
            name_lbl = tk.Label(slot, text=short, bg=bg, fg="#f3f4f6", font=("Microsoft YaHei UI", 8), cursor="hand2")
            name_lbl.pack()

            qty_fg = "#fde047" if is_mod else ("#86efac" if qty > 0 else "#9ca3af")
            qty_lbl = tk.Label(slot, text=f"×{qty}", bg=bg, fg=qty_fg, font=("Microsoft YaHei UI", 8, "bold"), cursor="hand2")
            qty_lbl.pack()

            tip_txt = f"{cn} ({item_id})\n当前数量：{qty}"
            if it and it.desc:
                tip_txt += f"\n{it.desc}"
            for wg in (slot, icon_lbl, name_lbl, qty_lbl):
                wg.bind("<Button-1>", lambda _e, nid=item_id: self._select_sav_item(nid))
                _ToolTip(wg, tip_txt)

    def _select_sav_item(self, item_id: str):
        self.sav_selected_id = item_id
        it = self.catalog_map.get(item_id)
        cn = it.cn_name if it else item_id
        self.sav_sel_lbl.config(text=f"{cn} ({item_id})")
        self.sav_qty_var.set(str(self._effective_sav_qty(item_id)))
        self._render_sav_grid()

    def _bump_sav_qty(self, delta: int):
        if not self.sav_selected_id:
            return
        try:
            cur = int(float(self.sav_qty_var.get().strip()))
        except ValueError:
            cur = self._effective_sav_qty(self.sav_selected_id)
        new_q = max(0, cur + delta)
        self.sav_qty_var.set(str(new_q))
        self._stage_sav_qty()

    def _set_sav_quick_qty(self, q: int):
        if not self.sav_selected_id:
            return
        self.sav_qty_var.set(str(q))
        self._stage_sav_qty()

    def _stage_sav_qty(self):
        if not self.sav_selected_id:
            messagebox.showinfo("提示", "请先点击一个物品图标。")
            return
        try:
            new_q = max(0, min(99999999, int(float(self.sav_qty_var.get().strip()))))
        except ValueError:
            messagebox.showwarning("格式错误", "请输入合法的非负整数。")
            return
        orig_q = self.sav_records[self.sav_selected_id].count
        if new_q == orig_q:
            self.sav_pending.pop(self.sav_selected_id, None)
        else:
            self.sav_pending[self.sav_selected_id] = new_q
        self.sav_pending_lbl.config(text=f"待保存: {len(self.sav_pending)}")
        self._render_sav_grid()

    def _commit_save_edits(self):
        if not self.current_sav_path:
            messagebox.showwarning("提示", "未选择存档文件。")
            return
        if not self.sav_pending:
            messagebox.showinfo("提示", "当前没有待保存的修改。")
            return
        cnt = save_inventory_changes(self.current_sav_path, self.sav_pending)
        self.log(f"已写入存档 {self.current_sav_path.name}：修改了 {cnt} 项资源（首次修改已自动创建 .ctwzh_orig 备份）。")
        self._refresh_saves()
        messagebox.showinfo("保存成功", f"已修改 {cnt} 项资源！\n（首次修改已自动备份为 .ctwzh_orig）\n\n如果游戏正开着，请重新读取存档即可生效。")

    def _restore_current_save(self):
        if not self.current_sav_path:
            return
        if not messagebox.askyesno("确认还原", f"确定从 .ctwzh_orig 备份还原\n{self.current_sav_path.name} 吗？"):
            return
        if restore_save_backup(self.current_sav_path):
            self.log(f"已从备份还原存档：{self.current_sav_path.name}")
            self._refresh_saves()
            messagebox.showinfo("已还原", "存档已恢复为初次修改前的原版！")
        else:
            messagebox.showinfo("无备份", "该存档尚未创建 .ctwzh_orig 备份。")

    # ------------------------------------------------------------------
    # Dwarf Equipment Viewer logic
    # ------------------------------------------------------------------

    def _reload_dwarves(self):
        if not self.current_sav_path or not self.current_sav_path.is_file():
            self.dwarves = []
            self.dwarf_listbox.delete(0, "end")
            self.dwarf_info_var.set("请先在「存档背包直改」页选择一个存档。")
            self._render_dwarf_panel()
            return
        try:
            self.dwarves = parse_save_dwarves(self.current_sav_path)
        except Exception as exc:
            self.dwarf_info_var.set(f"读取矮人失败：{exc}")
            self.dwarves = []
        self.dwarf_listbox.delete(0, "end")
        male_cnt = sum(1 for d in self.dwarves if d.creature_type == "worker")
        female_cnt = len(self.dwarves) - male_cnt
        self.dwarf_info_var.set(
            f"当前存档：{self.current_sav_path.name}  |  共 {len(self.dwarves)} 名矮人（男 {male_cnt} / 女 {female_cnt}）"
        )
        for d in self.dwarves:
            sk_cn = "、".join(SKILL_LABELS.get(s, s) for s in d.skills) or "无专精"
            self.dwarf_listbox.insert("end", f"#{d.index:02d} {d.gender_cn}  —  {sk_cn}")
        if self.dwarves:
            self.selected_dwarf_idx = min(self.selected_dwarf_idx, len(self.dwarves) - 1)
            self.dwarf_listbox.selection_clear(0, "end")
            self.dwarf_listbox.selection_set(self.selected_dwarf_idx)
        self._render_dwarf_panel()

    def _on_select_dwarf(self, _e=None):
        sel = self.dwarf_listbox.curselection()
        if not sel:
            return
        self.selected_dwarf_idx = sel[0]
        self._render_dwarf_panel()

    def _make_equip_slot(self, parent, title: str, item_id: str, width: int = 128):
        box = tk.Frame(parent, bg="#343942", highlightbackground="#525a6a", highlightthickness=1, padx=6, pady=6, width=width, height=86)
        box.pack_propagate(False)
        tk.Label(box, text=title, bg="#343942", fg="#9ca3af", font=("Microsoft YaHei UI", 8)).pack()
        if item_id:
            it = self.catalog_map.get(item_id)
            img = self.icon_cache_grid.get(it.icon_path) if it else None
            if img is not None:
                self._dwarf_img_refs.append(img)
                tk.Label(box, image=img, bg="#343942").pack()
            cn = it.cn_name if it else item_id
            short = cn if len(cn) <= 7 else cn[:7] + "…"
            tk.Label(box, text=short, bg="#343942", fg="#f9fafb", font=("Microsoft YaHei UI", 8, "bold")).pack()
            tip = f"{title}：{cn} ({item_id})"
            if it and it.desc:
                tip += f"\n{it.desc}"
            _ToolTip(box, tip)
        else:
            tk.Label(box, text="（空）", bg="#343942", fg="#6b7280", font=("Microsoft YaHei UI", 9)).pack(expand=True)
        return box

    def _render_dwarf_panel(self):
        for w in self.dwarf_panel.winfo_children():
            w.destroy()
        self._dwarf_img_refs.clear()

        if not self.dwarves:
            tk.Label(
                self.dwarf_panel, text="当前存档未检测到玩家矮人", bg="#262930", fg="#9ca3af", font=("Microsoft YaHei UI", 10)
            ).pack(pady=60)
            return

        d = self.dwarves[self.selected_dwarf_idx]
        sk_cn = "、".join(SKILL_LABELS.get(s, s) for s in d.skills) or "无专精"

        # Paper-doll 3-column layout
        top_grid = tk.Frame(self.dwarf_panel, bg="#262930")
        top_grid.pack(pady=(6, 12))

        left_col = tk.Frame(top_grid, bg="#262930")
        left_col.grid(row=0, column=0, padx=14, sticky="n")
        center_col = tk.Frame(top_grid, bg="#2e3440", highlightbackground="#60a5fa", highlightthickness=1, padx=22, pady=18)
        center_col.grid(row=0, column=1, padx=14, sticky="ns")
        right_col = tk.Frame(top_grid, bg="#262930")
        right_col.grid(row=0, column=2, padx=14, sticky="n")

        left_names = [(0, "头盔/帽子"), (1, "护甲/衣服"), (2, "靴子"), (3, "副手/饰品")]
        right_names = [(4, "备用/衣饰"), (5, "背包/挂件"), (6, "采集工具"), (7, "主手/辅助")]

        for idx, title in left_names:
            self._make_equip_slot(left_col, title, d.slots_primary[idx]).pack(pady=4)
        for idx, title in right_names:
            self._make_equip_slot(right_col, title, d.slots_primary[idx]).pack(pady=4)

        # Center dwarf card
        symbol = "♂" if d.creature_type == "worker" else "♀"
        color = "#60a5fa" if d.creature_type == "worker" else "#f472b6"
        tk.Label(center_col, text=symbol, bg="#2e3440", fg=color, font=("Microsoft YaHei UI", 46, "bold")).pack(pady=(4, 2))
        tk.Label(center_col, text=f"#{d.index:02d} {d.gender_cn}", bg="#2e3440", fg="#f9fafb", font=("Microsoft YaHei UI", 13, "bold")).pack()
        tk.Label(center_col, text=f"({d.creature_type})", bg="#2e3440", fg="#9ca3af", font=("Microsoft YaHei UI", 8)).pack(pady=(0, 14))

        tk.Label(center_col, text=f"生命值：{d.hp}", bg="#2e3440", fg="#86efac", font=("Microsoft YaHei UI", 10, "bold")).pack(pady=2)
        hp_bar = tk.Canvas(center_col, width=150, height=10, bg="#1f2937", highlightthickness=0)
        hp_bar.create_rectangle(0, 0, min(150, int(150 * min(1.0, d.hp / 10.0))), 10, fill="#22c55e", width=0)
        hp_bar.pack(pady=(0, 10))

        tk.Label(center_col, text=f"饱食度：{d.satiety}", bg="#2e3440", fg="#fde047", font=("Microsoft YaHei UI", 10, "bold")).pack(pady=2)
        sat_bar = tk.Canvas(center_col, width=150, height=10, bg="#1f2937", highlightthickness=0)
        sat_bar.create_rectangle(0, 0, min(150, int(150 * min(1.0, d.satiety / 10.0))), 10, fill="#eab308", width=0)
        sat_bar.pack(pady=(0, 14))

        tk.Label(center_col, text="已学技能", bg="#2e3440", fg="#9ca3af", font=("Microsoft YaHei UI", 8)).pack()
        tk.Label(center_col, text=sk_cn, bg="#2e3440", fg="#f3f4f6", font=("Microsoft YaHei UI", 10, "bold"), wraplength=150).pack(pady=(2, 4))

        # Bottom strip: secondary weapon/extra slots (8..15)
        tk.Label(self.dwarf_panel, text="备用武器 / 额外装备栏（槽位 8~15）", bg="#262930", fg="#9ca3af", font=("Microsoft YaHei UI", 9, "bold")).pack(pady=(6, 4))
        sec_row = tk.Frame(self.dwarf_panel, bg="#262930")
        sec_row.pack()
        for i, item_id in enumerate(d.slots_secondary, start=8):
            self._make_equip_slot(sec_row, f"槽位 {i}", item_id, width=96).pack(side="left", padx=3)


def main():
    app = CTWStudioApp()
    app.mainloop()


if __name__ == "__main__":
    main()
