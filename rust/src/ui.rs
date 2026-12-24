use std::collections::HashMap;
use std::path::PathBuf;

use eframe::egui;

use crate::annotator::{copy_docs_to_game, run_annotation_pipeline, skill_cn};
use crate::catalog::{load_item_catalog, load_texture_from_png, ItemEntry, LocaleDicts, CATEGORIES};
use crate::save_ed::{
    default_saves_root, parse_save_dwarves, parse_save_inventory, restore_save_backup,
    save_inventory_changes, scan_save_files, DwarfRecord, SaveFileInfo, SaveItemRecord,
};
use crate::scanner::{
    inspect_install, restore_all_backups, scan_game_installs, unpack_main_pak, GameInstall,
};
use crate::tweaker::{
    apply_multipliers, read_difficulty, read_exp, read_levels, read_quest_award, read_skills,
    read_starting_items, read_worker, read_world, save_difficulty, save_exp, save_levels,
    save_quest_award, save_skills, save_starting_items, save_worker, save_world, DIFF_LABELS,
    EXP_ITEMS, FAST_LEVELS_2_15, SKILL_KEYS, WORKER_PARAMS, WORLD_PARAMS,
};

const AMBER: egui::Color32 = egui::Color32::from_rgb(0xF9, 0x73, 0x16);
const AMBER_SOFT: egui::Color32 = egui::Color32::from_rgb(0xFF, 0xED, 0xD5);
const AMBER_TEXT: egui::Color32 = egui::Color32::from_rgb(0x9A, 0x34, 0x12);
const CARD_BG: egui::Color32 = egui::Color32::WHITE;
const BORDER: egui::Color32 = egui::Color32::from_rgb(0xF0, 0xE0, 0xD0);
const SLOT_BG: egui::Color32 = egui::Color32::from_rgb(0x2F, 0x35, 0x40);
const SLOT_SEL: egui::Color32 = egui::Color32::from_rgb(0x3B, 0x4E, 0x6B);
const SLOT_MOD: egui::Color32 = egui::Color32::from_rgb(0x52, 0x3D, 0x26);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Overview,
    ExpLevels,
    WorkerSkills,
    Multipliers,
    BackpackRewards,
    SaveEditor,
    Dwarves,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BpTarget {
    Quest,
    Start,
}

pub struct CtwApp {
    page: Page,
    installs: Vec<GameInstall>,
    selected_install: usize,
    game_dir: Option<PathBuf>,
    logs: Vec<String>,
    toast: String,

    // Catalog & textures (lazy GPU upload!)
    catalog: Vec<ItemEntry>,
    catalog_map: HashMap<String, usize>,
    textures: HashMap<PathBuf, Option<egui::TextureHandle>>,

    // Tweaker states
    exp_vals: HashMap<String, (String, String)>,
    levels: Vec<(u32, String, String)>,
    worker_vals: HashMap<String, String>,
    skill_vals: HashMap<String, String>,
    diff_rows: Vec<(String, String)>,
    world_vals: HashMap<String, String>,

    mul_extract: String,
    mul_bdrop: String,
    mul_cdrop: String,
    mul_recipe: String,

    start_items: Vec<(String, u32)>,
    qa_enabled: bool,
    qa_exp: String,
    qa_items: Vec<(String, u32)>,

    // Backpack picker
    bp_target: BpTarget,
    bp_cat: &'static str,
    bp_search: String,
    bp_qty: String,
    bp_page: usize,
    bp_selected: Option<String>,

    // Save inventory editor
    saves: Vec<SaveFileInfo>,
    selected_save: usize,
    sav_path: Option<PathBuf>,
    sav_records: Vec<SaveItemRecord>,
    sav_pending: HashMap<String, u32>,
    sav_only_owned: bool,
    sav_cat: &'static str,
    sav_search: String,
    sav_page: usize,
    sav_selected: Option<String>,
    sav_qty: String,

    // Dwarves viewer
    dwarves: Vec<DwarfRecord>,
    selected_dwarf: usize,
}

impl CtwApp {
    pub fn new() -> Self {
        let mut app = Self {
            page: Page::Overview,
            installs: Vec::new(),
            selected_install: 0,
            game_dir: None,
            logs: vec!["欢迎使用 CTW-ZHRust v2.0.0（纯原生 Rust + egui，零 WebView）！".to_string()],
            toast: String::new(),
            catalog: Vec::new(),
            catalog_map: HashMap::new(),
            textures: HashMap::new(),
            exp_vals: HashMap::new(),
            levels: Vec::new(),
            worker_vals: HashMap::new(),
            skill_vals: HashMap::new(),
            diff_rows: Vec::new(),
            world_vals: HashMap::new(),
            mul_extract: "1".to_string(),
            mul_bdrop: "1".to_string(),
            mul_cdrop: "1".to_string(),
            mul_recipe: "1".to_string(),
            start_items: Vec::new(),
            qa_enabled: false,
            qa_exp: "99999".to_string(),
            qa_items: Vec::new(),
            bp_target: BpTarget::Quest,
            bp_cat: "all",
            bp_search: String::new(),
            bp_qty: "1".to_string(),
            bp_page: 0,
            bp_selected: None,
            saves: Vec::new(),
            selected_save: 0,
            sav_path: None,
            sav_records: Vec::new(),
            sav_pending: HashMap::new(),
            sav_only_owned: true,
            sav_cat: "all",
            sav_search: String::new(),
            sav_page: 0,
            sav_selected: None,
            sav_qty: "0".to_string(),
            dwarves: Vec::new(),
            selected_dwarf: 0,
        };
        app.rescan_games(false);
        app.refresh_saves();
        app
    }

    fn log(&mut self, msg: impl Into<String>) {
        let s = msg.into();
        self.toast = s.clone();
        self.logs.push(s);
        if self.logs.len() > 200 {
            self.logs.drain(0..self.logs.len() - 200);
        }
    }

    fn rescan_games(&mut self, deep: bool) {
        self.installs = scan_game_installs(deep);
        if let Some(first) = self.installs.first() {
            let p = first.path.clone();
            self.selected_install = 0;
            self.select_game(p);
            self.log(format!("已自动发现 {} 个《打造世界》目录。", self.installs.len()));
        } else {
            self.log("未自动发现游戏目录，请点击“深度扫描”或“手动选择…”。");
        }
    }

    fn select_game(&mut self, path: PathBuf) {
        self.game_dir = Some(path.clone());
        self.textures.clear();
        if path.join("data").is_dir() {
            let dicts = LocaleDicts::load(&path.join("lang"));
            self.catalog = load_item_catalog(&path, &dicts);
            self.catalog_map.clear();
            for (i, it) in self.catalog.iter().enumerate() {
                self.catalog_map.insert(it.item_id.clone(), i);
            }
            self.reload_tweaker_values();
        }
    }

    fn reload_tweaker_values(&mut self) {
        let Some(ref d) = self.game_dir else {
            return;
        };
        self.exp_vals = read_exp(d);
        self.levels = read_levels(d);
        self.worker_vals = read_worker(d);
        self.skill_vals = read_skills(d);
        self.diff_rows = read_difficulty(d);
        self.world_vals = read_world(d);
        self.start_items = read_starting_items(d);
        let (qe, qx, qi) = read_quest_award(d);
        self.qa_enabled = qe;
        self.qa_exp = qx;
        self.qa_items = qi;
    }

    fn refresh_saves(&mut self) {
        self.saves = scan_save_files();
        if !self.saves.is_empty() {
            let keep = self
                .sav_path
                .as_ref()
                .and_then(|cp| self.saves.iter().position(|s| &s.path == cp))
                .unwrap_or(0);
            self.selected_save = keep;
            let p = self.saves[keep].path.clone();
            self.load_save(p);
        }
    }

    fn load_save(&mut self, path: PathBuf) {
        match parse_save_inventory(&path) {
            Ok((_info, recs)) => {
                self.sav_path = Some(path.clone());
                self.sav_records = recs;
                self.sav_pending.clear();
                self.sav_selected = None;
                self.sav_page = 0;
                self.dwarves = parse_save_dwarves(&path).unwrap_or_default();
                self.selected_dwarf = 0;
            }
            Err(e) => self.log(format!("[存档读取失败] {e}")),
        }
    }

    fn get_icon(&mut self, ctx: &egui::Context, item_id: &str) -> Option<egui::TextureId> {
        let idx = *self.catalog_map.get(item_id)?;
        let path = self.catalog[idx].icon_path.clone()?;
        let entry = self
            .textures
            .entry(path.clone())
            .or_insert_with(|| load_texture_from_png(ctx, &path, 38));
        entry.as_ref().map(|t| t.id())
    }

    fn item_cn<'a>(&'a self, item_id: &'a str) -> &'a str {
        self.catalog_map
            .get(item_id)
            .map(|&i| self.catalog[i].cn_name.as_str())
            .unwrap_or(item_id)
    }

    fn item_desc(&self, item_id: &str) -> &str {
        self.catalog_map
            .get(item_id)
            .map(|&i| self.catalog[i].desc.as_str())
            .unwrap_or("")
    }

    fn card_frame() -> egui::Frame {
        egui::Frame::none()
            .fill(CARD_BG)
            .stroke(egui::Stroke::new(1.0_f32, BORDER))
            .rounding(egui::Rounding::same(12.0))
            .inner_margin(egui::Margin::same(14.0))
    }

    fn primary_btn(text: &str) -> egui::Button<'_> {
        egui::Button::new(egui::RichText::new(text).color(egui::Color32::WHITE).strong())
            .fill(AMBER)
            .rounding(egui::Rounding::same(99.0))
    }

    fn pill_btn<'a>(text: &'a str, active: bool) -> egui::Button<'a> {
        let (bg, fg) = if active {
            (AMBER_SOFT, AMBER_TEXT)
        } else {
            (egui::Color32::from_rgb(0xF8, 0xF4, 0xEF), egui::Color32::from_rgb(0x4B, 0x3C, 0x30))
        };
        egui::Button::new(egui::RichText::new(text).color(fg).strong())
            .fill(bg)
            .rounding(egui::Rounding::same(99.0))
    }

    fn open_in_explorer(path: &PathBuf) {
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("explorer").arg(path).spawn();
        }
        #[cfg(not(windows))]
        {
            let _ = path;
        }
    }
}

impl eframe::App for CtwApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Left Sidebar
        egui::SidePanel::left("sidebar")
            .exact_width(196.0)
            .frame(
                egui::Frame::none()
                    .fill(CARD_BG)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER))
                    .inner_margin(egui::Margin::symmetric(12.0, 14.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("CTW-ZHRust")
                            .size(18.0)
                            .strong()
                            .color(AMBER_TEXT),
                    );
                    egui::Frame::none()
                        .fill(AMBER_SOFT)
                        .rounding(egui::Rounding::same(99.0))
                        .inner_margin(egui::Margin::symmetric(6.0, 2.0))
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new("v2.0").size(11.0).color(AMBER_TEXT));
                        });
                });
                ui.label(
                    egui::RichText::new("纯原生 Rust · 零 WebView")
                        .size(11.0)
                        .color(egui::Color32::from_rgb(0x9C, 0x86, 0x73)),
                );
                ui.add_space(16.0);

                let nav_items = [
                    (Page::Overview, "总览与注释"),
                    (Page::ExpLevels, "经验与等级"),
                    (Page::WorkerSkills, "矮人与技能"),
                    (Page::Multipliers, "采集 / 掉落 / 合成"),
                    (Page::BackpackRewards, "背包与奖励 / 世界"),
                    (Page::SaveEditor, "存档背包直改"),
                    (Page::Dwarves, "矮人装备面板"),
                ];
                for (p, label) in nav_items {
                    let active = self.page == p;
                    let fill = if active { AMBER_SOFT } else { egui::Color32::TRANSPARENT };
                    let fg = if active { AMBER_TEXT } else { egui::Color32::from_rgb(0x4B, 0x3C, 0x30) };
                    let btn = egui::Button::new(egui::RichText::new(label).size(13.5).color(fg).strong())
                        .fill(fill)
                        .stroke(egui::Stroke::NONE)
                        .rounding(egui::Rounding::same(10.0))
                        .min_size(egui::vec2(ui.available_width(), 36.0));
                    if ui.add(btn).clicked() {
                        self.page = p;
                    }
                    ui.add_space(3.0);
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new("MITNC-1.0 · 系统自带字体")
                            .size(10.5)
                            .color(egui::Color32::from_rgb(0xA8, 0x94, 0x84)),
                    );
                    ui.label(
                        egui::RichText::new("qiqiangyushi / ctw-zh-studio")
                            .size(10.5)
                            .color(egui::Color32::from_rgb(0x9C, 0x86, 0x73)),
                    );
                });
            });

        // Top Bar
        egui::TopBottomPanel::top("topbar")
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(0xFF, 0xF7, 0xF0))
                    .stroke(egui::Stroke::new(1.0_f32, BORDER))
                    .inner_margin(egui::Margin::symmetric(16.0, 10.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("游戏目录").strong());
                    let cur_label = self
                        .installs
                        .get(self.selected_install)
                        .map(|i| i.display_text())
                        .or_else(|| self.game_dir.as_ref().map(|p| p.display().to_string()))
                        .unwrap_or_else(|| "未选择游戏目录".to_string());

                    let mut pick_idx: Option<usize> = None;
                    egui::ComboBox::from_id_salt("game_dir_combo")
                        .width(440.0)
                        .selected_text(cur_label)
                        .show_ui(ui, |ui| {
                            for (i, inst) in self.installs.iter().enumerate() {
                                if ui
                                    .selectable_label(i == self.selected_install, inst.display_text())
                                    .clicked()
                                {
                                    pick_idx = Some(i);
                                }
                            }
                        });
                    if let Some(i) = pick_idx {
                        self.selected_install = i;
                        let p = self.installs[i].path.clone();
                        self.select_game(p);
                    }

                    if ui.add(Self::pill_btn("深度扫描", false)).clicked() {
                        self.rescan_games(true);
                    }
                    if ui.add(Self::pill_btn("手动选择", false)).clicked() {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            if let Some(inst) = inspect_install(&folder, "手动") {
                                self.installs.insert(0, inst);
                                self.selected_install = 0;
                                self.select_game(folder);
                            } else {
                                self.log("所选目录不是有效的《打造世界》目录（需含 CraftWorld.exe 与 data/ 或 main.pak）。");
                            }
                        }
                    }
                    if ui.add(Self::pill_btn("打开目录", false)).clicked() {
                        if let Some(ref p) = self.game_dir {
                            Self::open_in_explorer(p);
                        }
                    }
                });
            });

        // Bottom Status Bar
        egui::TopBottomPanel::bottom("statusbar")
            .frame(
                egui::Frame::none()
                    .fill(CARD_BG)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER))
                    .inner_margin(egui::Margin::symmetric(16.0, 6.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let msg = if self.toast.is_empty() {
                        "提示：修改前均自动备份至 data_backup_orig / .ctwzh_orig".to_string()
                    } else {
                        self.toast.clone()
                    };
                    ui.label(egui::RichText::new(msg).size(12.0));
                });
            });

        // Main Content
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(0xFF, 0xF7, 0xF0))
                    .inner_margin(egui::Margin::same(14.0)),
            )
            .show(ctx, |ui| match self.page {
                Page::Overview => self.draw_overview(ui),
                Page::ExpLevels => self.draw_exp_levels(ui),
                Page::WorkerSkills => self.draw_worker_skills(ui),
                Page::Multipliers => self.draw_multipliers(ui),
                Page::BackpackRewards => self.draw_backpack_rewards(ui, ctx),
                Page::SaveEditor => self.draw_save_editor(ui, ctx),
                Page::Dwarves => self.draw_dwarves(ui, ctx),
            });
    }
}

impl CtwApp {
    fn draw_overview(&mut self, ui: &mut egui::Ui) {
        ui.heading("总览与中文注释");
        ui.add_space(6.0);

        Self::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(ref p) = self.game_dir {
                ui.label(egui::RichText::new(format!("当前游戏目录：{}", p.display())).strong());
                let has_data = p.join("data").is_dir();
                let has_pak = p.join("main.pak").is_file();
                let has_bak = p.join("data_backup_orig").is_dir();
                ui.label(format!(
                    "状态：{}  |  备份：{}  |  已识别本地物品：{} 件",
                    if has_data { "散装 data/" } else if has_pak { "打包 main.pak" } else { "未知" },
                    if has_bak { "已创建 data_backup_orig" } else { "首次修改时自动创建" },
                    self.catalog.len()
                ));
            } else {
                ui.label("请先在顶部选择《打造世界》安装目录。");
            }

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add(Self::primary_btn("① 一键添加中文注释 + 汉化俄文")).clicked() {
                    if let Some(p) = self.game_dir.clone() {
                        let mut l = Vec::new();
                        match run_annotation_pipeline(&p, &mut l) {
                            Ok(_) => {
                                for m in l { self.log(m); }
                                self.reload_tweaker_values();
                            }
                            Err(e) => self.log(format!("[错误] {e}")),
                        }
                    }
                }
                if ui.add(Self::pill_btn("解包 main.pak", false)).clicked() {
                    if let Some(p) = self.game_dir.clone() {
                        let mut l = Vec::new();
                        match unpack_main_pak(&p, &mut l) {
                            Ok(()) => {
                                for m in l { self.log(m); }
                                self.select_game(p);
                            }
                            Err(e) => self.log(format!("[提示] {e}")),
                        }
                    }
                }
                if ui.add(Self::pill_btn("写入 MD 说明", false)).clicked() {
                    if let Some(p) = self.game_dir.clone() {
                        let mut l = Vec::new();
                        copy_docs_to_game(&p, &mut l);
                        for m in l { self.log(m); }
                    }
                }
                if ui.add(Self::pill_btn("一键还原原版", false)).clicked() {
                    if let Some(p) = self.game_dir.clone() {
                        let mut l = Vec::new();
                        match restore_all_backups(&p, &mut l) {
                            Ok(_) => {
                                for m in l { self.log(m); }
                                self.reload_tweaker_values();
                            }
                            Err(e) => self.log(format!("[错误] {e}")),
                        }
                    }
                }
            });
        });

        ui.add_space(10.0);
        Self::card_frame().show(ui, |ui| {
            ui.label(egui::RichText::new("执行日志").strong());
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .max_height(ui.available_height() - 10.0)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for line in &self.logs {
                        ui.label(line);
                    }
                });
        });
    }

    fn draw_exp_levels(&mut self, ui: &mut egui::Ui) {
        ui.heading("经验与等级");
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            Self::card_frame().show(&mut cols[0], |ui| {
                ui.label(egui::RichText::new("行为经验 (data/exp.xml)").strong());
                ui.add_space(6.0);
                egui::Grid::new("exp_grid").num_columns(3).spacing([8.0, 6.0]).show(ui, |ui| {
                    ui.label("行为");
                    ui.label("首次经验");
                    ui.label("重复经验");
                    ui.end_row();
                    for (cmd, lbl) in EXP_ITEMS {
                        let entry = self
                            .exp_vals
                            .entry(cmd.to_string())
                            .or_insert_with(|| ("0".to_string(), "0".to_string()));
                        ui.label(*lbl);
                        ui.add(egui::TextEdit::singleline(&mut entry.0).desired_width(80.0));
                        ui.add(egui::TextEdit::singleline(&mut entry.1).desired_width(80.0));
                        ui.end_row();
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label("一键乘倍：");
                    for m in [2.0f32, 5.0, 10.0] {
                        if ui.add(Self::pill_btn(&format!("×{}", m as u32), false)).clicked() {
                            for (_, (f, v)) in self.exp_vals.iter_mut() {
                                if let Ok(n) = f.parse::<f32>() { *f = ((n * m).round() as u64).to_string(); }
                                if let Ok(n) = v.parse::<f32>() { *v = ((n * m).round() as u64).to_string(); }
                            }
                        }
                    }
                });
                ui.add_space(8.0);
                if ui.add(Self::primary_btn("保存 exp.xml")).clicked() {
                    if let Some(ref p) = self.game_dir.clone() {
                        match save_exp(p, &self.exp_vals) {
                            Ok(()) => self.log("已保存 data/exp.xml。"),
                            Err(e) => self.log(format!("[错误] {e}")),
                        }
                    }
                }
            });

            Self::card_frame().show(&mut cols[1], |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("升级经验曲线 (char_levels.txt)").strong());
                    if ui.add(Self::pill_btn("2~15级平缓预设", false)).clicked() {
                        for row in self.levels.iter_mut() {
                            if let Some((_, v)) = FAST_LEVELS_2_15.iter().find(|(lv, _)| *lv == row.0) {
                                row.1 = (*v).to_string();
                            }
                        }
                        self.log("已填充 2~15 级平缓预设，点击保存生效。");
                    }
                    if ui.add(Self::primary_btn("保存曲线")).clicked() {
                        if let Some(ref p) = self.game_dir.clone() {
                            match save_levels(p, &self.levels) {
                                Ok(()) => self.log("已保存 data/char_levels.txt。"),
                                Err(e) => self.log(format!("[错误] {e}")),
                            }
                        }
                    }
                });
                ui.add_space(6.0);
                egui::ScrollArea::vertical().max_height(480.0).show(ui, |ui| {
                    egui::Grid::new("lv_grid").num_columns(3).spacing([10.0, 4.0]).show(ui, |ui| {
                        ui.label(egui::RichText::new("等级").strong());
                        ui.label(egui::RichText::new("所需经验").strong());
                        ui.label(egui::RichText::new("系数").strong());
                        ui.end_row();
                        for (lv, exp, coef) in self.levels.iter_mut() {
                            ui.label(format!("{lv}"));
                            ui.add(egui::TextEdit::singleline(exp).desired_width(140.0));
                            ui.label(coef.as_str());
                            ui.end_row();
                        }
                    });
                });
            });
        });
    }

    fn draw_worker_skills(&mut self, ui: &mut egui::Ui) {
        ui.heading("矮人属性与技能倍率");
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            Self::card_frame().show(&mut cols[0], |ui| {
                ui.label(egui::RichText::new("矮人基础属性 (creatures.xml → worker)").strong());
                ui.add_space(6.0);
                egui::Grid::new("worker_grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    for (k, lbl) in WORKER_PARAMS {
                        let v = self.worker_vals.entry(k.to_string()).or_default();
                        ui.label(format!("{lbl} ({k})"));
                        ui.add(egui::TextEdit::singleline(v).desired_width(120.0));
                        ui.end_row();
                    }
                });
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("提示：行走/爬墙/爬梯速度建议 <= 原版 2 倍，过高易卡墙或卡梯子。")
                        .color(egui::Color32::from_rgb(0xB4, 0x53, 0x09)),
                );
                ui.add_space(8.0);
                if ui.add(Self::primary_btn("保存矮人属性")).clicked() {
                    if let Some(ref p) = self.game_dir.clone() {
                        match save_worker(p, &self.worker_vals) {
                            Ok(()) => self.log("已保存 creatures.xml 的 worker 属性。"),
                            Err(e) => self.log(format!("[错误] {e}")),
                        }
                    }
                }
            });

            Self::card_frame().show(&mut cols[1], |ui| {
                ui.label(egui::RichText::new("14 项技能倍率 (lang/Chinese/data/skills.xml)").strong());
                ui.add_space(6.0);
                egui::Grid::new("skills_grid").num_columns(4).spacing([8.0, 6.0]).show(ui, |ui| {
                    for (i, (k, lbl)) in SKILL_KEYS.iter().enumerate() {
                        let v = self.skill_vals.entry(k.to_string()).or_default();
                        ui.label(format!("{lbl}"));
                        ui.add(egui::TextEdit::singleline(v).desired_width(64.0));
                        if i % 2 == 1 {
                            ui.end_row();
                        }
                    }
                });
                ui.add_space(10.0);
                if ui.add(Self::primary_btn("保存技能倍率")).clicked() {
                    if let Some(ref p) = self.game_dir.clone() {
                        match save_skills(p, &self.skill_vals) {
                            Ok(()) => self.log("已保存 skills.xml 技能倍率。"),
                            Err(e) => self.log(format!("[错误] {e}")),
                        }
                    }
                }
            });
        });
    }

    fn draw_multipliers(&mut self, ui: &mut egui::Ui) {
        ui.heading("全局采集 / 掉落 / 合成 / 难度");
        ui.add_space(6.0);

        Self::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new("全局一键倍率（始终基于 data_backup_orig 重算，不滚雪球且保留中文注释）").strong());
            ui.add_space(8.0);
            egui::Grid::new("mul_grid").num_columns(3).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label("挖掘速度倍率（extract 除以倍率）");
                ui.add(egui::TextEdit::singleline(&mut self.mul_extract).desired_width(80.0));
                ui.label("1=原版，2=快2倍，5=秒挖");
                ui.end_row();

                ui.label("方块/矿石掉落倍率（blocks*.xml）");
                ui.add(egui::TextEdit::singleline(&mut self.mul_bdrop).desired_width(80.0));
                ui.label("1=原版，2=双倍掉落");
                ui.end_row();

                ui.label("打怪/小动物掉落倍率（creatures*.xml）");
                ui.add(egui::TextEdit::singleline(&mut self.mul_cdrop).desired_width(80.0));
                ui.label("1=原版，2=双倍掉落");
                ui.end_row();

                ui.label("合成产出倍率（recipes*.xml）");
                ui.add(egui::TextEdit::singleline(&mut self.mul_recipe).desired_width(80.0));
                ui.label("1=原版，2=双倍产出");
                ui.end_row();
            });
            ui.add_space(10.0);
            if ui.add(Self::primary_btn("应用以上倍率到主文件 + 全部 DLC 分文件")).clicked() {
                if let Some(ref p) = self.game_dir.clone() {
                    let me = self.mul_extract.parse::<f32>().unwrap_or(1.0).max(0.01);
                    let mb = self.mul_bdrop.parse::<f32>().unwrap_or(1.0).max(0.01);
                    let mc = self.mul_cdrop.parse::<f32>().unwrap_or(1.0).max(0.01);
                    let mr = self.mul_recipe.parse::<f32>().unwrap_or(1.0).max(0.01);
                    let mut l = Vec::new();
                    match apply_multipliers(p, me, mb, mc, mr, &mut l) {
                        Ok(()) => { for m in l { self.log(m); } }
                        Err(e) => self.log(format!("[错误] {e}")),
                    }
                }
            }
        });

        ui.add_space(10.0);
        Self::card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new("难度倍率表 (data/difficulty.csv)").strong());
            ui.add_space(6.0);
            egui::Grid::new("diff_grid").num_columns(3).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label("难度档位");
                ui.label("怪物伤害倍率");
                ui.label("怪物生命倍率");
                ui.end_row();
                for (i, row) in self.diff_rows.iter_mut().enumerate() {
                    let lbl = DIFF_LABELS.get(i).copied().unwrap_or("?");
                    ui.label(lbl);
                    ui.add(egui::TextEdit::singleline(&mut row.0).desired_width(90.0));
                    ui.add(egui::TextEdit::singleline(&mut row.1).desired_width(90.0));
                    ui.end_row();
                }
            });
            ui.add_space(8.0);
            if ui.add(Self::primary_btn("保存难度倍率")).clicked() {
                if let Some(ref p) = self.game_dir.clone() {
                    match save_difficulty(p, &self.diff_rows) {
                        Ok(()) => self.log("已保存 difficulty.csv。"),
                        Err(e) => self.log(format!("[错误] {e}")),
                    }
                }
            }
        });
    }

    fn draw_backpack_rewards(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading("背包与奖励 / 世界参数");
        ui.add_space(4.0);
        ui.columns(2, |cols| {
            // Left: starting items, quest award, world params
            egui::ScrollArea::vertical().id_salt("bp_left_scroll").show(&mut cols[0], |ui| {
                Self::card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("开局自带道具（新开档）").strong());
                        if ui.add(Self::pill_btn("+9999金币", false)).clicked() {
                            if let Some(x) = self.start_items.iter_mut().find(|(n, _)| n == "money") {
                                x.1 = 9999;
                            } else {
                                self.start_items.insert(0, ("money".to_string(), 9999));
                            }
                        }
                        if ui.add(Self::primary_btn("保存开局")).clicked() {
                            if let Some(ref p) = self.game_dir.clone() {
                                match save_starting_items(p, &self.start_items) {
                                    Ok(()) => self.log("已保存开局自带道具。"),
                                    Err(e) => self.log(format!("[错误] {e}")),
                                }
                            }
                        }
                    });
                    self.draw_item_list_editor(ui, ctx, true);
                });

                ui.add_space(8.0);
                Self::card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.qa_enabled, "砍树任务奖励（旧存档有效）");
                        if ui.add(Self::primary_btn("保存任务奖励")).clicked() {
                            if let Some(ref p) = self.game_dir.clone() {
                                match save_quest_award(p, self.qa_enabled, &self.qa_exp, &self.qa_items) {
                                    Ok(()) => self.log("已保存砍树任务奖励。"),
                                    Err(e) => self.log(format!("[错误] {e}")),
                                }
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("奖励经验：");
                        ui.add(egui::TextEdit::singleline(&mut self.qa_exp).desired_width(110.0));
                        if ui.add(Self::pill_btn("清空物品", false)).clicked() {
                            self.qa_items.clear();
                        }
                    });
                    self.draw_item_list_editor(ui, ctx, false);
                });

                ui.add_space(8.0);
                Self::card_frame().show(ui, |ui| {
                    ui.label(egui::RichText::new("常用世界参数 (world.xml)").strong());
                    egui::Grid::new("world_grid").num_columns(4).spacing([6.0, 4.0]).show(ui, |ui| {
                        for (i, (k, lbl)) in WORLD_PARAMS.iter().enumerate() {
                            let v = self.world_vals.entry(k.to_string()).or_default();
                            ui.label(*lbl);
                            ui.add(egui::TextEdit::singleline(v).desired_width(64.0));
                            if i % 2 == 1 {
                                ui.end_row();
                            }
                        }
                    });
                    ui.add_space(6.0);
                    if ui.add(Self::primary_btn("保存世界参数")).clicked() {
                        if let Some(ref p) = self.game_dir.clone() {
                            match save_world(p, &self.world_vals) {
                                Ok(()) => self.log("已保存 world.xml 参数。"),
                                Err(e) => self.log(format!("[错误] {e}")),
                            }
                        }
                    }
                });
            });

            // Right: visual game-style item backpack
            Self::card_frame().show(&mut cols[1], |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("添加到：").strong());
                    ui.selectable_value(&mut self.bp_target, BpTarget::Quest, "砍树任务奖励");
                    ui.selectable_value(&mut self.bp_target, BpTarget::Start, "开局自带道具");
                });
                ui.horizontal(|ui| {
                    ui.label("搜索：");
                    let resp = ui.add(egui::TextEdit::singleline(&mut self.bp_search).desired_width(220.0));
                    if resp.changed() {
                        self.bp_page = 0;
                    }
                    if ui.add(Self::pill_btn("清空", false)).clicked() {
                        self.bp_search.clear();
                        self.bp_page = 0;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    for &(cid, clbl) in CATEGORIES {
                        if ui.add(Self::pill_btn(clbl, self.bp_cat == cid)).clicked() {
                            self.bp_cat = cid;
                            self.bp_page = 0;
                        }
                    }
                });

                let kw = self.bp_search.trim().to_lowercase();
                let filtered: Vec<String> = self
                    .catalog
                    .iter()
                    .filter(|e| self.bp_cat == "all" || e.category == self.bp_cat)
                    .filter(|e| {
                        kw.is_empty()
                            || e.cn_name.to_lowercase().contains(&kw)
                            || e.item_id.to_lowercase().contains(&kw)
                    })
                    .map(|e| e.item_id.clone())
                    .collect();

                let page_size = 24usize;
                let total_pages = (filtered.len() + page_size - 1).max(1) / page_size.max(1);
                let total_pages = total_pages.max(1);
                if self.bp_page >= total_pages {
                    self.bp_page = total_pages - 1;
                }
                let slice_start = self.bp_page * page_size;
                let slice_end = (slice_start + page_size).min(filtered.len());
                let page_ids: Vec<String> = if slice_start < filtered.len() {
                    filtered[slice_start..slice_end].to_vec()
                } else {
                    Vec::new()
                };

                egui::ScrollArea::vertical()
                    .id_salt("bp_grid_scroll")
                    .max_height((ui.available_height() - 80.0).max(200.0))
                    .show(ui, |ui| {
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgb(0x23, 0x27, 0x2F))
                            .rounding(egui::Rounding::same(10.0))
                            .inner_margin(egui::Margin::same(8.0))
                            .show(ui, |ui| {
                                let cols_n = 4usize;
                                let mut clicked_id = None;
                                let mut double_id = None;
                                egui::Grid::new("bp_icons_grid").spacing([6.0, 6.0]).show(ui, |ui| {
                                    for (i, id) in page_ids.iter().enumerate() {
                                        let is_sel = self.bp_selected.as_deref() == Some(id.as_str());
                                        let tex = self.get_icon(ctx, id);
                                        let cn = self.item_cn(id).to_string();
                                        let desc = self.item_desc(id).to_string();
                                        let short: String = if cn.chars().count() > 6 {
                                            format!("{}…", cn.chars().take(6).collect::<String>())
                                        } else {
                                            cn.clone()
                                        };
                                        let frame_resp = egui::Frame::none()
                                            .fill(if is_sel { SLOT_SEL } else { SLOT_BG })
                                            .stroke(egui::Stroke::new(
                                                if is_sel { 1.5_f32 } else { 1.0_f32 },
                                                if is_sel { AMBER } else { egui::Color32::from_rgb(0x4B, 0x52, 0x60) },
                                            ))
                                            .rounding(egui::Rounding::same(8.0))
                                            .inner_margin(egui::Margin::same(6.0))
                                            .show(ui, |ui| {
                                                ui.set_min_size(egui::vec2(96.0, 68.0));
                                                ui.vertical_centered(|ui| {
                                                    if let Some(tid) = tex {
                                                        ui.add(egui::Image::new((tid, egui::vec2(36.0, 36.0))));
                                                    } else {
                                                        ui.label(egui::RichText::new("?").size(22.0).color(egui::Color32::GRAY));
                                                    }
                                                    ui.label(egui::RichText::new(short).size(11.0).color(egui::Color32::WHITE));
                                                });
                                            });
                                        let resp = frame_resp.response.interact(egui::Sense::click());
                                        if resp.clicked() {
                                            clicked_id = Some(id.clone());
                                        }
                                        if resp.double_clicked() {
                                            double_id = Some(id.clone());
                                        }
                                        resp.on_hover_text(if desc.is_empty() {
                                            format!("{cn} ({id})")
                                        } else {
                                            format!("{cn} ({id})\n{desc}")
                                        });
                                        if i % cols_n == cols_n - 1 {
                                            ui.end_row();
                                        }
                                    }
                                });
                                if let Some(id) = clicked_id {
                                    self.bp_selected = Some(id);
                                }
                                if let Some(id) = double_id {
                                    self.add_bp_item(&id);
                                }
                            });
                    });

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.add(Self::pill_btn("◀ 上一页", false)).clicked() && self.bp_page > 0 {
                        self.bp_page -= 1;
                    }
                    ui.label(format!("第 {}/{} 页（共 {} 件）", self.bp_page + 1, total_pages, filtered.len()));
                    if ui.add(Self::pill_btn("下一页 ▶", false)).clicked() && self.bp_page + 1 < total_pages {
                        self.bp_page += 1;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("数量：");
                    ui.add(egui::TextEdit::singleline(&mut self.bp_qty).desired_width(56.0));
                    for q in [1, 10, 99] {
                        if ui.add(Self::pill_btn(&q.to_string(), false)).clicked() {
                            self.bp_qty = q.to_string();
                        }
                    }
                    if ui.add(Self::primary_btn("添加选中")).clicked() {
                        if let Some(id) = self.bp_selected.clone() {
                            self.add_bp_item(&id);
                        }
                    }
                });
            });
        });
    }

    fn add_bp_item(&mut self, item_id: &str) {
        let q = self.bp_qty.trim().parse::<u32>().unwrap_or(1).max(1);
        let list = match self.bp_target {
            BpTarget::Quest => &mut self.qa_items,
            BpTarget::Start => &mut self.start_items,
        };
        if let Some(x) = list.iter_mut().find(|(n, _)| n == item_id) {
            x.1 = x.1.saturating_add(q);
        } else {
            list.push((item_id.to_string(), q));
        }
        let cn = self.item_cn(item_id).to_string();
        self.log(format!("已添加 {cn} ×{q}（点击保存生效）"));
    }

    fn draw_item_list_editor(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, is_start: bool) {
        let ids_copy: Vec<(String, u32)> = if is_start {
            self.start_items.clone()
        } else {
            self.qa_items.clone()
        };
        if ids_copy.is_empty() {
            ui.label(egui::RichText::new("（为空——双击右侧背包图标添加）").color(egui::Color32::GRAY));
            return;
        }
        let mut action: Option<(usize, i32, bool)> = None;
        for (i, (id, qty)) in ids_copy.iter().enumerate() {
            let tex = self.get_icon(ctx, id);
            let cn = self.item_cn(id).to_string();
            ui.horizontal(|ui| {
                if let Some(tid) = tex {
                    ui.add(egui::Image::new((tid, egui::vec2(22.0, 22.0))));
                }
                ui.label(cn);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("删").clicked() { action = Some((i, 0, true)); }
                    if ui.small_button("+10").clicked() { action = Some((i, 10, false)); }
                    if ui.small_button("+").clicked() { action = Some((i, 1, false)); }
                    ui.label(egui::RichText::new(format!("×{qty}")).strong());
                    if ui.small_button("-").clicked() { action = Some((i, -1, false)); }
                });
            });
        }
        if let Some((i, delta, remove)) = action {
            let list = if is_start { &mut self.start_items } else { &mut self.qa_items };
            if remove {
                list.remove(i);
            } else {
                let nq = (list[i].1 as i64 + delta as i64).max(0) as u32;
                if nq == 0 {
                    list.remove(i);
                } else {
                    list[i].1 = nq;
                }
            }
        }
    }

    fn draw_save_editor(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading("存档背包直改");
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            let cur = self
                .saves
                .get(self.selected_save)
                .map(|s| s.display_text())
                .unwrap_or_else(|| "未找到存档".to_string());
            let mut pick = None;
            egui::ComboBox::from_id_salt("sav_combo")
                .width(460.0)
                .selected_text(cur)
                .show_ui(ui, |ui| {
                    for (i, s) in self.saves.iter().enumerate() {
                        if ui.selectable_label(i == self.selected_save, s.display_text()).clicked() {
                            pick = Some(i);
                        }
                    }
                });
            if let Some(i) = pick {
                self.selected_save = i;
                let p = self.saves[i].path.clone();
                self.load_save(p);
            }
            if ui.add(Self::pill_btn("刷新", false)).clicked() { self.refresh_saves(); }
            if ui.add(Self::pill_btn("打开存档目录", false)).clicked() {
                Self::open_in_explorer(&default_saves_root());
            }
            if ui.add(Self::pill_btn("还原此存档", false)).clicked() {
                if let Some(p) = self.sav_path.clone() {
                    match restore_save_backup(&p) {
                        Ok(true) => {
                            self.log("已从 .ctwzh_orig 还原存档。");
                            self.refresh_saves();
                        }
                        Ok(false) => self.log("该存档暂无 .ctwzh_orig 备份。"),
                        Err(e) => self.log(format!("[错误] {e}")),
                    }
                }
            }
        });

        ui.horizontal_wrapped(|ui| {
            if ui.checkbox(&mut self.sav_only_owned, "仅显示有库存 (>0)").changed() {
                self.sav_page = 0;
            }
            ui.label("搜索：");
            if ui.add(egui::TextEdit::singleline(&mut self.sav_search).desired_width(170.0)).changed() {
                self.sav_page = 0;
            }
            for &(cid, clbl) in CATEGORIES {
                if ui.add(Self::pill_btn(clbl, self.sav_cat == cid)).clicked() {
                    self.sav_cat = cid;
                    self.sav_page = 0;
                }
            }
        });

        let kw = self.sav_search.trim().to_lowercase();
        let filtered: Vec<(String, u32)> = self
            .sav_records
            .iter()
            .filter_map(|r| {
                let eff = self.sav_pending.get(&r.item_id).copied().unwrap_or(r.count);
                if self.sav_only_owned && eff == 0 && !self.sav_pending.contains_key(&r.item_id) {
                    return None;
                }
                if self.sav_cat != "all" {
                    let ok = self
                        .catalog_map
                        .get(&r.item_id)
                        .map(|&i| self.catalog[i].category == self.sav_cat)
                        .unwrap_or(false);
                    if !ok {
                        return None;
                    }
                }
                if !kw.is_empty() {
                    let cn = self.item_cn(&r.item_id).to_lowercase();
                    if !cn.contains(&kw) && !r.item_id.to_lowercase().contains(&kw) {
                        return None;
                    }
                }
                Some((r.item_id.clone(), eff))
            })
            .collect();

        let page_size = 42usize;
        let total_pages = ((filtered.len() + page_size - 1) / page_size).max(1);
        if self.sav_page >= total_pages {
            self.sav_page = total_pages - 1;
        }
        let s0 = self.sav_page * page_size;
        let s1 = (s0 + page_size).min(filtered.len());
        let page_items = if s0 < filtered.len() { filtered[s0..s1].to_vec() } else { Vec::new() };

        egui::ScrollArea::vertical()
            .id_salt("sav_grid_scroll")
            .max_height((ui.available_height() - 96.0).max(200.0))
            .show(ui, |ui| {
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(0x23, 0x27, 0x2F))
                    .rounding(egui::Rounding::same(10.0))
                    .inner_margin(egui::Margin::same(10.0))
                    .show(ui, |ui| {
                        let cols_n = 7usize;
                        let mut clicked = None;
                        egui::Grid::new("sav_icons_grid").spacing([6.0, 6.0]).show(ui, |ui| {
                            for (i, (id, qty)) in page_items.iter().enumerate() {
                                let is_sel = self.sav_selected.as_deref() == Some(id.as_str());
                                let is_mod = self.sav_pending.contains_key(id);
                                let bg = if is_sel { SLOT_SEL } else if is_mod { SLOT_MOD } else { SLOT_BG };
                                let bd = if is_sel { AMBER } else if is_mod { egui::Color32::from_rgb(0xF5, 0x9E, 0x0B) } else { egui::Color32::from_rgb(0x4B, 0x52, 0x60) };
                                let tex = self.get_icon(ctx, id);
                                let cn = self.item_cn(id).to_string();
                                let short: String = if cn.chars().count() > 6 {
                                    format!("{}…", cn.chars().take(6).collect::<String>())
                                } else {
                                    cn.clone()
                                };
                                let fr = egui::Frame::none()
                                    .fill(bg)
                                    .stroke(egui::Stroke::new(if is_sel || is_mod { 1.5_f32 } else { 1.0_f32 }, bd))
                                    .rounding(egui::Rounding::same(8.0))
                                    .inner_margin(egui::Margin::same(6.0))
                                    .show(ui, |ui| {
                                        ui.set_min_size(egui::vec2(108.0, 82.0));
                                        ui.vertical_centered(|ui| {
                                            if let Some(tid) = tex {
                                                ui.add(egui::Image::new((tid, egui::vec2(34.0, 34.0))));
                                            } else {
                                                ui.label(egui::RichText::new("?").size(20.0).color(egui::Color32::GRAY));
                                            }
                                            ui.label(egui::RichText::new(short).size(11.0).color(egui::Color32::WHITE));
                                            let qc = if is_mod { egui::Color32::from_rgb(0xFD, 0xE0, 0x47) } else if *qty > 0 { egui::Color32::from_rgb(0x86, 0xEF, 0xAC) } else { egui::Color32::GRAY };
                                            ui.label(egui::RichText::new(format!("×{qty}")).size(11.5).strong().color(qc));
                                        });
                                    });
                                let resp = fr.response.interact(egui::Sense::click());
                                if resp.clicked() {
                                    clicked = Some((id.clone(), *qty));
                                }
                                resp.on_hover_text(format!("{cn} ({id})\n当前数量：{qty}"));
                                if i % cols_n == cols_n - 1 {
                                    ui.end_row();
                                }
                            }
                        });
                        if let Some((id, q)) = clicked {
                            self.sav_selected = Some(id);
                            self.sav_qty = q.to_string();
                        }
                    });
            });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.add(Self::pill_btn("◀ 上一页", false)).clicked() && self.sav_page > 0 { self.sav_page -= 1; }
            ui.label(format!("第 {}/{} 页（共 {} 项）", self.sav_page + 1, total_pages, filtered.len()));
            if ui.add(Self::pill_btn("下一页 ▶", false)).clicked() && self.sav_page + 1 < total_pages { self.sav_page += 1; }
        });

        Self::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                let lbl = self
                    .sav_selected
                    .as_deref()
                    .map(|id| format!("{} ({id})", self.item_cn(id)))
                    .unwrap_or_else(|| "点击上方物品图标修改".to_string());
                ui.label(egui::RichText::new(lbl).strong());
                ui.add(egui::TextEdit::singleline(&mut self.sav_qty).desired_width(88.0));
                for q in [0u32, 50, 99, 999, 9999] {
                    if ui.add(Self::pill_btn(&q.to_string(), false)).clicked() {
                        self.sav_qty = q.to_string();
                        self.stage_sav_qty();
                    }
                }
                if ui.add(Self::pill_btn("暂存", false)).clicked() {
                    self.stage_sav_qty();
                }
                ui.label(egui::RichText::new(format!("待保存: {}", self.sav_pending.len())).color(AMBER_TEXT));
                if ui.add(Self::primary_btn("保存修改到存档")).clicked() {
                    if let Some(p) = self.sav_path.clone() {
                        match save_inventory_changes(&p, &self.sav_pending) {
                            Ok(n) => {
                                self.log(format!("已写入存档 {}：修改 {n} 项（已保留 .ctwzh_orig 备份）。", p.display()));
                                self.refresh_saves();
                            }
                            Err(e) => self.log(format!("[错误] {e}")),
                        }
                    }
                }
            });
        });
    }

    fn stage_sav_qty(&mut self) {
        let Some(ref id) = self.sav_selected else {
            return;
        };
        let Ok(nq) = self.sav_qty.trim().parse::<u32>() else {
            self.log("请输入有效的非负整数数量。");
            return;
        };
        let orig = self
            .sav_records
            .iter()
            .find(|r| &r.item_id == id)
            .map(|r| r.count)
            .unwrap_or(0);
        if nq == orig {
            self.sav_pending.remove(id);
        } else {
            self.sav_pending.insert(id.clone(), nq);
        }
    }

    fn draw_dwarves(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading("矮人装备面板（纯只读检视 · 零存档风险）");
        ui.add_space(4.0);
        let male = self.dwarves.iter().filter(|d| d.creature_type == "worker").count();
        let female = self.dwarves.len().saturating_sub(male);
        ui.label(format!(
            "当前存档矮人：共 {} 名（男 {male} / 女 {female}）  |  说明：玩家可控矮人仅男/女 2 种，职业差异来自 14 种技能与装备。",
            self.dwarves.len()
        ));
        ui.add_space(6.0);

        ui.columns(2, |cols| {
            Self::card_frame().show(&mut cols[0], |ui| {
                ui.label(egui::RichText::new("矮人列表（点击切换）").strong());
                ui.add_space(4.0);
                egui::ScrollArea::vertical().max_height(480.0).show(ui, |ui| {
                    for (i, d) in self.dwarves.iter().enumerate() {
                        let sk: String = d
                            .skills
                            .iter()
                            .map(|s| skill_cn(s))
                            .collect::<Vec<_>>()
                            .join("、");
                        let sk = if sk.is_empty() { "无专精".to_string() } else { sk };
                        let txt = format!("#{:02} {} — {}", d.index, d.gender_cn, sk);
                        if ui.selectable_label(i == self.selected_dwarf, txt).clicked() {
                            self.selected_dwarf = i;
                        }
                    }
                });
            });

            egui::Frame::none()
                .fill(egui::Color32::from_rgb(0x23, 0x27, 0x2F))
                .rounding(egui::Rounding::same(12.0))
                .inner_margin(egui::Margin::same(14.0))
                .show(&mut cols[1], |ui| {
                    let Some(d) = self.dwarves.get(self.selected_dwarf).cloned() else {
                        ui.label(egui::RichText::new("未检测到玩家矮人").color(egui::Color32::GRAY));
                        return;
                    };
                    let sk: String = d.skills.iter().map(|s| skill_cn(s)).collect::<Vec<_>>().join("、");
                    let sk = if sk.is_empty() { "无专精".to_string() } else { sk };
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            for (idx, lbl) in [(0, "头盔"), (1, "护甲"), (2, "靴子"), (3, "副手")] {
                                self.draw_equip_slot(ui, ctx, lbl, &d.slots_primary[idx], 106.0);
                            }
                        });
                        ui.add_space(10.0);
                        ui.vertical_centered(|ui| {
                            let sym = if d.creature_type == "worker" { "♂" } else { "♀" };
                            let col = if d.creature_type == "worker" {
                                egui::Color32::from_rgb(0x60, 0xA5, 0xFA)
                            } else {
                                egui::Color32::from_rgb(0xF4, 0x72, 0xB6)
                            };
                            ui.add_space(24.0);
                            ui.label(egui::RichText::new(sym).size(52.0).color(col).strong());
                            ui.label(egui::RichText::new(format!("#{:02} {}", d.index, d.gender_cn)).size(16.0).color(egui::Color32::WHITE).strong());
                            ui.label(egui::RichText::new(format!("({})", d.creature_type)).size(11.0).color(egui::Color32::GRAY));
                            ui.add_space(12.0);
                            ui.label(egui::RichText::new(format!("生命 {:.1}   饱食 {:.1}", d.hp, d.satiety)).color(egui::Color32::from_rgb(0x86, 0xEF, 0xAC)).strong());
                            ui.add_space(8.0);
                            ui.label(egui::RichText::new(format!("技能：{sk}")).color(egui::Color32::from_rgb(0xFD, 0xE0, 0x47)).strong());
                        });
                        ui.add_space(10.0);
                        ui.vertical(|ui| {
                            for (idx, lbl) in [(4, "备用"), (5, "挂件"), (6, "工具"), (7, "主手")] {
                                self.draw_equip_slot(ui, ctx, lbl, &d.slots_primary[idx], 106.0);
                            }
                        });
                    });
                    ui.add_space(10.0);
                    ui.label(egui::RichText::new("备用武器 / 额外装备栏 (8~15)").color(egui::Color32::LIGHT_GRAY).size(12.0));
                    ui.horizontal_wrapped(|ui| {
                        for (i, id) in d.slots_secondary.iter().enumerate() {
                            self.draw_equip_slot(ui, ctx, &format!("槽{}", i + 8), id, 74.0);
                        }
                    });
                });
        });
    }

    fn draw_equip_slot(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, title: &str, item_id: &str, w: f32) {
        let tex = if item_id.is_empty() { None } else { self.get_icon(ctx, item_id) };
        let cn = if item_id.is_empty() { "（空）".to_string() } else { self.item_cn(item_id).to_string() };
        let short: String = if cn.chars().count() > 6 { format!("{}…", cn.chars().take(6).collect::<String>()) } else { cn.clone() };
        let fr = egui::Frame::none()
            .fill(SLOT_BG)
            .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x52, 0x5A, 0x6A)))
            .rounding(egui::Rounding::same(8.0))
            .inner_margin(egui::Margin::same(5.0))
            .show(ui, |ui| {
                ui.set_min_size(egui::vec2(w, 68.0));
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new(title).size(10.0).color(egui::Color32::GRAY));
                    if let Some(tid) = tex {
                        ui.add(egui::Image::new((tid, egui::vec2(30.0, 30.0))));
                    } else if !item_id.is_empty() {
                        ui.label(egui::RichText::new("?").color(egui::Color32::GRAY));
                    }
                    ui.label(egui::RichText::new(short).size(10.5).color(egui::Color32::WHITE));
                });
            });
        if !item_id.is_empty() {
            fr.response.on_hover_text(format!("{title}：{cn} ({item_id})"));
        }
    }
}
