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
    read_difficulty,
    read_exp,
    read_first_quest_award,
    read_levels,
    read_skills,
    read_starting_money,
    read_worker,
    read_world_quick,
    save_difficulty,
    save_exp,
    save_first_quest_award,
    save_levels,
    save_skills,
    save_starting_money,
    save_worker,
    save_world_quick,
)

APP_TITLE = "《打造世界》中文注释与可视化修改器 v1.0.1"


class ScrollableFrame(ttk.Frame):
    def __init__(self, parent, **kwargs):
        super().__init__(parent, **kwargs)
        canvas = tk.Canvas(self, highlightthickness=0, borderwidth=0)
        vbar = ttk.Scrollbar(self, orient="vertical", command=canvas.yview)
        self.inner = ttk.Frame(canvas)
        self.inner.bind(
            "<Configure>", lambda e: canvas.configure(scrollregion=canvas.bbox("all"))
        )
        canvas_window = canvas.create_window((0, 0), window=self.inner, anchor="nw")
        canvas.bind(
            "<Configure>", lambda e: canvas.itemconfigure(canvas_window, width=e.width)
        )
        canvas.configure(yscrollcommand=vbar.set)
        canvas.pack(side="left", fill="both", expand=True)
        vbar.pack(side="right", fill="y")

        def _on_wheel(event):
            canvas.yview_scroll(int(-1 * (event.delta / 120)), "units")

        canvas.bind("<Enter>", lambda _: canvas.bind_all("<MouseWheel>", _on_wheel))
        canvas.bind("<Leave>", lambda _: canvas.unbind_all("<MouseWheel>"))


class CTWStudioApp(tk.Tk):
    def __init__(self):
        super().__init__()
        self.title(APP_TITLE)
        self.geometry("980x700")
        self.minsize(880, 620)

        self.installs: List[GameInstall] = []
        self.current_dir: Optional[Path] = None
        self.status_var = tk.StringVar(value="正在扫描本机《打造世界》安装目录…")
        self.install_var = tk.StringVar()

        self._setup_style()
        self._build_top_bar()
        self._build_tabs()
        self._build_status_bar()

        # Run initial auto-scan shortly after UI renders
        self.after(150, lambda: self.rescan(deep=False))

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
    # Tab 5: Starting Equipment / Quest Award / World Params
    # ------------------------------------------------------------------

    def _build_tab_world_rewards(self):
        sf = ScrollableFrame(self.nb)
        self.nb.add(sf, text="  开局/任务/世界参数  ")
        body = ttk.Frame(sf.inner, padding=10)
        body.pack(fill="both", expand=True)

        # Starting money
        m_box = ttk.LabelFrame(body, text="开局自带金币 (data/initial_equipment.xml，仅对新开档生效)", style="Section.TLabelframe", padding=10)
        m_box.pack(fill="x", pady=(0, 8))
        self.money_enabled = tk.BooleanVar(value=False)
        self.money_count = tk.StringVar(value="9999")
        ttk.Checkbutton(m_box, text="启用开局自带金币 (money)", variable=self.money_enabled).pack(side="left", padx=(0, 12))
        ttk.Label(m_box, text="数量：").pack(side="left")
        ttk.Entry(m_box, textvariable=self.money_count, width=10).pack(side="left", padx=(0, 12))
        ttk.Button(m_box, text="保存开局金币", command=self._save_money).pack(side="left")

        # First quest award
        q_box = ttk.LabelFrame(body, text="首个任务奖励（砍一棵树，old存档也能生效，data/quests.xml）", style="Section.TLabelframe", padding=10)
        q_box.pack(fill="x", pady=(0, 8))
        self.qa_enabled = tk.BooleanVar(value=False)
        self.qa_exp = tk.StringVar(value="99999")
        self.qa_res = tk.StringVar(value="chopper_iron-2,pick_iron-3")
        ttk.Checkbutton(q_box, text="启用完成砍树任务发放额外奖励", variable=self.qa_enabled).grid(row=0, column=0, columnspan=3, sticky="w", pady=(0, 6))
        ttk.Label(q_box, text="奖励经验 (exp)：").grid(row=1, column=0, sticky="w", padx=4)
        ttk.Entry(q_box, textvariable=self.qa_exp, width=14).grid(row=1, column=1, sticky="w", padx=4)
        ttk.Label(q_box, text="奖励物品 (格式: 英文ID-数量,逗号分隔)：").grid(row=2, column=0, sticky="w", padx=4, pady=(6, 0))
        ttk.Entry(q_box, textvariable=self.qa_res, width=42).grid(row=2, column=1, sticky="w", padx=4, pady=(6, 0))
        ttk.Button(q_box, text="保存任务奖励", command=self._save_quest_award).grid(row=1, column=2, rowspan=2, padx=12)

        # World quick params
        w_box = ttk.LabelFrame(body, text="常用世界参数 (data/world.xml)", style="Section.TLabelframe", padding=10)
        w_box.pack(fill="x")
        self.world_vars: Dict[str, tk.StringVar] = {}
        for idx, (key, label) in enumerate(WORLD_QUICK_PARAMS):
            r, c = divmod(idx, 2)
            ttk.Label(w_box, text=f"{label}").grid(row=r, column=c * 2, sticky="w", padx=6, pady=5)
            v = tk.StringVar()
            ttk.Entry(w_box, textvariable=v, width=12).grid(row=r, column=c * 2 + 1, padx=(2, 18), pady=5)
            self.world_vars[key] = v
        ttk.Button(w_box, text="保存世界参数", style="Accent.TButton", command=self._save_world).grid(
            row=(len(WORLD_QUICK_PARAMS) + 1) // 2, column=0, columnspan=4, sticky="ew", pady=(10, 0)
        )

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

            me, mc = read_starting_money(d)
            self.money_enabled.set(me)
            self.money_count.set(mc)

            qe, qx, qr = read_first_quest_award(d)
            self.qa_enabled.set(qe)
            self.qa_exp.set(qx)
            self.qa_res.set(qr)

            wq = read_world_quick(d)
            for k, v in self.world_vars.items():
                v.set(wq.get(k, ""))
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

    def _save_money(self):
        d = self._need_dir()
        if not d:
            return
        save_starting_money(d, self.money_enabled.get(), self.money_count.get())
        self.log("已更新开局金币配置 (initial_equipment.xml)。")
        messagebox.showinfo("已保存", "开局金币配置已保存！")

    def _save_quest_award(self):
        d = self._need_dir()
        if not d:
            return
        save_first_quest_award(d, self.qa_enabled.get(), self.qa_exp.get(), self.qa_res.get())
        self.log("已更新首个任务(砍树)奖励配置 (quests.xml)。")
        messagebox.showinfo("已保存", "首个任务奖励已保存！")

    def _save_world(self):
        d = self._need_dir()
        if not d:
            return
        save_world_quick(d, {k: v.get() for k, v in self.world_vars.items()})
        self.log("已保存 data/world.xml 常用世界参数。")
        messagebox.showinfo("已保存", "world.xml 参数已保存并通过 XML 校验！")


def main():
    app = CTWStudioApp()
    app.mainloop()


if __name__ == "__main__":
    main()
