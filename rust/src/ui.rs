use std::collections::HashMap;
use std::path::PathBuf;

use eframe::egui;

use ctw_core::annotator::{copy_docs_to_game, run_annotation_pipeline, skill_cn};
use ctw_core::catalog::{load_texture_from_png, ItemEntry, CATEGORIES};
use ctw_core::drops::{DropKind, DropTarget};
use ctw_core::extras::{
    list_component_files, list_lua_scripts, load_tech_trees_lang, read_tech_params, CompField,
    TechParams, TechTreeFile,
};
use ctw_core::help::{format_ai_ref, page_meta};
use ctw_core::index::{load_or_build_core_index, load_or_build_drop_index, rebuild_full_index};
use ctw_core::items_mod::{load_bind_entries, load_item_mods, BindEntry, ItemModEntry};
use ctw_core::profile::{
    apply_profile_to_game, capture_profile_from_game, load_profile, save_profile, ModProfile,
};
use ctw_core::save_ed::{
    default_saves_root, parse_save_dwarves, parse_save_inventory, restore_save_backup,
    save_inventory_changes, scan_save_files, DwarfRecord, SaveFileInfo, SaveItemRecord,
};
use ctw_core::scanner::{
    inspect_install, restore_all_backups, scan_game_installs, unpack_main_pak, GameInstall,
};
use ctw_core::tweaker::{
    append_levels_strict, apply_comfort_preset_all, apply_craft_speed, apply_multipliers,
    detect_applied_multipliers_hint, fix_levels_strict,
    generate_increasing_curve, read_craft_speed_settings, read_difficulty, read_exp,
    read_levels, read_levels_backup, read_magic_spells, read_magic_spells_backup,
    read_mportal_decrease_time, read_quest_award, read_skills, read_skills_backup,
    read_starting_items, read_worker, read_worker_backup, read_world, restore_craft_speed,
    restore_magic_from_backup, save_difficulty, save_exp, save_levels, save_magic_spells,
    save_mportal_decrease_time, save_quest_award, save_skills, save_starting_items,
    save_heroes, save_worker, save_world, scale_levels_strict, validate_levels_strict, zero_all_spell_mana, MagicSpellEntry,
    DIFF_LABELS, EXP_ITEMS, FAST_LEVELS_2_15, SKILL_KEYS, WORKER_PARAMS, WORLD_PARAMS,
};
use std::sync::mpsc::Receiver;
use ctw_core::i18n::{strings, Lang};
use ctw_core::workshop::{
    export_workshop_mod, WorkshopExportOptions, WorkshopPreset,
};
use ctw_core::xml_browser::{
    list_data_xml_files, parse_xml_doc, read_xml_raw, XmlBackupInfo, XmlDoc, XmlFileInfo,
};
use crate::bridge::BridgeHandle;
use crate::updater::{apply_downloaded_update, build_exe_url, check_latest_async, download_exe_async, open_url, DownloadMsg, UpdateResult, MIRRORS, RELEASES_URL, REPO_URL};
use crate::{
    apply_palette, apply_windows_titlebar, ensure_qa_stealth_hwnd, get_window_hwnd,
    resolve_palette, save_config, AppConfig, Palette, ThemeMode,
};

#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct UiRefEntry {
    pub r: String,
    pub kind: String,
    pub label: String,
    pub center: [f32; 2],
    pub size: [f32; 2],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Overview,
    ExpLevels,
    TechTree,
    WorkerSkills,
    Multipliers,
    DropsEditor,
    ItemsMod,
    BackpackRewards,
    Extras,
    SaveEditor,
    Dwarves,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BpTarget {
    Quest,
    Start,
}

pub struct CtwApp {
    pub(crate) cfg: AppConfig,
    pub(crate) pal: Palette,
    page: Page,
    show_page_help: bool,
    installs: Vec<GameInstall>,
    selected_install: usize,
    pub(crate) game_dir: Option<PathBuf>,
    logs: Vec<String>,
    toast: String,

    // Catalog & textures (lazy GPU upload!)
    pub(crate) catalog: Vec<ItemEntry>,
    catalog_map: HashMap<String, usize>,
    textures: HashMap<PathBuf, Option<egui::TextureHandle>>,

    // Tweaker states
    exp_vals: HashMap<String, (String, String)>,
    levels: Vec<(u32, String, String)>,
    lv_batch_scope: usize, // 0: 2..=15, 1: 16..=50, 2: all >=2
    lv_curve_mode: usize,  // 0: linear (+step), 1: geometric (*ratio), 2: smooth power
    lv_curve_start: String,
    lv_step_val: String,
    lv_ratio_val: String,
    lv_smooth_val: String,
    lv_cascade_after: bool,
    lv_batch_mul: String,
    lv_add_count: String,
    lv_add_coef: String,
    pub(crate) tech_params: TechParams,
    pub(crate) tech_trees: Vec<TechTreeFile>,
    pub(crate) tech_tree_idx: usize,
    pub(crate) tech_search: String,
    pub(crate) tech_lv_filter: usize,
    pub(crate) tech_selected_node: Option<String>,
    pub(crate) tech_tree_view_mode: usize, // 0: connected tree graph, 1: list view

    // Visual drop editor
    pub(crate) drop_kind: DropKind,
    pub(crate) drop_targets: Vec<DropTarget>,
    pub(crate) drop_search: String,
    pub(crate) drop_selected: usize,
    pub(crate) drop_tgt_page: usize,
    pub(crate) drop_bp_cat: &'static str,
    pub(crate) drop_bp_search: String,
    pub(crate) drop_bp_page: usize,
    pub(crate) drop_bp_selected: Option<String>,
    pub(crate) drop_add_qty: String,
    pub(crate) drop_add_prob: String,
    pub(crate) drop_show_subparts: bool,
    pub(crate) drop_only_with_items: bool,

    // Weapon / equip / shop properties & safe resource_bind editor
    pub(crate) imod_tab: usize, // 0: craft_resources props/shop, 1: resource_bind
    pub(crate) imod_items: Vec<ItemModEntry>,
    pub(crate) imod_cat: &'static str,
    pub(crate) imod_dlc_filter: &'static str,
    pub(crate) imod_map_filter: &'static str,
    pub(crate) imod_search: String,
    pub(crate) imod_page: usize,
    pub(crate) imod_selected: usize,
    pub(crate) bind_entries: Vec<BindEntry>,
    pub(crate) bind_filter: usize, // 0: all, 1: conflicts, 2: has false
    pub(crate) bind_map_filter: &'static str,
    pub(crate) bind_search: String,

    // Components & Lua scripts editor
    pub(crate) extra_tab: usize,
    pub(crate) comp_files: Vec<String>,
    pub(crate) comp_search: String,
    pub(crate) comp_selected: usize,
    pub(crate) comp_raw: String,
    pub(crate) comp_fields: Vec<CompField>,
    pub(crate) comp_raw_mode: bool,
    pub(crate) lua_files: Vec<String>,
    pub(crate) lua_selected: usize,
    pub(crate) lua_content: String,

    // Beginner-friendly all-XML browser (@p9 tab 0)
    pub(crate) xml_files: Vec<XmlFileInfo>,
    pub(crate) xml_include_subdirs: bool,
    pub(crate) xml_file_search: String,
    pub(crate) xml_selected_file: usize,
    pub(crate) xml_doc: Option<XmlDoc>,
    pub(crate) xml_entry_search: String,
    pub(crate) xml_selected_entry: usize,
    pub(crate) xml_attr_search: String,
    pub(crate) xml_selected_attr: usize,
    pub(crate) xml_show_cn_labels: bool,
    pub(crate) xml_only_common: bool,
    pub(crate) xml_dirty: bool,
    pub(crate) xml_undo_stack: Vec<String>,
    pub(crate) xml_redo_stack: Vec<String>,
    pub(crate) xml_backup_modal: bool,
    pub(crate) xml_backups: Vec<XmlBackupInfo>,
    pub(crate) xml_entry_icons: HashMap<String, PathBuf>,
    worker_vals: HashMap<String, String>,
    worker_orig: HashMap<String, String>,
    skill_vals: HashMap<String, String>,
    skill_orig: HashMap<String, String>,
    pub(crate) mod_profile: ModProfile,
    diff_rows: Vec<(String, String)>,
    world_vals: HashMap<String, String>,
    pub(crate) imod_new_key: String,
    pub(crate) imod_new_val: String,
    magic_spells: Vec<MagicSpellEntry>,
    magic_orig: Vec<MagicSpellEntry>,
    magic_portal_dec: String,
    craft_time_target: String,
    craft_bench_eff: String,
    craft_ftp_ing: String,
    craft_ftp_ratio: String,
    ws_preset: WorkshopPreset,
    ws_mod_name: String,
    ws_title_cn: String,
    ws_title_en: String,
    ws_author: String,
    ws_version: String,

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
    sav_bulk_qty: String,

    // Dwarves viewer
    dwarves: Vec<DwarfRecord>,
    selected_dwarf: usize,

    // Updater state
    update_rx: Option<Receiver<UpdateResult>>,
    update_status: Option<UpdateResult>,
    update_checking: bool,
    dl_rx: Option<Receiver<DownloadMsg>>,
    dl_progress: Option<(u64, u64)>,
    dl_ready_path: Option<PathBuf>,
    dl_error: Option<String>,
    last_titlebar_dark: Option<bool>,

    // Local MCP / AI bridge & headless QA input injection
    bridge: Option<BridgeHandle>,
    last_bridge_sync: Option<std::time::Instant>,
    mcp_show_real_path: bool,
    last_hwnd: isize,
    is_qa: bool,
    synthetic_input_queue: std::collections::VecDeque<Vec<egui::Event>>,
    pending_viewport_size: Option<egui::Vec2>,
    pending_close: bool,
    last_viewport_size: [f32; 2],
    qa_stealth_exstyle: i32,
    pub(crate) ui_refs: Vec<UiRefEntry>,
}

impl CtwApp {
    pub fn new(cfg: AppConfig, bridge: Option<BridgeHandle>, is_qa: bool) -> Self {
        let pal = resolve_palette(cfg.theme_mode);
        let loaded_profile = load_profile();
        let [init_me, init_mb, init_mc, init_mr] = loaded_profile
            .multipliers
            .clone()
            .unwrap_or_else(|| ["1".to_string(), "1".to_string(), "1".to_string(), "1".to_string()]);
        let bridge_log = bridge.as_ref().map(|b| {
            format!(
                "已启用 AI & MCP 本地桥接 [{}]：127.0.0.1:{}（仅本机 Token 访问）",
                b.space, b.port
            )
        });
        let mut logs = vec![if is_qa {
            concat!("CTW-ZHRust v", env!("CARGO_PKG_VERSION"), " [AI后台检测空间] 已启动（隐形穿透、无任务栏、不抢焦点）。").to_string()
        } else {
            concat!("欢迎使用 CTW-ZHRust v", env!("CARGO_PKG_VERSION"), "（纯原生 Rust + egui，零 WebView）！").to_string()
        }];
        if let Some(bl) = bridge_log {
            logs.push(bl);
        }
        let mut app = Self {
            cfg,
            pal,
            page: Page::Overview,
            show_page_help: false,
            installs: Vec::new(),
            selected_install: 0,
            game_dir: None,
            logs,
            toast: String::new(),
            catalog: Vec::new(),
            catalog_map: HashMap::new(),
            textures: HashMap::new(),
            exp_vals: HashMap::new(),
            levels: Vec::new(),
            lv_batch_scope: 2,
            lv_curve_mode: 1,
            lv_curve_start: "10".to_string(),
            lv_step_val: "100".to_string(),
            lv_ratio_val: "1.25".to_string(),
            lv_smooth_val: "40".to_string(),
            lv_cascade_after: true,
            lv_batch_mul: "0.5".to_string(),
            lv_add_count: "10".to_string(),
            lv_add_coef: "2".to_string(),
            tech_params: TechParams::default(),
            tech_trees: Vec::new(),
            tech_tree_idx: 0,
            tech_search: String::new(),
            tech_lv_filter: 0,
            tech_selected_node: None,
            tech_tree_view_mode: 0,
            drop_kind: DropKind::Block,
            drop_targets: Vec::new(),
            drop_search: String::new(),
            drop_selected: 0,
            drop_tgt_page: 0,
            drop_bp_cat: "all",
            drop_bp_search: String::new(),
            drop_bp_page: 0,
            drop_bp_selected: None,
            drop_add_qty: "1".to_string(),
            drop_add_prob: "100".to_string(),
            drop_show_subparts: false,
            drop_only_with_items: false,
            imod_tab: 0,
            imod_items: Vec::new(),
            imod_cat: "weapon",
            imod_dlc_filter: "all_dlc",
            imod_map_filter: "all_map",
            imod_search: String::new(),
            imod_page: 0,
            imod_selected: 0,
            bind_entries: Vec::new(),
            bind_filter: 0,
            bind_map_filter: "all_map",
            bind_search: String::new(),
            extra_tab: 0,
            comp_files: Vec::new(),
            comp_search: String::new(),
            comp_selected: 0,
            comp_raw: String::new(),
            comp_fields: Vec::new(),
            comp_raw_mode: false,
            lua_files: Vec::new(),
            lua_selected: 0,
            lua_content: String::new(),
            xml_files: Vec::new(),
            xml_include_subdirs: false,
            xml_file_search: String::new(),
            xml_selected_file: 0,
            xml_doc: None,
            xml_entry_search: String::new(),
            xml_selected_entry: 0,
            xml_attr_search: String::new(),
            xml_selected_attr: 0,
            xml_show_cn_labels: true,
            xml_only_common: true,
            xml_dirty: false,
            xml_undo_stack: Vec::new(),
            xml_redo_stack: Vec::new(),
            xml_backup_modal: false,
            xml_backups: Vec::new(),
            xml_entry_icons: HashMap::new(),
            worker_vals: HashMap::new(),
            worker_orig: HashMap::new(),
            skill_vals: HashMap::new(),
            skill_orig: HashMap::new(),
            mod_profile: loaded_profile,
            diff_rows: Vec::new(),
            world_vals: HashMap::new(),
            imod_new_key: String::new(),
            imod_new_val: String::new(),
            magic_spells: Vec::new(),
            magic_orig: Vec::new(),
            magic_portal_dec: "0".to_string(),
            craft_time_target: "1".to_string(),
            craft_bench_eff: "10".to_string(),
            craft_ftp_ing: "1".to_string(),
            craft_ftp_ratio: "1".to_string(),
            ws_preset: WorkshopPreset::Turbo,
            ws_mod_name: WorkshopPreset::Turbo.default_mod_name().to_string(),
            ws_title_cn: WorkshopPreset::Turbo.default_title_cn().to_string(),
            ws_title_en: WorkshopPreset::Turbo.default_title_en().to_string(),
            ws_author: "YourName".to_string(),
            ws_version: "1.000".to_string(),
            mul_extract: init_me,
            mul_bdrop: init_mb,
            mul_cdrop: init_mc,
            mul_recipe: init_mr,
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
            sav_bulk_qty: "999".to_string(),
            dwarves: Vec::new(),
            selected_dwarf: 0,
            update_rx: None,
            update_status: None,
            update_checking: false,
            dl_rx: None,
            dl_progress: None,
            dl_ready_path: None,
            dl_error: None,
            last_titlebar_dark: None,
            bridge,
            last_bridge_sync: None,
            mcp_show_real_path: false,
            last_hwnd: 0,
            is_qa,
            synthetic_input_queue: std::collections::VecDeque::new(),
            pending_viewport_size: None,
            pending_close: false,
            last_viewport_size: [1200.0, 760.0],
            qa_stealth_exstyle: 0,
            ui_refs: Vec::new(),
        };
        app.rescan_games(false);
        app.refresh_saves();
        if app.cfg.auto_check_update {
            app.trigger_update_check();
        }
        app
    }

    pub(crate) fn reg_ref(&mut self, r: &str, kind: &str, label: &str, rect: egui::Rect) {
        let c = rect.center();
        self.ui_refs.push(UiRefEntry {
            r: r.to_string(),
            kind: kind.to_string(),
            label: label.to_string(),
            center: [c.x.round(), c.y.round()],
            size: [rect.width().round(), rect.height().round()],
        });
    }

    fn resolve_target_pos(&self, req: &serde_json::Value) -> Result<(f32, f32, Option<String>), String> {
        if let Some(rf) = req.get("ref").and_then(|v| v.as_str()).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            if let Some(ent) = self.ui_refs.iter().find(|e| e.r.eq_ignore_ascii_case(rf)) {
                return Ok((ent.center[0], ent.center[1], Some(ent.r.clone())));
            }
            if let Some(ent) = self.ui_refs.iter().find(|e| e.label == rf || e.label.contains(rf)) {
                return Ok((ent.center[0], ent.center[1], Some(ent.r.clone())));
            }
            return Err(format!("未找到语义控件 ref='{rf}'（请先调 action=\"snapshot\" 查看当前可用 ref）"));
        }
        let x = req.get("x").and_then(|v| v.as_f64()).unwrap_or((self.last_viewport_size[0] * 0.6) as f64) as f32;
        let y = req.get("y").and_then(|v| v.as_f64()).unwrap_or((self.last_viewport_size[1] * 0.5) as f64) as f32;
        Ok((x, y, None))
    }

    pub(crate) fn log(&mut self, msg: impl Into<String>) {
        let s = msg.into();
        self.toast = s.clone();
        self.logs.push(s);
        if self.logs.len() > 200 {
            self.logs.drain(0..self.logs.len() - 200);
        }
    }

    fn persist_game_dirs(&mut self) {
        self.cfg.known_game_dirs = self
            .installs
            .iter()
            .map(|i| i.path.display().to_string())
            .collect();
        self.cfg.last_game_dir = self.game_dir.as_ref().map(|p| p.display().to_string());
        save_config(&self.cfg);
    }

    fn rescan_games(&mut self, deep: bool) {
        let mut found = scan_game_installs(deep);
        // Merge previously scanned/saved valid directories so records persist across restarts!
        let mut seen: std::collections::HashSet<String> = found
            .iter()
            .map(|i| i.path.display().to_string().to_lowercase())
            .collect();
        for saved in self.cfg.known_game_dirs.clone() {
            let key = saved.to_lowercase();
            if seen.contains(&key) {
                continue;
            }
            let pb = PathBuf::from(&saved);
            if pb.is_dir() {
                if let Some(inst) = inspect_install(&pb, "已记忆") {
                    seen.insert(key);
                    found.push(inst);
                }
            }
        }
        self.installs = found;

        if !self.installs.is_empty() {
            let pick = self
                .cfg
                .last_game_dir
                .as_deref()
                .and_then(|last| {
                    let ll = last.to_lowercase();
                    self.installs
                        .iter()
                        .position(|i| i.path.display().to_string().to_lowercase() == ll)
                })
                .unwrap_or(0);
            let p = self.installs[pick].path.clone();
            self.selected_install = pick;
            self.select_game(p);
            self.persist_game_dirs();
            self.log(format!(
                "已加载 {} 个《打造世界》目录（已自动记忆，下次重启无需重扫）。",
                self.installs.len()
            ));
        } else {
            self.log("未自动发现游戏目录，请点击“深度扫描”或“手动选择…”。");
        }
    }

    fn select_game(&mut self, path: PathBuf) {
        self.game_dir = Some(path.clone());
        self.textures.clear();
        if path.join("data").is_dir() {
            let col = self.cfg.lang.csv_column();
            let (catalog, comps, luas, from_cache, ms) = load_or_build_core_index(&path, col, false);
            self.catalog = catalog;
            self.catalog_map.clear();
            for (i, it) in self.catalog.iter().enumerate() {
                self.catalog_map.insert(it.item_id.clone(), i);
            }
            self.comp_files = comps;
            self.lua_files = luas;
            self.reload_tweaker_values();
            let src = if from_cache { "命中磁盘索引" } else { "新建并保存索引" };
            self.log(format!(
                "已加载 {} 件物品 / {} 个组件 / {} 个脚本（{src}，耗时 {ms} ms）。",
                self.catalog.len(),
                self.comp_files.len(),
                self.lua_files.len()
            ));
        }
    }

    pub(crate) fn rebuild_all_index(&mut self) {
        let Some(ref d) = self.game_dir.clone() else {
            return;
        };
        let col = self.cfg.lang.csv_column();
        let (catalog, comps, luas, blocks, creatures, ms) = rebuild_full_index(d, col);
        self.catalog = catalog;
        self.catalog_map.clear();
        for (i, it) in self.catalog.iter().enumerate() {
            self.catalog_map.insert(it.item_id.clone(), i);
        }
        self.comp_files = comps;
        self.lua_files = luas;
        self.reload_tweaker_values();
        self.drop_targets = match self.drop_kind {
            DropKind::Block => blocks,
            DropKind::Creature => creatures,
        };
        self.drop_selected = 0;
        self.log(format!(
            "已重建全量磁盘索引（{} 物品 / {} 掉落目标 / {} 组件，耗时 {ms} ms）。",
            self.catalog.len(),
            self.drop_targets.len(),
            self.comp_files.len()
        ));
    }

    fn reload_tweaker_values(&mut self) {
        let Some(ref d) = self.game_dir else {
            return;
        };
        self.exp_vals = read_exp(d);
        self.levels = read_levels(d);
        self.tech_params = read_tech_params(d);
        self.tech_trees = load_tech_trees_lang(d, self.cfg.lang.csv_column());
        self.tech_tree_idx = 0;
        self.tech_selected_node = None;
        self.drop_targets.clear();
        self.imod_items.clear();
        self.bind_entries.clear();
        self.worker_vals = read_worker(d);
        self.worker_orig = read_worker_backup(d);
        self.skill_vals = read_skills(d);
        self.skill_orig = read_skills_backup(d);
        self.diff_rows = read_difficulty(d);
        self.world_vals = read_world(d);
        self.magic_spells = read_magic_spells(d);
        self.magic_orig = read_magic_spells_backup(d);
        let pdec = read_mportal_decrease_time(d);
        self.magic_portal_dec = if pdec.is_empty() { "5".to_string() } else { pdec };
        let (ct, ce, fi, fr) = read_craft_speed_settings(d);
        self.craft_time_target = ct;
        self.craft_bench_eff = ce;
        self.craft_ftp_ing = fi;
        self.craft_ftp_ratio = fr;
        self.start_items = read_starting_items(d);
        let (qe, qx, qi) = read_quest_award(d);
        self.qa_enabled = qe;
        self.qa_exp = qx;
        self.qa_items = qi;
    }

    fn refresh_saves(&mut self) {
        let prev_path = self.sav_path.clone();
        let prev_dwarf = self.selected_dwarf;
        self.saves = scan_save_files();
        if !self.saves.is_empty() {
            let keep = prev_path
                .as_ref()
                .and_then(|cp| self.saves.iter().position(|s| &s.path == cp))
                .unwrap_or(0);
            self.selected_save = keep;
            let p = self.saves[keep].path.clone();
            let same = prev_path.as_ref() == Some(&p);
            self.load_save(p);
            if same && !self.dwarves.is_empty() {
                self.selected_dwarf = prev_dwarf.min(self.dwarves.len() - 1);
            }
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

    pub(crate) fn reload_drops(&mut self) {
        self.reload_drops_mode(false);
    }

    pub(crate) fn reload_drops_mode(&mut self, force_rebuild: bool) {
        let Some(ref d) = self.game_dir.clone() else {
            return;
        };
        let col = self.cfg.lang.csv_column();
        let (targets, from_cache, ms) = load_or_build_drop_index(d, col, self.drop_kind, force_rebuild);
        self.drop_targets = targets;
        self.drop_selected = 0;
        let kind_cn = match self.drop_kind {
            DropKind::Block => "方块",
            DropKind::Creature => "怪物/动物",
        };
        let src = if from_cache { "命中索引" } else { "重新扫描并索引" };
        self.log(format!(
            "已加载 {kind_cn}掉落目标 {} 项（{src}，耗时 {ms} ms）。",
            self.drop_targets.len()
        ));
    }

    pub(crate) fn reload_items_mod(&mut self) {
        let Some(ref d) = self.game_dir.clone() else {
            return;
        };
        self.imod_items = load_item_mods(d, &self.catalog);
        self.imod_selected = 0;
        self.imod_page = 0;
        self.bind_entries = load_bind_entries(d, &self.catalog);
        self.log(format!(
            "已加载 {} 件物品属性（craft_resources*.xml）与 {} 条跨图绑定（resource_bind.xml）。",
            self.imod_items.len(),
            self.bind_entries.len()
        ));
    }

    pub(crate) fn reload_extras(&mut self) {
        let Some(ref d) = self.game_dir.clone() else {
            return;
        };
        self.comp_files = list_component_files(d);
        self.comp_selected = 0;
        self.lua_files = list_lua_scripts(d);
        self.lua_selected = 0;
        self.load_selected_component();
        self.load_selected_lua();
        self.reload_xml_browser();
        self.log(format!(
            "已加载全部 XML {} 个、Components {} 个、Lua 脚本 {} 个。",
            self.xml_files.len(),
            self.comp_files.len(),
            self.lua_files.len()
        ));
    }

    pub(crate) fn reload_xml_browser(&mut self) {
        let Some(ref d) = self.game_dir.clone() else {
            return;
        };
        self.xml_files = list_data_xml_files(d, self.xml_include_subdirs);
        if self.xml_selected_file >= self.xml_files.len() {
            self.xml_selected_file = 0;
        }
        self.ensure_xml_entry_icons();
        self.load_selected_xml_doc();
    }

    pub(crate) fn ensure_xml_entry_icons(&mut self) {
        let Some(ref d) = self.game_dir.clone() else {
            return;
        };
        if !self.xml_entry_icons.is_empty() {
            return;
        }
        let col = self.cfg.lang.csv_column();
        // 1. Item catalog icons
        for it in &self.catalog {
            if let Some(ref p) = it.icon_path {
                self.xml_entry_icons
                    .entry(it.item_id.to_lowercase())
                    .or_insert_with(|| p.clone());
            }
        }
        // 2. Block icons from cached drop index
        let (blocks, _, _) = load_or_build_drop_index(d, col, DropKind::Block, false);
        for b in blocks {
            if let Some(p) = b.icon_path {
                self.xml_entry_icons
                    .entry(b.name.to_lowercase())
                    .or_insert(p);
            }
        }
        // 3. Creature icons (override so e.g. worker/worker_female get true dwarf portraits!)
        let (creatures, _, _) = load_or_build_drop_index(d, col, DropKind::Creature, false);
        for c in creatures {
            if let Some(p) = c.icon_path {
                self.xml_entry_icons.insert(c.name.to_lowercase(), p);
            }
        }
        let male_p = d.join("gfx/level_tiles/map_obj/mini/dwarf_NPC_male.png");
        if male_p.is_file() {
            self.xml_entry_icons.insert("worker".to_string(), male_p);
        }
        let female_p = d.join("gfx/level_tiles/map_obj/mini/dwarf_NPC_female.png");
        if female_p.is_file() {
            self.xml_entry_icons.insert("worker_female".to_string(), female_p);
        }
        // 4. Scan extra gfx icon/object folders for English-ID entries (map_obj, magic, DLC item_icons, etc.)
        fn index_png_dir(dir: &std::path::Path, map: &mut HashMap<String, PathBuf>, depth: usize) {
            if depth > 4 {
                return;
            }
            let Ok(rd) = std::fs::read_dir(dir) else {
                return;
            };
            for ent in rd.flatten() {
                let p = ent.path();
                if p.is_dir() {
                    index_png_dir(&p, map, depth + 1);
                } else if p
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("png"))
                    .unwrap_or(false)
                {
                    let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    let low = stem.to_lowercase();
                    if low.ends_with("_large")
                        || low.ends_with("_small")
                        || low.ends_with("_texture")
                        || low.ends_with("_atlas")
                        || low.ends_with("_mask")
                        || low.contains("shadow")
                    {
                        continue;
                    }
                    map.entry(low).or_insert(p);
                }
            }
        }
        for rel in [
            "gfx/ui/icons/magic",
            "gfx/ui/icons",
            "gfx/level_tiles/map_obj",
            "gfx/level_tiles/craft_constructions",
            "gfx/level_tiles/tile",
        ] {
            let dir = d.join(rel);
            if dir.is_dir() {
                index_png_dir(&dir, &mut self.xml_entry_icons, 0);
            }
        }
        if let Ok(rd) = std::fs::read_dir(d.join("gfx")) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.is_dir() {
                    let sub = p.join("item_icons");
                    if sub.is_dir() {
                        index_png_dir(&sub, &mut self.xml_entry_icons, 0);
                    }
                }
            }
        }
    }

    pub(crate) fn resolve_xml_entry_icon(
        &self,
        ent_id: &str,
        attrs: &[ctw_core::xml_browser::XmlAttrSpan],
    ) -> Option<PathBuf> {
        let low_id = ent_id.to_lowercase();
        if let Some(p) = self.xml_entry_icons.get(&low_id) {
            return Some(p.clone());
        }
        let game_dir = self.game_dir.as_ref()?;
        // 1. Check explicit <image file="..."> or root file="..." / icon="..."
        let mut spine_val: Option<&str> = None;
        let mut effect_val: Option<&str> = None;
        let mut props_val: Option<&str> = None;
        for a in attrs {
            if a.attr_name == "file" || a.attr_name == "icon" {
                let raw = a.value.trim();
                if !raw.is_empty() {
                    let norm = raw.replace('\\', "/");
                    let cand1 = game_dir.join(&norm);
                    if cand1.is_file() {
                        return Some(cand1);
                    }
                    let cand2 = game_dir.join(format!("{norm}.png"));
                    if cand2.is_file() {
                        return Some(cand2);
                    }
                    if let Some(stem) = std::path::Path::new(&norm).file_stem().and_then(|s| s.to_str()) {
                        if let Some(p) = self.xml_entry_icons.get(&stem.to_lowercase()) {
                            return Some(p.clone());
                        }
                    }
                }
            } else if a.attr_name == "spine" && spine_val.is_none() && !a.value.trim().is_empty() {
                spine_val = Some(a.value.trim());
            } else if a.attr_name == "effect" && effect_val.is_none() && !a.value.trim().is_empty() {
                effect_val = Some(a.value.trim());
            } else if a.attr_name == "properties" && props_val.is_none() && !a.value.trim().is_empty() {
                props_val = Some(a.value.trim());
            }
        }
        // 2. Check spine name in indexed icons
        if let Some(sp) = spine_val {
            if let Some(p) = self.xml_entry_icons.get(&sp.to_lowercase()) {
                return Some(p.clone());
            }
        }
        // 3. Semantic keyword fallback for English-ID projectiles / spells / helpers
        let hay = format!(
            "{} {} {}",
            low_id,
            effect_val.unwrap_or("").to_lowercase(),
            props_val.unwrap_or("").to_lowercase()
        );
        if hay.contains("catapult") {
            if let Some(p) = self.xml_entry_icons.get("catapult_tower") {
                return Some(p.clone());
            }
        }
        let magic_key = if hay.contains("fire") || hay.contains("strike") || hay.contains("explode") || hay.contains("meteor") {
            Some("fireball")
        } else if hay.contains("portal") {
            Some("portal")
        } else if hay.contains("paralys") || hay.contains("freeze") || hay.contains("frost") {
            Some("paralysis")
        } else if hay.contains("dynamit") || hay.contains("tnt") {
            Some("dynamite")
        } else if hay.contains("rain") || hay.contains("storm") {
            Some("rain")
        } else if hay.contains("forest") {
            Some("forest")
        } else if hay.contains("evapor") {
            Some("evaporate")
        } else if hay.contains("light") || hay.contains("lamp") || hay.contains("torch") {
            Some("light")
        } else if hay.contains("compas") {
            Some("compas")
        } else if hay.contains("imp") {
            Some("imp")
        } else if hay.contains("dwarf") || hay.contains("worker") {
            Some("dwarf")
        } else {
            None
        };
        if let Some(mk) = magic_key {
            if let Some(p) = self.xml_entry_icons.get(mk) {
                return Some(p.clone());
            }
        }
        None
    }

    pub(crate) fn load_selected_xml_doc(&mut self) {
        let Some(ref d) = self.game_dir.clone() else {
            self.xml_doc = None;
            return;
        };
        if self.xml_files.is_empty() {
            self.xml_doc = None;
            return;
        }
        let rel = self.xml_files[self.xml_selected_file.min(self.xml_files.len() - 1)]
            .rel_path
            .clone();
        match read_xml_raw(d, &rel) {
            Ok(raw) => {
                let dicts = ctw_core::catalog::LocaleDicts::load_with_col(
                    &d.join("lang"),
                    self.cfg.lang.csv_column(),
                );
                let doc = parse_xml_doc(&rel, raw, &self.catalog, &dicts);
                self.xml_doc = Some(doc);
                self.xml_selected_entry = 0;
                self.xml_selected_attr = 0;
                self.xml_dirty = false;
                self.xml_undo_stack.clear();
                self.xml_redo_stack.clear();
            }
            Err(e) => {
                self.xml_doc = None;
                self.log(format!("[XML 读取失败] {e}"));
            }
        }
    }

    pub(crate) fn reparse_xml_raw(&mut self, rel: &str, raw: String) {
        let Some(ref d) = self.game_dir.clone() else {
            return;
        };
        let dicts = ctw_core::catalog::LocaleDicts::load_with_col(
            &d.join("lang"),
            self.cfg.lang.csv_column(),
        );
        self.xml_doc = Some(parse_xml_doc(rel, raw, &self.catalog, &dicts));
    }

    pub(crate) fn get_path_icon(&mut self, ctx: &egui::Context, path: &std::path::Path) -> Option<egui::TextureId> {
        let pb = path.to_path_buf();
        if !self.textures.contains_key(&pb) && self.textures.len() > 320 {
            self.textures.clear();
        }
        let entry = self
            .textures
            .entry(pb.clone())
            .or_insert_with(|| load_texture_from_png(ctx, &pb, 48));
        entry.as_ref().map(|t| t.id())
    }

    pub(crate) fn get_icon(&mut self, ctx: &egui::Context, item_id: &str) -> Option<egui::TextureId> {
        let idx = *self.catalog_map.get(item_id)?;
        let path = self.catalog[idx].icon_path.clone()?;
        if !self.textures.contains_key(&path) && self.textures.len() > 320 {
            self.textures.clear();
        }
        let entry = self
            .textures
            .entry(path.clone())
            .or_insert_with(|| load_texture_from_png(ctx, &path, 48));
        entry.as_ref().map(|t| t.id())
    }

    pub(crate) fn item_cn<'a>(&'a self, item_id: &'a str) -> &'a str {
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

    fn set_theme_mode(&mut self, ctx: &egui::Context, mode: ThemeMode) {
        self.cfg.theme_mode = mode;
        self.pal = resolve_palette(mode);
        apply_palette(ctx, self.pal);
        save_config(&self.cfg);
    }

    fn set_lang(&mut self, lang: Lang) {
        if self.cfg.lang == lang {
            return;
        }
        self.cfg.lang = lang;
        save_config(&self.cfg);
        // Reload local item catalog names in the selected language (uses cached disk index!).
        if let Some(ref path) = self.game_dir.clone() {
            if path.join("data").is_dir() {
                let (catalog, comps, luas, from_cache, ms) =
                    load_or_build_core_index(path, lang.csv_column(), false);
                self.catalog = catalog;
                self.catalog_map.clear();
                for (i, it) in self.catalog.iter().enumerate() {
                    self.catalog_map.insert(it.item_id.clone(), i);
                }
                self.comp_files = comps;
                self.lua_files = luas;
                self.drop_targets.clear();
        self.imod_items.clear();
        self.bind_entries.clear();
                self.tech_trees = load_tech_trees_lang(path, lang.csv_column());
                self.tech_selected_node = None;
                let src = if from_cache { "命中索引" } else { "新建索引" };
                self.log(format!(
                    "已切换语言并加载 {} 件物品（{src}，{ms} ms）。",
                    self.catalog.len()
                ));
            }
        }
    }

    fn trigger_update_check(&mut self) {
        self.update_checking = true;
        self.update_rx = Some(check_latest_async());
    }

    fn poll_update(&mut self) {
        if let Some(ref rx) = self.update_rx {
            if let Ok(res) = rx.try_recv() {
                self.update_status = Some(res);
                self.update_checking = false;
                self.update_rx = None;
            }
        }
        let mut dl_msgs = Vec::new();
        if let Some(ref rx) = self.dl_rx {
            while let Ok(msg) = rx.try_recv() {
                dl_msgs.push(msg);
            }
        }
        let mut clear_dl = false;
        for msg in dl_msgs {
            match msg {
                DownloadMsg::Progress { downloaded, total } => {
                    self.dl_progress = Some((downloaded, total));
                }
                DownloadMsg::Done { path } => {
                    self.dl_ready_path = Some(path);
                    self.dl_progress = None;
                    self.dl_error = None;
                    self.log("新版本静默下载完成！点击「立即重启并安装」即可自动更新。");
                    clear_dl = true;
                }
                DownloadMsg::Failed(err) => {
                    self.dl_error = Some(err.clone());
                    self.dl_progress = None;
                    self.log(format!("[下载失败] {err}"));
                    clear_dl = true;
                }
            }
        }
        if clear_dl {
            self.dl_rx = None;
        }
    }

    fn start_silent_download(&mut self, url: String) {
        self.dl_error = None;
        self.dl_ready_path = None;
        self.dl_progress = Some((0, 0));
        self.dl_rx = Some(download_exe_async(url));
        self.log("开始在后台静默下载新版本…");
    }

    /// Crisp vector-drawn icon button (no emoji tofu!) for Light / Dark / System.
    fn theme_icon_btn(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, mode: ThemeMode, size: f32, tooltip: &str) {
        let active = self.cfg.theme_mode == mode;
        let p = self.pal;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
        let bg = if active {
            p.amber_soft
        } else if resp.hovered() {
            p.pill_bg
        } else {
            egui::Color32::TRANSPARENT
        };
        let stroke = if active {
            egui::Stroke::new(1.5_f32, p.amber)
        } else {
            egui::Stroke::new(1.0_f32, if resp.hovered() { p.border } else { egui::Color32::TRANSPARENT })
        };
        let painter = ui.painter();
        painter.rect(rect, egui::Rounding::same(size * 0.35), bg, stroke);
        let c = rect.center();
        let fg = if active { p.amber_text } else { p.pill_fg };
        let r = size * 0.22;

        match mode {
            ThemeMode::Light => {
                // Sun: circle + 8 short rays
                painter.circle_stroke(c, r * 0.72, egui::Stroke::new(1.6_f32, fg));
                for i in 0..8 {
                    let a = (i as f32) * std::f32::consts::FRAC_PI_4;
                    let p1 = c + egui::vec2(a.cos(), a.sin()) * (r * 1.05);
                    let p2 = c + egui::vec2(a.cos(), a.sin()) * (r * 1.48);
                    painter.line_segment([p1, p2], egui::Stroke::new(1.5_f32, fg));
                }
            }
            ThemeMode::Dark => {
                // Crescent moon: filled outer circle carved by offset background circle
                painter.circle_filled(c, r * 1.05, fg);
                let cutout = if active { p.amber_soft } else if resp.hovered() { p.pill_bg } else { p.bg };
                painter.circle_filled(c + egui::vec2(r * 0.48, -r * 0.28), r * 0.88, cutout);
            }
            ThemeMode::System => {
                // Contrast half-circle icon (follow system)
                painter.circle_stroke(c, r * 1.05, egui::Stroke::new(1.6_f32, fg));
                let pts: Vec<egui::Pos2> = (0..=16)
                    .map(|i| {
                        let a = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::PI / 16.0;
                        c + egui::vec2(a.cos(), a.sin()) * (r * 1.02)
                    })
                    .collect();
                painter.add(egui::Shape::convex_polygon(pts, fg, egui::Stroke::NONE));
            }
        }

        if resp.on_hover_text(tooltip).clicked() {
            self.set_theme_mode(ctx, mode);
        }
    }

    pub(crate) fn card_frame(&self) -> egui::Frame {
        egui::Frame::none()
            .fill(self.pal.card)
            .stroke(egui::Stroke::new(1.0_f32, self.pal.border))
            .rounding(egui::Rounding::same(12.0))
            .inner_margin(egui::Margin::same(14.0))
    }

    pub(crate) fn primary_btn<'a>(&self, text: &'a str) -> egui::Button<'a> {
        egui::Button::new(egui::RichText::new(text).color(egui::Color32::WHITE).strong())
            .fill(self.pal.amber)
            .rounding(egui::Rounding::same(99.0))
    }

    pub(crate) fn pill_btn<'a>(&self, text: &'a str, active: bool) -> egui::Button<'a> {
        let (bg, fg) = if active {
            (self.pal.amber_soft, self.pal.amber_text)
        } else {
            (self.pal.pill_bg, self.pal.pill_fg)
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
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if let Some(batch) = self.synthetic_input_queue.pop_front() {
            raw_input.events.extend(batch);
            ctx.request_repaint();
        }
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.last_hwnd == 0 {
            self.last_hwnd = get_window_hwnd(frame);
        }
        if self.is_qa && self.last_hwnd != 0 {
            let (_applied, ex) = ensure_qa_stealth_hwnd(self.last_hwnd);
            self.qa_stealth_exstyle = ex;
        }
        let sr = ctx.screen_rect();
        self.last_viewport_size = [sr.width(), sr.height()];
        if let Some(sz) = self.pending_viewport_size.take() {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(sz));
        }
        if self.pending_close {
            self.pending_close = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if self.last_titlebar_dark != Some(self.pal.is_dark) {
            apply_windows_titlebar(frame, self.pal.is_dark);
            self.last_titlebar_dark = Some(self.pal.is_dark);
        }
        self.poll_update();
        // Process bridge requests BEFORE clearing ui_refs so snapshot/click/scroll see the last rendered frame's rects!
        self.poll_bridge();
        self.ui_refs.clear();
        if !self.synthetic_input_queue.is_empty() {
            ctx.request_repaint();
        }
        if self.dl_rx.is_some() { ctx.request_repaint_after(std::time::Duration::from_millis(120)); }
        if self.bridge.is_some() { ctx.request_repaint_after(std::time::Duration::from_millis(if self.is_qa { 80 } else { 500 })); }
        let tr = strings(self.cfg.lang);
        let has_new_ver = matches!(self.update_status, Some(UpdateResult::Available { .. }));
        // Left Sidebar (compact & grouped)
        egui::SidePanel::left("sidebar")
            .exact_width(162.0)
            .frame(
                egui::Frame::none()
                    .fill(self.pal.card)
                    .stroke(egui::Stroke::new(1.0_f32, self.pal.border))
                    .inner_margin(egui::Margin::symmetric(10.0, 12.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.label(
                        egui::RichText::new("CTW-ZHRust")
                            .size(15.0)
                            .strong()
                            .color(self.pal.amber_text),
                    );
                    egui::Frame::none()
                        .fill(self.pal.amber_soft)
                        .rounding(egui::Rounding::same(99.0))
                        .inner_margin(egui::Margin::symmetric(5.0, 1.5))
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new(concat!("v", env!("CARGO_PKG_VERSION"))).size(10.0).color(self.pal.amber_text));
                        });
                });
                ui.label(
                    egui::RichText::new(tr.subtitle)
                        .size(10.5)
                        .color(self.pal.muted),
                );
                ui.add_space(10.0);

                let groups: &[(&str, &[(Page, &str)])] = &[
                    (
                        "基础",
                        &[
                            (Page::Overview, tr.nav_overview),
                            (Page::ExpLevels, tr.nav_exp),
                            (Page::TechTree, tr.nav_tech),
                        ],
                    ),
                    (
                        "玩法与物品",
                        &[
                            (Page::WorkerSkills, tr.nav_worker),
                            (Page::Multipliers, tr.nav_mul),
                            (Page::DropsEditor, tr.nav_drops),
                            (Page::ItemsMod, tr.nav_items_mod),
                            (Page::BackpackRewards, tr.nav_bp),
                            (Page::Extras, tr.nav_extras),
                        ],
                    ),
                    (
                        "存档",
                        &[
                            (Page::SaveEditor, tr.nav_save),
                            (Page::Dwarves, tr.nav_dwarves),
                        ],
                    ),
                    ("系统", &[(Page::Settings, tr.nav_settings)]),
                ];

                for (gi, (gname, items)) in groups.iter().enumerate() {
                    if gi > 0 {
                        ui.add_space(6.0);
                    }
                    ui.label(
                        egui::RichText::new(*gname)
                            .size(10.0)
                            .color(self.pal.muted),
                    );
                    ui.add_space(2.0);
                    for &(p, label) in *items {
                        let active = self.page == p;
                        let fill = if active { self.pal.amber_soft } else { egui::Color32::TRANSPARENT };
                        let fg = if active { self.pal.amber_text } else { self.pal.pill_fg };
                        let display = if p == Page::Settings && has_new_ver {
                            format!("{label} [{}]", tr.update_badge)
                        } else {
                            label.to_string()
                        };
                        let btn = egui::Button::new(egui::RichText::new(display).size(12.5).color(fg).strong())
                            .fill(fill)
                            .stroke(egui::Stroke::NONE)
                            .rounding(egui::Rounding::same(8.0))
                            .min_size(egui::vec2(ui.available_width(), 29.0));
                        let btn_resp = ui.add(btn);
                        let nav_idx = Self::page_index(p) + 1;
                        self.reg_ref(&format!("@n{nav_idx}"), "nav", label, btn_resp.rect);
                        if btn_resp.clicked() {
                            self.page = p;
                        }
                        ui.add_space(2.0);
                    }
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new("MITNC-1.0 · 系统字体")
                            .size(10.0)
                            .color(self.pal.muted),
                    );
                    ui.label(
                        egui::RichText::new("ctw-zh-studio")
                            .size(10.0)
                            .color(self.pal.muted),
                    );
                });
            });

        // Top Bar: pin 3 theme icons on the right FIRST so long paths can NEVER push them off-screen
        egui::TopBottomPanel::top("topbar")
            .frame(
                egui::Frame::none()
                    .fill(self.pal.bg)
                    .stroke(egui::Stroke::new(1.0_f32, self.pal.border))
                    .inner_margin(egui::Margin::symmetric(14.0, 9.0)),
            )
            .show(ctx, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    // Right-pinned theme mode icons (always visible at any window width)
                    self.theme_icon_btn(ui, ctx, ThemeMode::System, 26.0, tr.tip_system);
                    self.theme_icon_btn(ui, ctx, ThemeMode::Dark, 26.0, tr.tip_dark);
                    self.theme_icon_btn(ui, ctx, ThemeMode::Light, 26.0, tr.tip_light);
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Left area occupies ONLY the remaining width and truncates long game paths
                    let rem_w = ui.available_width().max(180.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(rem_w, 28.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_max_width(rem_w);
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(egui::RichText::new(tr.game_dir).strong());

                            let full_label = self
                                .installs
                                .get(self.selected_install)
                                .map(|i| i.display_text())
                                .or_else(|| self.game_dir.as_ref().map(|p| p.display().to_string()))
                                .unwrap_or_else(|| "未选择游戏目录".to_string());

                            // Strictly reserve room for the 4 action buttons + label so ComboBox never overflows
                            let btn_reserve = 336.0_f32;
                            let combo_w = (ui.available_width() - btn_reserve).clamp(110.0, 420.0);
                            let max_chars = ((combo_w / 7.2) as usize).max(12);
                            let short_label = if full_label.chars().count() > max_chars {
                                let head: String = full_label.chars().take(max_chars.saturating_sub(1)).collect();
                                format!("{head}…")
                            } else {
                                full_label.clone()
                            };

                            let mut pick_idx: Option<usize> = None;
                            let cb_resp = ui.allocate_ui_with_layout(
                                egui::vec2(combo_w, 26.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    egui::ComboBox::from_id_salt("game_dir_combo")
                                        .width(combo_w)
                                        .wrap_mode(egui::TextWrapMode::Truncate)
                                        .selected_text(short_label)
                                        .show_ui(ui, |ui| {
                                            for (i, inst) in self.installs.iter().enumerate() {
                                                if ui
                                                    .selectable_label(i == self.selected_install, inst.display_text())
                                                    .clicked()
                                                {
                                                    pick_idx = Some(i);
                                                }
                                            }
                                        })
                                        .response
                                },
                            );
                            cb_resp.inner.on_hover_text(full_label);

                            if let Some(i) = pick_idx {
                                self.selected_install = i;
                                let p = self.installs[i].path.clone();
                                self.select_game(p);
                                self.persist_game_dirs();
                            }

                            if ui.add(self.pill_btn(tr.deep_scan, false)).clicked() {
                                self.rescan_games(true);
                            }
                            if ui.add(self.pill_btn(tr.browse, false)).clicked() {
                                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                    if let Some(inst) = inspect_install(&folder, "手动") {
                                        let key = folder.display().to_string().to_lowercase();
                                        if let Some(pos) = self.installs.iter().position(|x| x.path.display().to_string().to_lowercase() == key) {
                                            self.selected_install = pos;
                                        } else {
                                            self.installs.insert(0, inst);
                                            self.selected_install = 0;
                                        }
                                        self.select_game(folder);
                                        self.persist_game_dirs();
                                    } else {
                                        self.log("所选目录不是有效的《打造世界》目录（需含 CraftWorld.exe 与 data/ 或 main.pak）。");
                                    }
                                }
                            }
                            if ui.add(self.pill_btn(tr.open_dir, false)).clicked() {
                                if let Some(ref p) = self.game_dir {
                                    Self::open_in_explorer(p);
                                }
                            }
                            if ui.add(self.pill_btn("重建索引", false)).clicked() {
                                self.rebuild_all_index();
                            }
                        },
                    );
                });
            });

        // Bottom Status Bar
        egui::TopBottomPanel::bottom("statusbar")
            .frame(
                egui::Frame::none()
                    .fill(self.pal.card)
                    .stroke(egui::Stroke::new(1.0_f32, self.pal.border))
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
                    .fill(self.pal.bg)
                    .inner_margin(egui::Margin::same(14.0)),
            )
            .show(ctx, |ui| {
                self.draw_page_ref_and_help_bar(ui, ctx);
                match self.page {
                    Page::Overview => self.draw_overview(ui),
                    Page::ExpLevels => self.draw_exp_levels(ui),
                    Page::TechTree => self.draw_tech_tree_page(ui, ctx),
                    Page::WorkerSkills => self.draw_worker_skills(ui),
                    Page::Multipliers => self.draw_multipliers(ui),
                    Page::DropsEditor => {
                        if self.drop_targets.is_empty() && self.game_dir.is_some() {
                            self.reload_drops();
                        }
                        self.draw_drops_editor(ui, ctx);
                    }
                    Page::ItemsMod => {
                        if self.imod_items.is_empty() && self.bind_entries.is_empty() && self.game_dir.is_some() {
                            self.reload_items_mod();
                        }
                        self.draw_items_mod_page(ui, ctx);
                    }
                    Page::BackpackRewards => self.draw_backpack_rewards(ui, ctx),
                    Page::Extras => {
                        if self.comp_files.is_empty() && self.lua_files.is_empty() && self.game_dir.is_some() {
                            self.reload_extras();
                        }
                        self.draw_extras_page(ui, ctx);
                    }
                    Page::SaveEditor => self.draw_save_editor(ui, ctx),
                    Page::Dwarves => self.draw_dwarves(ui, ctx),
                    Page::Settings => self.draw_settings(ui, ctx),
                }
            });
    }
}

impl CtwApp {
    fn page_index(p: Page) -> usize {
        match p {
            Page::Overview => 0,
            Page::ExpLevels => 1,
            Page::TechTree => 2,
            Page::WorkerSkills => 3,
            Page::Multipliers => 4,
            Page::DropsEditor => 5,
            Page::ItemsMod => 6,
            Page::BackpackRewards => 7,
            Page::Extras => 8,
            Page::SaveEditor => 9,
            Page::Dwarves => 10,
            Page::Settings => 11,
        }
    }

    fn current_ai_state_summary(&self) -> String {
        match self.page {
            Page::DropsEditor => {
                if let Some(t) = self.drop_targets.get(self.drop_selected) {
                    let items: Vec<String> = t.items.iter().map(|d| d.format_token()).collect();
                    format!(
                        "kind={:?}, target={} ({}), file={}, extract={}, items={}",
                        t.kind,
                        t.name,
                        t.display_name,
                        t.file_name,
                        t.extract,
                        items.join(",")
                    )
                } else {
                    "target=none".to_string()
                }
            }
            Page::ItemsMod => {
                if self.imod_tab == 0 {
                    if let Some(it) = self.imod_items.get(self.imod_selected) {
                        format!(
                            "tab=props, item={} ({}), file={}, dlc={}, shop={}/{}, props={}",
                            it.name,
                            it.cn_name,
                            it.file_name,
                            it.dlc,
                            it.shop_count,
                            it.shop_cost,
                            it.properties
                        )
                    } else {
                        "tab=props, item=none".to_string()
                    }
                } else {
                    format!(
                        "tab=resource_bind, total={}, map_filter={}, search={}",
                        self.bind_entries.len(),
                        self.bind_map_filter,
                        self.bind_search
                    )
                }
            }
            Page::TechTree => {
                let fname = self
                    .tech_trees
                    .get(self.tech_tree_idx)
                    .map(|t| t.file_name.as_str())
                    .unwrap_or("none");
                format!(
                    "tree={fname}, view_mode={}, selected={:?}",
                    self.tech_tree_view_mode, self.tech_selected_node
                )
            }
            Page::Extras => {
                match self.extra_tab {
                    0 => {
                        let f = self.xml_files.get(self.xml_selected_file).map(|x| x.rel_path.as_str()).unwrap_or("none");
                        format!("tab=xml_browser, file={f}, entries={}", self.xml_doc.as_ref().map(|d| d.entries.len()).unwrap_or(0))
                    }
                    1 => {
                        let f = self.comp_files.get(self.comp_selected).map(|s| s.as_str()).unwrap_or("none");
                        format!("tab=components, file={f}")
                    }
                    _ => {
                        let f = self.lua_files.get(self.lua_selected).map(|s| s.as_str()).unwrap_or("none");
                        format!("tab=lua, file={f}")
                    }
                }
            }
            Page::SaveEditor | Page::Dwarves => {
                let s = self
                    .sav_path
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "none".to_string());
                format!("save={s}, dwarves={}, sel_dwarf={}", self.dwarves.len(), self.selected_dwarf)
            }
            Page::WorkerSkills => format!(
                "worker_fields={}, skill_fields={}, profile_saved={}",
                self.worker_vals.len(),
                self.skill_vals.len(),
                !self.mod_profile.is_empty()
            ),
            Page::ExpLevels => format!(
                "levels={}, mode={}, scope={}",
                self.levels.len(),
                self.lv_curve_mode,
                self.lv_batch_scope
            ),
            _ => format!("catalog={}", self.catalog.len()),
        }
    }

    fn draw_page_ref_and_help_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p_idx = Self::page_index(self.page);
        let meta = page_meta(p_idx);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            egui::Frame::none()
                .fill(self.pal.pill_bg)
                .stroke(egui::Stroke::new(1.0_f32, self.pal.border))
                .rounding(egui::Rounding::same(99.0))
                .inner_margin(egui::Margin::symmetric(8.0, 2.0))
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(format!("{} · {}", meta.ref_id, meta.title))
                            .size(11.0)
                            .color(self.pal.muted),
                    );
                });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(self.pill_btn("? 帮助", self.show_page_help))
                    .on_hover_text("展开/收起当前页面的功能说明与操作例子")
                    .clicked()
                {
                    self.show_page_help = !self.show_page_help;
                }
                if ui
                    .add(self.pill_btn("AI 定位", false))
                    .on_hover_text("类似 ego-browser 的 @ref：复制当前页面、源码函数、数据文件与选中项给 AI，省 Token 快速定位")
                    .clicked()
                {
                    let gdir = self
                        .game_dir
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "none".to_string());
                    let state = self.current_ai_state_summary();
                    let snippet = format_ai_ref(p_idx, concat!("v", env!("CARGO_PKG_VERSION")), &gdir, &state);
                    ctx.copy_text(snippet);
                    self.log(format!("已复制 {} 定位码到剪贴板（直接粘贴给 AI 即可直达代码位置）。", meta.ref_id));
                }
            });
        });

        if self.show_page_help {
            ui.add_space(4.0);
            self.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!("{} 帮助 · {} ({})", meta.ref_id, meta.title, meta.page_key))
                            .strong()
                            .color(self.pal.amber_text),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("收起").clicked() {
                            self.show_page_help = false;
                        }
                    });
                });
                ui.add_space(3.0);
                ui.label(egui::RichText::new(format!("作用：{}", meta.what)).size(12.0));
                ui.label(egui::RichText::new(meta.controls).size(12.0).color(self.pal.muted));
                ui.add_space(3.0);
                ui.label(egui::RichText::new("常见例子：").strong().size(12.0));
                for ex in meta.examples {
                    ui.label(egui::RichText::new(format!("• {ex}")).size(12.0));
                }
                ui.add_space(3.0);
                ui.label(
                    egui::RichText::new(format!("源码位置：{}  |  业务：{}", meta.ui_loc, meta.logic_loc))
                        .size(10.5)
                        .color(self.pal.muted),
                );
            });
        }
        ui.add_space(6.0);
    }

    fn draw_overview(&mut self, ui: &mut egui::Ui) {
        ui.heading(strings(self.cfg.lang).overview_title);
        ui.add_space(6.0);
        let sa_ov = egui::ScrollArea::vertical()
            .id_salt("overview_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {

        self.card_frame().show(ui, |ui| {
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
                if ui.add(self.primary_btn(strings(self.cfg.lang).btn_annotate)).clicked() {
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
                if ui.add(self.pill_btn(strings(self.cfg.lang).btn_unpack, false)).clicked() {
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
                if ui.add(self.pill_btn(strings(self.cfg.lang).btn_docs, false)).clicked() {
                    if let Some(p) = self.game_dir.clone() {
                        let mut l = Vec::new();
                        copy_docs_to_game(&p, &mut l);
                        for m in l { self.log(m); }
                    }
                }
                if ui.add(self.pill_btn(strings(self.cfg.lang).btn_restore, false)).clicked() {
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
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("我的修改方案快照:").strong());
                ui.label(
                    egui::RichText::new(self.mod_profile.summary())
                        .size(12.0)
                        .color(self.pal.muted),
                );
                if ui.add(self.pill_btn("保存当前为我的方案", false)).clicked() {
                    if let Some(ref p) = self.game_dir.clone() {
                        let prof = capture_profile_from_game(p);
                        match save_profile(&prof) {
                            Ok(()) => {
                                let sum = prof.summary();
                                self.mod_profile = prof;
                                self.log(format!("已保存我的修改方案到 APPDATA（{sum}）。"));
                            }
                            Err(e) => self.log(format!("[错误] {e}")),
                        }
                    }
                }
                if ui.add(self.primary_btn("一键套用我的方案")).clicked() {
                    if self.mod_profile.is_empty() {
                        self.log("[提示] 尚未保存自定义方案，请先点击“保存当前为我的方案”。");
                    } else if let Some(ref p) = self.game_dir.clone() {
                        match apply_profile_to_game(p, &self.mod_profile) {
                            Ok(done) => {
                                self.reload_tweaker_values();
                                self.log(format!("已一键套用我的方案：{}", done.join("、")));
                            }
                            Err(e) => self.log(format!("[错误] {e}")),
                        }
                    }
                }
            });
        });

        ui.add_space(10.0);
        ui.columns(2, |cols| {
            self.card_frame().show(&mut cols[0], |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new("① 一键添加中文注释 + 汉化俄文").strong().color(self.pal.amber_text));
                ui.label("自动备份原 data 后，为 95+ 玩法 XML 的每个参数加上行下中文说明，并把 600+ 条俄文注释全译成中文。不会改动任何游戏数值。");
            });
            self.card_frame().show(&mut cols[1], |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new("解包 main.pak").strong().color(self.pal.amber_text));
                ui.label("仅适用于早期把资源打包进 main.pak 的版本（如果顶部显示“散装 data”，就不需要点它）。会自动备份原包再解压。");
            });
        });
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            self.card_frame().show(&mut cols[0], |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new("写入 MD 说明").strong().color(self.pal.amber_text));
                ui.label("在游戏根目录生成两份中文参考文档，解释无法直接加注释的 TXT / CSV 列含义（如升级经验表、难度表、科技树）与其他可改文件。");
            });
            self.card_frame().show(&mut cols[1], |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new("一键还原原版").strong().color(self.pal.amber_text));
                ui.label("从首次备份的 data_backup_orig 与 extras_backup_orig 完整恢复原文件（不会影响你的游戏存档；存档还原在“存档背包直改”页）。");
            });
        });

        ui.add_space(10.0);
        self.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new("导出 Steam 创意工坊 Mod 包（纯数据，不含 .exe / 个人路径）").strong());
            ui.label(
                egui::RichText::new("选「当前游戏改动」打包你现在的全部修改；选「轻度版 / 爽玩版」基于原版备份生成干净 Mod，不改动你当前游戏目录。")
                    .size(11.0)
                    .color(self.pal.muted),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("预设档位：");
                for pr in [WorkshopPreset::Current, WorkshopPreset::Lite, WorkshopPreset::Turbo] {
                    if ui.add(self.pill_btn(pr.label_cn(), self.ws_preset == pr)).clicked() {
                        self.ws_preset = pr;
                        self.ws_mod_name = pr.default_mod_name().to_string();
                        self.ws_title_cn = pr.default_title_cn().to_string();
                        self.ws_title_en = pr.default_title_en().to_string();
                    }
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("文件夹名:");
                ui.add_sized([180.0, 22.0], egui::TextEdit::singleline(&mut self.ws_mod_name));
                ui.add_space(8.0);
                ui.label("版本号:");
                ui.add_sized([80.0, 22.0], egui::TextEdit::singleline(&mut self.ws_version));
                ui.add_space(8.0);
                ui.label("作者:");
                ui.add_sized([140.0, 22.0], egui::TextEdit::singleline(&mut self.ws_author));
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("中文标题:");
                ui.add_sized([340.0, 22.0], egui::TextEdit::singleline(&mut self.ws_title_cn));
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("英文标题:");
                ui.add_sized([340.0, 22.0], egui::TextEdit::singleline(&mut self.ws_title_en));
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                let b_pick = ui.add(self.pill_btn("导出到选择目录...", false));
                self.reg_ref("@b_ws_export_pick", "button", "导出创意工坊Mod到目录", b_pick.rect);
                if b_pick.clicked() {
                    if let Some(ref gdir) = self.game_dir.clone() {
                        if let Some(parent) = rfd::FileDialog::new().set_title("选择 Mod 导出父目录").pick_folder() {
                            self.run_workshop_export(gdir, &parent);
                        }
                    } else {
                        self.log("[提示] 请先扫描或选择《打造世界》游戏目录。");
                    }
                }
                let b_mods = ui.add(self.primary_btn("一键导出到游戏 mods\\ 目录"));
                self.reg_ref("@b_ws_export_mods", "button", "一键导出到游戏mods目录", b_mods.rect);
                if b_mods.clicked() {
                    if let Some(ref gdir) = self.game_dir.clone() {
                        let mods_dir = gdir.join("mods");
                        let _ = std::fs::create_dir_all(&mods_dir);
                        self.run_workshop_export(gdir, &mods_dir);
                    } else {
                        self.log("[提示] 请先扫描或选择《打造世界》游戏目录。");
                    }
                }
            });
        });

        ui.add_space(10.0);
        self.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(strings(self.cfg.lang).log_title).strong());
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .max_height(180.0)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for line in &self.logs {
                        ui.label(line);
                    }
                });
        });
        });
        self.reg_ref("@s_overview", "scroll", "总览页滚动区", sa_ov.inner_rect);
    }

    fn run_workshop_export(&mut self, game_dir: &std::path::Path, target_parent: &std::path::Path) {
        let icon_bytes = Self::build_workshop_icon_640();
        let opts = WorkshopExportOptions {
            preset: self.ws_preset,
            mod_name: self.ws_mod_name.clone(),
            title_cn: self.ws_title_cn.clone(),
            title_en: self.ws_title_en.clone(),
            author: self.ws_author.clone(),
            version: self.ws_version.clone(),
        };
        match export_workshop_mod(game_dir, target_parent, &opts, icon_bytes.as_deref()) {
            Ok(res) => {
                self.log(format!(
                    "已导出创意工坊 Mod 包：{}（共 {} 个文件，{} KB，预设：{}）",
                    res.out_dir.display(),
                    res.file_count,
                    res.total_kb,
                    self.ws_preset.label_cn()
                ));
            }
            Err(e) => self.log(format!("[导出 Mod 失败] {e}")),
        }
    }

    fn build_workshop_icon_640() -> Option<Vec<u8>> {
        let raw = include_bytes!("../assets/icon.png");
        let img = image::load_from_memory(raw).ok()?.to_rgba8();
        let resized =
            image::imageops::resize(&img, 460, 460, image::imageops::FilterType::Lanczos3);
        let mut canvas = image::RgbaImage::from_pixel(640, 640, image::Rgba([253, 246, 236, 255]));
        let border = image::Rgba([234, 88, 12, 255]);
        for y in 14..626u32 {
            for x in 14..626u32 {
                if x < 28 || x >= 612 || y < 28 || y >= 612 {
                    canvas.put_pixel(x, y, border);
                }
            }
        }
        image::imageops::overlay(&mut canvas, &resized, 90, 90);
        let mut buf = Vec::new();
        let mut cur = std::io::Cursor::new(&mut buf);
        image::DynamicImage::ImageRgba8(canvas)
            .write_to(&mut cur, image::ImageFormat::Png)
            .ok()?;
        Some(buf)
    }

    fn draw_exp_levels(&mut self, ui: &mut egui::Ui) {
        ui.heading(strings(self.cfg.lang).exp_title);
        ui.add_space(6.0);

        let total_w = ui.available_width();
        let total_h = ui.available_height();
        let left_w = 342.0_f32.min((total_w * 0.36).max(300.0));
        let gap = 12.0_f32;
        let right_w = (total_w - left_w - gap).max(400.0);

        let (ok_bg, ok_fg, err_bg, err_fg, sub_bg) = if self.pal.is_dark {
            (
                egui::Color32::from_rgb(0x14, 0x33, 0x26),
                egui::Color32::from_rgb(0x6E, 0xE7, 0xB7),
                egui::Color32::from_rgb(0x3B, 0x1A, 0x1D),
                egui::Color32::from_rgb(0xFC, 0xA5, 0xA5),
                egui::Color32::from_rgb(0x1C, 0x1C, 0x22),
            )
        } else {
            (
                egui::Color32::from_rgb(0xEC, 0xFD, 0xF5),
                egui::Color32::from_rgb(0x06, 0x5F, 0x46),
                egui::Color32::from_rgb(0xFE, 0xF2, 0xF2),
                egui::Color32::from_rgb(0x99, 0x1B, 0x1B),
                egui::Color32::from_rgb(0xFA, 0xF4, 0xEC),
            )
        };

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;

            // ========== LEFT COLUMN: Tightly fitted exp.xml + Tech Tree + Node Browser ==========
            ui.allocate_ui_with_layout(
                egui::vec2(left_w, total_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_max_width(left_w);
                    egui::ScrollArea::vertical()
                        .id_salt("exp_left_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            // 1) Action XP (exp.xml)
                            self.card_frame().show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(egui::RichText::new("行为经验 (data/exp.xml)").strong().size(14.0));
                                ui.add_space(5.0);
                                egui::Grid::new("exp_grid")
                                    .num_columns(3)
                                    .spacing([8.0, 5.0])
                                    .show(ui, |ui| {
                                        ui.label(egui::RichText::new("行为").size(12.0).color(self.pal.muted));
                                        ui.label(egui::RichText::new("首次经验").size(12.0).color(self.pal.muted));
                                        ui.label(egui::RichText::new("重复经验").size(12.0).color(self.pal.muted));
                                        ui.end_row();
                                        for (cmd, lbl) in EXP_ITEMS {
                                            let entry = self
                                                .exp_vals
                                                .entry(cmd.to_string())
                                                .or_insert_with(|| ("0".to_string(), "0".to_string()));
                                            ui.label(egui::RichText::new(*lbl).size(12.5));
                                            ui.add(egui::TextEdit::singleline(&mut entry.0).desired_width(68.0));
                                            ui.add(egui::TextEdit::singleline(&mut entry.1).desired_width(68.0));
                                            ui.end_row();
                                        }
                                    });
                                ui.add_space(7.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(egui::RichText::new("乘倍:").size(12.0));
                                    for m in [2.0f32, 5.0, 10.0] {
                                        if ui.add(self.pill_btn(&format!("×{}", m as u32), false)).clicked() {
                                            for (_, (f, v)) in self.exp_vals.iter_mut() {
                                                if let Ok(n) = f.parse::<f32>() {
                                                    *f = ((n * m).round() as u64).to_string();
                                                }
                                                if let Ok(n) = v.parse::<f32>() {
                                                    *v = ((n * m).round() as u64).to_string();
                                                }
                                            }
                                        }
                                    }
                                    if ui.add(self.primary_btn("保存 exp.xml")).clicked() {
                                        if let Some(ref p) = self.game_dir.clone() {
                                            match save_exp(p, &self.exp_vals) {
                                                Ok(()) => {
                                                    self.mod_profile.exp = self.exp_vals.clone();
                                                    let _ = save_profile(&self.mod_profile);
                                                    self.log("已保存 data/exp.xml（并同步到方案快照）。");
                                                }
                                                Err(e) => self.log(format!("[错误] {e}")),
                                            }
                                        }
                                    }
                                });
                            });

                            ui.add_space(8.0);
                            // 2) Concise guide & shortcut to dedicated Tech Tree page
                            self.card_frame().show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(egui::RichText::new("科技树已独立为专页").strong().size(13.5));
                                ui.add_space(3.0);
                                ui.label(
                                    egui::RichText::new(
                                        "《打造世界》没有单节点经验字段。科技书倍率、完成门槛、钻石系数及 7 套 DLC 科技树（带图标）已移至左侧独立「科技树」页面集中展示。",
                                    )
                                    .size(11.5)
                                    .color(self.pal.muted),
                                );
                                ui.add_space(6.0);
                                if ui.add(self.pill_btn("打开科技树专页 →", true)).clicked() {
                                    self.page = Page::TechTree;
                                }
                            });
                        });
                },
            );

            // ========== RIGHT COLUMN: Spacious full-height Strictly Increasing XP Curve Editor ==========
            ui.allocate_ui_with_layout(
                egui::vec2(right_w, total_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_max_width(right_w);
                    let issues = validate_levels_strict(&self.levels);
                    let issue_map: HashMap<usize, String> = issues
                        .iter()
                        .map(|(idx, _, reason)| (*idx, reason.clone()))
                        .collect();

                    self.card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_min_height((total_h - 14.0).max(380.0));

                        // Header bar (title on its own line, actions wrapped cleanly below to avoid overlap)
                        ui.label(
                            egui::RichText::new(format!(
                                "升级经验曲线 (char_levels.txt · 共 {} 级)",
                                self.levels.len()
                            ))
                            .strong()
                            .size(14.5),
                        );
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                            if ui.add(self.primary_btn("保存曲线")).clicked() {
                                let cur_issues = validate_levels_strict(&self.levels);
                                if !cur_issues.is_empty() {
                                    let (_, bad_lv, ref reason) = cur_issues[0];
                                    self.log(format!(
                                        "[拦截] 发现 {} 处非递增/异常等级（如 LV {} {reason}），请先点击「一键修正为递增」再保存。",
                                        cur_issues.len(),
                                        bad_lv
                                    ));
                                } else if let Some(ref p) = self.game_dir.clone() {
                                    match save_levels(p, &self.levels) {
                                        Ok(()) => {
                                            self.mod_profile.levels = self.levels.clone();
                                            let _ = save_profile(&self.mod_profile);
                                            self.log(format!(
                                                "已保存 data/char_levels.txt（共 {} 级，已同步到方案快照）。",
                                                self.levels.len()
                                            ));
                                        }
                                        Err(e) => self.log(format!("[错误] {e}")),
                                    }
                                }
                            }
                            if ui.add(self.pill_btn("全50级舒适", false)).clicked() {
                                apply_comfort_preset_all(&mut self.levels);
                                self.log("已应用全等级舒适递增预设（2~15级平缓 + 16级起×1.18温和递增），点击保存曲线生效。");
                            }
                            if ui.add(self.pill_btn("2~15级预设", false)).clicked() {
                                for row in self.levels.iter_mut() {
                                    if let Some((_, v)) =
                                        FAST_LEVELS_2_15.iter().find(|(lv, _)| *lv == row.0)
                                    {
                                        row.1 = (*v).to_string();
                                    }
                                }
                                self.log("已填充 2~15 级平缓预设（16级以上未改动），点击保存曲线生效。");
                            }
                            if ui.add(self.pill_btn("原版恢复", false)).clicked() {
                                if let Some(ref p) = self.game_dir.clone() {
                                    match read_levels_backup(p) {
                                        Ok(orig) => {
                                            self.levels = orig;
                                            self.log("已从 data_backup_orig/char_levels.txt 载入原版曲线（点击保存曲线写入游戏）。");
                                        }
                                        Err(e) => self.log(format!("[错误] {e}")),
                                    }
                                }
                            }
                        });

                        ui.add_space(6.0);

                        // Curve Generator Sub-panel (no flat fixed-value overwrite!)
                        egui::Frame::none()
                            .fill(sub_bg)
                            .stroke(egui::Stroke::new(1.0_f32, self.pal.border))
                            .rounding(egui::Rounding::same(10.0))
                            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(egui::RichText::new("作用范围:").size(12.0).color(self.pal.muted));
                                    for (idx, lbl) in [(0usize, "2~15级"), (1, "16~50级"), (2, "全部≥2级")] {
                                        if ui.add(self.pill_btn(lbl, self.lv_batch_scope == idx)).clicked() {
                                            self.lv_batch_scope = idx;
                                        }
                                    }
                                    ui.add_space(10.0);
                                    ui.label(egui::RichText::new("递增算法:").size(12.0).color(self.pal.muted));
                                    for (idx, lbl) in [
                                        (0usize, "线性 (+步长)"),
                                        (1, "倍增 (×倍率)"),
                                        (2, "平滑幂次"),
                                    ] {
                                        if ui.add(self.pill_btn(lbl, self.lv_curve_mode == idx)).clicked() {
                                            self.lv_curve_mode = idx;
                                        }
                                    }
                                });
                                ui.add_space(5.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(egui::RichText::new("起始值").size(12.0));
                                    ui.add(egui::TextEdit::singleline(&mut self.lv_curve_start).desired_width(68.0));
                                    match self.lv_curve_mode {
                                        0 => {
                                            ui.label(egui::RichText::new("每级+步长").size(12.0));
                                            ui.add(egui::TextEdit::singleline(&mut self.lv_step_val).desired_width(62.0));
                                        }
                                        1 => {
                                            ui.label(egui::RichText::new("每级×倍率").size(12.0));
                                            ui.add(egui::TextEdit::singleline(&mut self.lv_ratio_val).desired_width(54.0));
                                        }
                                        _ => {
                                            ui.label(egui::RichText::new("递增系数").size(12.0));
                                            ui.add(egui::TextEdit::singleline(&mut self.lv_smooth_val).desired_width(54.0));
                                        }
                                    }
                                    if ui.add(self.pill_btn("生成递增曲线", true)).clicked() {
                                        let start = self.lv_curve_start.trim().parse::<u64>().unwrap_or(10).max(1);
                                        let param = match self.lv_curve_mode {
                                            0 => self.lv_step_val.trim().parse::<f64>().unwrap_or(100.0).max(1.0),
                                            1 => self.lv_ratio_val.trim().parse::<f64>().unwrap_or(1.25).max(1.01),
                                            _ => self.lv_smooth_val.trim().parse::<f64>().unwrap_or(40.0).max(1.0),
                                        };
                                        let (upd, casc) = generate_increasing_curve(
                                            &mut self.levels,
                                            self.lv_batch_scope,
                                            self.lv_curve_mode,
                                            start,
                                            param,
                                            self.lv_cascade_after,
                                        );
                                        let mode_nm = match self.lv_curve_mode {
                                            0 => "线性",
                                            1 => "倍增",
                                            _ => "平滑幂次",
                                        };
                                        self.log(format!(
                                            "已按「{mode_nm}」生成严格递增曲线：更新 {upd} 级，联动顺延 {casc} 级（点击保存曲线生效）。"
                                        ));
                                    }
                                    ui.add_space(6.0);
                                    ui.separator();
                                    ui.add_space(6.0);
                                    ui.label(egui::RichText::new("缩放倍率").size(12.0));
                                    ui.add(egui::TextEdit::singleline(&mut self.lv_batch_mul).desired_width(48.0));
                                    if ui.add(self.pill_btn("安全缩放", false)).clicked() {
                                        if let Ok(m) = self.lv_batch_mul.trim().parse::<f64>() {
                                            if m > 0.0 {
                                                let (upd, lifted) = scale_levels_strict(
                                                    &mut self.levels,
                                                    self.lv_batch_scope,
                                                    m,
                                                    self.lv_cascade_after,
                                                );
                                                self.log(format!(
                                                    "已按 ×{m} 安全缩放 {upd} 级（自动抬升 {lifted} 级以保持严格递增，点击保存曲线生效）。"
                                                ));
                                            }
                                        } else {
                                            self.lv_batch_mul = "0.5".to_string();
                                            self.log("缩放倍率输入无效，已重置为 0.5。");
                                        }
                                    }
                                    ui.checkbox(&mut self.lv_cascade_after, "联动后级");
                                });
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(egui::RichText::new("突破50级加人:").size(12.0).color(self.pal.muted));
                                    ui.label(egui::RichText::new("新增").size(12.0));
                                    ui.add(egui::TextEdit::singleline(&mut self.lv_add_count).desired_width(40.0));
                                    ui.label(egui::RichText::new("系数").size(12.0));
                                    ui.add(egui::TextEdit::singleline(&mut self.lv_add_coef).desired_width(36.0));
                                    let active_param = match self.lv_curve_mode {
                                        0 => self.lv_step_val.trim().parse::<f64>().unwrap_or(100.0).max(1.0),
                                        1 => self.lv_ratio_val.trim().parse::<f64>().unwrap_or(1.25).max(1.01),
                                        _ => self.lv_smooth_val.trim().parse::<f64>().unwrap_or(40.0).max(1.0),
                                    };
                                    if ui.add(self.pill_btn("+ 添加1级", false)).clicked() {
                                        let coef = self.lv_add_coef.clone();
                                        append_levels_strict(&mut self.levels, 1, &coef, self.lv_curve_mode, active_param);
                                        if let Some((lv, exp, _)) = self.levels.last() {
                                            self.log(format!("已递增追加 LV {lv}（经验 {exp}，点击保存曲线生效）。"));
                                        }
                                    }
                                    if ui.add(self.pill_btn("+ 批量添加", false)).clicked() {
                                        let cnt = self.lv_add_count.trim().parse::<u32>().unwrap_or(10).clamp(1, 200);
                                        let coef = self.lv_add_coef.clone();
                                        append_levels_strict(&mut self.levels, cnt, &coef, self.lv_curve_mode, active_param);
                                        self.log(format!("已按当前算法递增追加 {cnt} 级（当前共 {} 级，点击保存曲线生效）。", self.levels.len()));
                                    }
                                    if ui.add(self.pill_btn("删末级", false)).clicked() && self.levels.len() > 2 {
                                        if let Some((lv, _, _)) = self.levels.pop() {
                                            self.log(format!("已移除 LV {lv}（点击保存曲线生效）。"));
                                        }
                                    }
                                });
                            });

                        ui.add_space(6.0);

                        // Live monotonic validation banner
                        if issues.is_empty() {
                            let max_exp = self.levels.last().map(|r| r.1.as_str()).unwrap_or("0");
                            let max_lv = self.levels.last().map(|r| r.0).unwrap_or(0);
                            egui::Frame::none()
                                .fill(ok_bg)
                                .rounding(egui::Rounding::same(8.0))
                                .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "[OK] 严格递增校验通过：共 {} 级，每级均大于上一级（最高 LV {max_lv} = {max_exp}）",
                                                self.levels.len()
                                            ))
                                            .size(12.0)
                                            .color(ok_fg),
                                        );
                                    });
                                });
                        } else {
                            let sample: Vec<String> = issues
                                .iter()
                                .take(3)
                                .map(|(_, lv, r)| format!("LV {lv}({r})"))
                                .collect();
                            let more = if issues.len() > 3 {
                                format!(" 等 {} 处", issues.len())
                            } else {
                                String::new()
                            };
                            egui::Frame::none()
                                .fill(err_bg)
                                .rounding(egui::Rounding::same(8.0))
                                .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "[!] 曲线非递增：{}{more} — 下一级必须大于上一级",
                                                sample.join("、")
                                            ))
                                            .size(12.0)
                                            .color(err_fg)
                                            .strong(),
                                        );
                                        if ui.add(self.pill_btn("一键修正为递增", true)).clicked() {
                                            let fixed = fix_levels_strict(&mut self.levels);
                                            self.log(format!("已自动修正 {fixed} 处非递增/异常等级（每级至少比上级高12%且+1），点击保存曲线生效。"));
                                        }
                                    });
                                });
                        }

                        ui.add_space(6.0);

                        // Log-scaled mini curve preview bar chart
                        if self.levels.len() >= 2 {
                            let chart_w = ui.available_width();
                            let chart_h = 52.0_f32;
                            let (rect, resp) = ui.allocate_exact_size(
                                egui::vec2(chart_w, chart_h),
                                egui::Sense::hover(),
                            );
                            let painter = ui.painter_at(rect);
                            painter.rect_filled(rect, egui::Rounding::same(6.0), sub_bg);
                            painter.rect_stroke(rect, egui::Rounding::same(6.0), egui::Stroke::new(1.0_f32, self.pal.border));

                            let parsed: Vec<Option<u64>> = self
                                .levels
                                .iter()
                                .map(|r| r.1.trim().parse::<u64>().ok())
                                .collect();
                            let max_log = parsed
                                .iter()
                                .filter_map(|v| *v)
                                .map(|v| ((v as f64) + 1.0).ln())
                                .fold(1.0_f64, f64::max);
                            let n = parsed.len();
                            let pad_x = 6.0_f32;
                            let pad_y = 6.0_f32;
                            let inner_w = (rect.width() - pad_x * 2.0).max(10.0);
                            let inner_h = (rect.height() - pad_y * 2.0).max(10.0);
                            let slot_w = inner_w / (n as f32);
                            let bar_w = (slot_w - 1.5).max(1.5);

                            let hover_pos = resp.hover_pos();
                            let mut hovered_tip: Option<String> = None;

                            for (i, val_opt) in parsed.iter().enumerate() {
                                let x0 = rect.left() + pad_x + i as f32 * slot_w;
                                let is_bad = issue_map.contains_key(&i);
                                let frac = match val_opt {
                                    Some(v) => ((((v + 1) as f64).ln() / max_log) as f32).clamp(0.06, 1.0),
                                    None => 0.15,
                                };
                                let bh = inner_h * frac;
                                let bar_rect = egui::Rect::from_min_max(
                                    egui::pos2(x0, rect.bottom() - pad_y - bh),
                                    egui::pos2(x0 + bar_w, rect.bottom() - pad_y),
                                );
                                let color = if is_bad {
                                    egui::Color32::from_rgb(0xEF, 0x44, 0x44)
                                } else {
                                    self.pal.amber
                                };
                                painter.rect_filled(bar_rect, egui::Rounding::same(1.5), color);

                                if let Some(hp) = hover_pos {
                                    if hp.x >= x0 && hp.x < x0 + slot_w {
                                        let lv = self.levels[i].0;
                                        let exp_str = &self.levels[i].1;
                                        let diff_str = if i > 0 {
                                            match (val_opt, parsed[i - 1]) {
                                                (Some(cur), Some(prev)) if *cur > prev => format!(" (+{})", *cur - prev),
                                                (Some(cur), Some(prev)) => format!(" (异常: {}≤{})", *cur, prev),
                                                _ => String::new(),
                                            }
                                        } else {
                                            String::new()
                                        };
                                        hovered_tip = Some(format!("LV {lv}: {exp_str}{diff_str}"));
                                    }
                                }
                            }
                            if let Some(tip) = hovered_tip {
                                egui::show_tooltip_text(ui.ctx(), ui.layer_id(), egui::Id::new("lv_chart_tip"), tip);
                            }
                        }

                        ui.add_space(6.0);

                        // Compute per-row deltas before mutable iteration
                        let parsed_exps: Vec<Option<u64>> = self
                            .levels
                            .iter()
                            .map(|r| r.1.trim().parse::<u64>().ok())
                            .collect();

                        // Spacious full-height level table
                        let table_h = (ui.available_height() - 6.0).max(180.0);
                        egui::ScrollArea::vertical()
                            .id_salt("lv_grid_scroll")
                            .max_height(table_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                egui::Grid::new("lv_grid")
                                    .num_columns(5)
                                    .striped(true)
                                    .spacing([12.0, 4.0])
                                    .show(ui, |ui| {
                                        ui.label(egui::RichText::new("等级").strong().size(12.5));
                                        ui.label(egui::RichText::new("所需经验").strong().size(12.5));
                                        ui.label(egui::RichText::new("较上级差值 (+Δ)").strong().size(12.5));
                                        ui.label(egui::RichText::new("奖励系数").strong().size(12.5));
                                        ui.label(egui::RichText::new("状态").strong().size(12.5));
                                        ui.end_row();

                                        for (i, (lv, exp, coef)) in self.levels.iter_mut().enumerate() {
                                            ui.label(format!("LV {lv}"));
                                            ui.add_sized([156.0, 22.0], egui::TextEdit::singleline(exp));

                                            if i == 0 {
                                                ui.label(egui::RichText::new("初始级").size(11.5).color(self.pal.muted));
                                            } else {
                                                match (parsed_exps[i], parsed_exps[i - 1]) {
                                                    (Some(cur), Some(prev)) if cur > prev => {
                                                        ui.label(
                                                            egui::RichText::new(format!("+{}", cur - prev))
                                                                .size(12.0)
                                                                .color(ok_fg),
                                                        );
                                                    }
                                                    (Some(cur), Some(prev)) => {
                                                        let diff = cur as i128 - prev as i128;
                                                        ui.label(
                                                            egui::RichText::new(format!("{diff}"))
                                                                .size(12.0)
                                                                .color(err_fg)
                                                                .strong(),
                                                        );
                                                    }
                                                    _ => {
                                                        ui.label(
                                                            egui::RichText::new("无效")
                                                                .size(12.0)
                                                                .color(err_fg),
                                                        );
                                                    }
                                                }
                                            }

                                            ui.add_sized([58.0, 22.0], egui::TextEdit::singleline(coef));

                                            if let Some(reason) = issue_map.get(&i) {
                                                ui.label(
                                                    egui::RichText::new(format!("[!] {reason}"))
                                                        .size(11.5)
                                                        .color(err_fg)
                                                        .strong(),
                                                );
                                            } else {
                                                ui.label(egui::RichText::new("OK").size(11.5).color(ok_fg).strong());
                                            }
                                            ui.end_row();
                                        }
                                    });
                            });
                    });
                },
            );
        });
    }

    fn draw_worker_skills(&mut self, ui: &mut egui::Ui) {
        ui.heading(strings(self.cfg.lang).worker_title);
        ui.add_space(6.0);
        let mod_fg = if self.pal.is_dark {
            egui::Color32::from_rgb(0x4A, 0xDE, 0x80)
        } else {
            egui::Color32::from_rgb(0x15, 0x80, 0x3D)
        };

        // Quick profile snapshot bar (protects custom values across Steam updates)
        self.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("防重置方案:").strong());
                ui.label(
                    egui::RichText::new(self.mod_profile.summary())
                        .size(12.0)
                        .color(self.pal.muted),
                );
                if ui.add(self.pill_btn("一键套用我的方案", false)).clicked() {
                    if self.mod_profile.is_empty() {
                        self.log("[提示] 尚未保存自定义方案；点击任意保存按钮后会自动记录。");
                    } else if let Some(ref p) = self.game_dir.clone() {
                        match apply_profile_to_game(p, &self.mod_profile) {
                            Ok(done) => {
                                self.reload_tweaker_values();
                                self.log(format!("已恢复自定义方案：{}", done.join("、")));
                            }
                            Err(e) => self.log(format!("[错误] {e}")),
                        }
                    }
                }
                if ui.add(self.pill_btn("保存当前为方案", false)).clicked() {
                    if let Some(ref p) = self.game_dir.clone() {
                        let prof = capture_profile_from_game(p);
                        match save_profile(&prof) {
                            Ok(()) => {
                                self.mod_profile = prof;
                                self.log("已将当前全部数值快照保存到 APPDATA/CTW-ZHRust/profile.json。");
                            }
                            Err(e) => self.log(format!("[错误] {e}")),
                        }
                    }
                }
            });
        });
        ui.add_space(8.0);

        ui.columns(2, |cols| {
            self.card_frame().show(&mut cols[0], |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new("矮人基础属性 (creatures.xml → worker)").strong());
                ui.add_space(6.0);
                egui::Grid::new("worker_grid").num_columns(3).spacing([10.0, 6.0]).show(ui, |ui| {
                    for (k, lbl) in WORKER_PARAMS {
                        let v = self.worker_vals.entry(k.to_string()).or_default();
                        let orig = self.worker_orig.get(*k).map(|s| s.as_str()).unwrap_or("");
                        let is_mod = !orig.is_empty() && v.trim() != orig.trim();
                        ui.label(format!("{lbl} ({k})"));
                        ui.add_sized([92.0, 22.0], egui::TextEdit::singleline(v));
                        if is_mod {
                            ui.label(egui::RichText::new(format!("已改 · 原版 {orig}")).size(11.5).color(mod_fg));
                        } else if !orig.is_empty() {
                            ui.label(egui::RichText::new(format!("原版 {orig}")).size(11.5).color(self.pal.muted));
                        } else {
                            ui.label("");
                        }
                        ui.end_row();
                    }
                });
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("提示：行走/爬墙/爬梯速度建议 <= 原版 2 倍，过高易卡墙；保存时同步修改男矮人(worker)与女矮人(worker_female)。蛙仙人/美猴王等 10 位英雄在 creatures_5.xml，可点下方按钮一键同步。")
                        .color(self.pal.amber_text),
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.add(self.primary_btn("保存矮人属性")).clicked() {
                        if let Some(ref p) = self.game_dir.clone() {
                            match save_worker(p, &self.worker_vals) {
                                Ok(()) => {
                                    self.mod_profile.worker = self.worker_vals.clone();
                                    let _ = save_profile(&self.mod_profile);
                                    self.log("已保存 creatures.xml 的 worker 与 worker_female 属性（男/女矮人同步，并自动保存到我的方案快照）。");
                                }
                                Err(e) => self.log(format!("[错误] {e}")),
                            }
                        }
                    }
                    let bh = ui
                        .add(self.pill_btn("同步到全部英雄 (DLC)", false))
                        .on_hover_text("将左侧属性一键同步到 data/creatures_5.xml 中全部 10 位英雄（蛙仙人 hero_frog、美猴王 hero_monkey_king 等）。已召唤的旧英雄建议收起雕像重放或新开档生效。");
                    self.reg_ref("@b_sync_heroes", "button", "同步到全部英雄(DLC)", bh.rect);
                    if bh.clicked() {
                        if let Some(ref p) = self.game_dir.clone() {
                            match save_heroes(p, &self.worker_vals) {
                                Ok(n) => {
                                    self.log(format!("已将当前矮人属性同步到 creatures_5.xml 中全部 {n} 位英雄（含蛙仙人、美猴王等；旧存档建议重放雕像或新开档生效）。"));
                                }
                                Err(e) => self.log(format!("[同步英雄失败] {e}")),
                            }
                        }
                    }
                    if ui.add(self.pill_btn("恢复原版默认", false)).clicked() {
                        self.worker_vals = self.worker_orig.clone();
                        self.log("已填入原版 worker 默认值（点击保存写入 XML）。");
                    }
                });
            });

            self.card_frame().show(&mut cols[1], |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new("14 项技能倍率 (lang/Chinese/data/skills.xml)").strong());
                ui.add_space(6.0);
                egui::Grid::new("skills_grid").num_columns(6).spacing([8.0, 6.0]).show(ui, |ui| {
                    for (i, (k, lbl)) in SKILL_KEYS.iter().enumerate() {
                        let v = self.skill_vals.entry(k.to_string()).or_default();
                        let orig = self.skill_orig.get(*k).map(|s| s.as_str()).unwrap_or("");
                        let is_mod = !orig.is_empty() && v.trim() != orig.trim();
                        ui.label(format!("{lbl}"));
                        ui.add_sized([52.0, 22.0], egui::TextEdit::singleline(v));
                        if is_mod {
                            ui.label(egui::RichText::new(format!("({orig})")).size(10.5).color(mod_fg));
                        } else if !orig.is_empty() {
                            ui.label(egui::RichText::new(format!("({orig})")).size(10.5).color(self.pal.muted));
                        } else {
                            ui.label("");
                        }
                        if i % 2 == 1 {
                            ui.end_row();
                        }
                    }
                });
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("括号内为原版默认值；绿色表示已修改。")
                        .size(11.5)
                        .color(self.pal.muted),
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.add(self.primary_btn("保存技能倍率")).clicked() {
                        if let Some(ref p) = self.game_dir.clone() {
                            match save_skills(p, &self.skill_vals) {
                                Ok(()) => {
                                    self.mod_profile.skills = self.skill_vals.clone();
                                    let _ = save_profile(&self.mod_profile);
                                    self.log("已保存 skills.xml 技能倍率（并自动同步到我的方案快照）。");
                                }
                                Err(e) => self.log(format!("[错误] {e}")),
                            }
                        }
                    }
                    if ui.add(self.pill_btn("恢复原版默认", false)).clicked() {
                        self.skill_vals = self.skill_orig.clone();
                        self.log("已填入原版技能默认值（点击保存写入 XML）。");
                    }
                });
            });
        });
    }

    fn draw_multipliers(&mut self, ui: &mut egui::Ui) {
        ui.heading(strings(self.cfg.lang).mul_title);
        ui.add_space(6.0);
        let sa_mul = egui::ScrollArea::vertical()
            .id_salt("mul_page_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {

        self.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new("全局一键倍率（始终基于 data_backup_orig 重算，保留中文注释与男/女矮人属性）").strong());
            if let Some(ref gdir) = self.game_dir {
                if let Some(hint) = detect_applied_multipliers_hint(gdir) {
                    ui.add_space(2.0);
                    ui.label(
                        egui::RichText::new(format!("当前游戏文件实测：{hint}"))
                            .size(11.5)
                            .color(self.pal.amber_text),
                    );
                }
            }
            ui.label(
                egui::RichText::new("注意：点击应用会从原版备份重算 blocks*/creatures*/recipes*（会覆盖在「掉落编辑器」里对这三个文件的单独手改；输入框已自动记住上次倍率）。")
                    .size(11.0)
                    .color(self.pal.muted),
            );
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
            ui.horizontal(|ui| {
                if ui.add(self.primary_btn("应用以上倍率到主文件 + 全部 DLC 分文件")).clicked() {
                    if let Some(ref p) = self.game_dir.clone() {
                        let me = self.mul_extract.parse::<f32>().unwrap_or(1.0).max(0.01);
                        let mb = self.mul_bdrop.parse::<f32>().unwrap_or(1.0).max(0.01);
                        let mc = self.mul_cdrop.parse::<f32>().unwrap_or(1.0).max(0.01);
                        let mr = self.mul_recipe.parse::<f32>().unwrap_or(1.0).max(0.01);
                        let mut l = Vec::new();
                        match apply_multipliers(p, me, mb, mc, mr, &mut l) {
                            Ok(()) => {
                                self.mod_profile.multipliers = Some([
                                    self.mul_extract.clone(),
                                    self.mul_bdrop.clone(),
                                    self.mul_cdrop.clone(),
                                    self.mul_recipe.clone(),
                                ]);
                                let _ = save_profile(&self.mod_profile);
                                for m in l { self.log(m); }
                            }
                            Err(e) => self.log(format!("[错误] {e}")),
                        }
                    }
                }
            });
        });

        ui.add_space(10.0);
        self.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new("打造 / 合成速度（工作台进度条加速）").strong());
            ui.label(
                egui::RichText::new("Steam PC 版主要靠材料 craft_time=xN（如秘银锭 x40 改 x1）与工作台 efficiency（如木工台/锻炉/厨房 改 10），同时同步写入 freetoplay.xml 兜底。")
                    .size(11.0)
                    .color(self.pal.muted),
            );
            ui.add_space(6.0);
            egui::Grid::new("craft_speed_grid").num_columns(3).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label("材料打造耗时 (craft_time=xN)");
                ui.add(egui::TextEdit::singleline(&mut self.craft_time_target).desired_width(80.0));
                ui.label("1=最快(推荐)，原版秘银锭高达 x40");
                ui.end_row();

                ui.label("工作台/锻炉/厨房效率 (efficiency)");
                ui.add(egui::TextEdit::singleline(&mut self.craft_bench_eff).desired_width(80.0));
                ui.label("默认 1~4，改 10 或 20 进度条飞快");
                ui.end_row();

                ui.label("单材料基准秒数 (craft_time_ingredient)");
                ui.add(egui::TextEdit::singleline(&mut self.craft_ftp_ing).desired_width(80.0));
                ui.label("原版 20，改 1（freetoplay.xml）");
                ui.end_row();

                ui.label("其他工作台系数 (craft_ratio)");
                ui.add(egui::TextEdit::singleline(&mut self.craft_ftp_ratio).desired_width(80.0));
                ui.label("原版 10，改 1（freetoplay.xml）");
                ui.end_row();
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui.add(self.pill_btn("一键爽玩 preset (1/10/1/1)", false)).clicked() {
                    self.craft_time_target = "1".to_string();
                    self.craft_bench_eff = "10".to_string();
                    self.craft_ftp_ing = "1".to_string();
                    self.craft_ftp_ratio = "1".to_string();
                }
                let apply_r = ui.add(self.primary_btn("应用打造加速"));
                self.reg_ref("@b_craft_apply", "button", "应用打造加速", apply_r.rect);
                if apply_r.clicked() {
                    if let Some(ref p) = self.game_dir.clone() {
                        match apply_craft_speed(
                            p,
                            &self.craft_time_target,
                            &self.craft_bench_eff,
                            &self.craft_ftp_ing,
                            &self.craft_ftp_ratio,
                        ) {
                            Ok((nr, nd, fk)) => {
                                self.log(format!(
                                    "已应用打造加速：材料 craft_time={nr} 处，工作台 efficiency={nd} 台，freetoplay={}。",
                                    if fk { "已更新" } else { "无变化" }
                                ));
                            }
                            Err(e) => self.log(format!("[打造加速失败] {e}")),
                        }
                    }
                }
                if ui.add(self.pill_btn("恢复打造原版", false)).clicked() {
                    if let Some(ref p) = self.game_dir.clone() {
                        match restore_craft_speed(p) {
                            Ok((nr, nd, _)) => {
                                let (ct, ce, fi, fr) = read_craft_speed_settings(p);
                                self.craft_time_target = ct;
                                self.craft_bench_eff = ce;
                                self.craft_ftp_ing = fi;
                                self.craft_ftp_ratio = fr;
                                self.log(format!("已恢复打造原版（材料={nr}，工作台={nd}）。"));
                            }
                            Err(e) => self.log(format!("[恢复打造失败] {e}")),
                        }
                    }
                }
            });
        });

        ui.add_space(10.0);
        self.card_frame().show(ui, |ui| {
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
                ui.horizontal(|ui| {
            if ui.add(self.primary_btn("保存难度倍率")).clicked() {
                if let Some(ref p) = self.game_dir.clone() {
                    match save_difficulty(p, &self.diff_rows) {
                        Ok(()) => {
                            self.mod_profile.difficulty = self.diff_rows.clone();
                            let _ = save_profile(&self.mod_profile);
                            self.log("已保存 difficulty.csv（并同步到方案快照）。");
                        }
                        Err(e) => self.log(format!("[错误] {e}")),
                    }
                }
            }
                });
        });
        });
        self.reg_ref("@s_mul_page", "scroll", "全局倍率与打造页", sa_mul.inner_rect);
    }

    fn draw_backpack_rewards(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading(strings(self.cfg.lang).bp_title);
        ui.add_space(4.0);
        ui.columns(2, |cols| {
            // Left: starting items, quest award, world params
            egui::ScrollArea::vertical().id_salt("bp_left_scroll").show(&mut cols[0], |ui| {
                self.card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.set_width(ui.available_width());
                        ui.label(egui::RichText::new("开局自带道具（新开档）").strong());
                        if ui.add(self.pill_btn("+9999金币", false)).clicked() {
                            if let Some(x) = self.start_items.iter_mut().find(|(n, _)| n == "money") {
                                x.1 = 9999;
                            } else {
                                self.start_items.insert(0, ("money".to_string(), 9999));
                            }
                        }
                        if ui.add(self.primary_btn("保存开局")).clicked() {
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
                self.card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.qa_enabled, "砍树任务奖励（旧存档有效）");
                        if ui.add(self.primary_btn("保存任务奖励")).clicked() {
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
                        if ui.add(self.pill_btn("清空物品", false)).clicked() {
                            self.qa_items.clear();
                        }
                    });
                    self.draw_item_list_editor(ui, ctx, false);
                });

                ui.add_space(8.0);
                self.card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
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
                ui.horizontal(|ui| {
                    if ui.add(self.primary_btn("保存世界参数")).clicked() {
                        if let Some(ref p) = self.game_dir.clone() {
                            match save_world(p, &self.world_vals) {
                                Ok(()) => {
                                    self.mod_profile.world = self.world_vals.clone();
                                    let _ = save_profile(&self.mod_profile);
                                    self.log("已保存 world.xml 参数（并同步到方案快照）。");
                                }
                                Err(e) => self.log(format!("[错误] {e}")),
                            }
                        }
                    }
                });
                });

                ui.add_space(8.0);
                self.card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(egui::RichText::new("魔法与回蓝 (items*.xml + world.xml)").strong());
                    ui.label(
                        egui::RichText::new("回蓝速度在 world.xml 的 ManaRestoreTime（默认 180 秒，改 1 几乎秒回）；法术蓝耗与范围/时间在 items.xml / items_4.xml。法师装备自动回蓝 generate_mana 与药水回蓝 mana 可去「物品与属性」页改。")
                            .size(11.0)
                            .color(self.pal.muted),
                    );
                    ui.add_space(5.0);
                    ui.horizontal_wrapped(|ui| {
                        let mr = self.world_vals.entry("ManaRestoreTime".to_string()).or_default();
                        ui.label("回蓝耗时(秒):");
                        ui.add(egui::TextEdit::singleline(mr).desired_width(48.0));
                        let pt = self.world_vals.entry("DefaultMagicPortalTime".to_string()).or_default();
                        ui.label("传送门时长(秒):");
                        ui.add(egui::TextEdit::singleline(pt).desired_width(54.0));
                        ui.label("穿过扣秒:");
                        ui.add(egui::TextEdit::singleline(&mut self.magic_portal_dec).desired_width(40.0))
                            .on_hover_text("items.xml -> mportal -> decrease_time（原版 5 秒/人次，改 0 穿过不扣时间！）");
                        if ui.add(self.pill_btn("回蓝1秒", false)).clicked() {
                            self.world_vals.insert("ManaRestoreTime".to_string(), "1".to_string());
                        }
                        if ui.add(self.pill_btn("门不扣时", false)).clicked() {
                            self.magic_portal_dec = "0".to_string();
                        }
                        if ui.add(self.pill_btn("全法术0蓝耗", false)).clicked() {
                            for sp in &mut self.magic_spells {
                                sp.use_mana = "0".to_string();
                            }
                        }
                        if ui.add(self.pill_btn("全法术1蓝耗", false)).clicked() {
                            for sp in &mut self.magic_spells {
                                sp.use_mana = "1".to_string();
                            }
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.add(self.primary_btn("保存魔法与回蓝")).clicked() {
                            if let Some(ref p) = self.game_dir.clone() {
                                let mut w_sub = HashMap::new();
                                for k in ["ManaRestoreTime", "DefaultMagicPortalTime"] {
                                    if let Some(v) = self.world_vals.get(k) {
                                        w_sub.insert(k.to_string(), v.clone());
                                    }
                                }
                                let r1 = save_world(p, &w_sub);
                                let r2 = save_magic_spells(p, &self.magic_spells);
                                let r3 = save_mportal_decrease_time(p, &self.magic_portal_dec);
                                let all_zero = !self.magic_spells.is_empty()
                                    && self.magic_spells.iter().all(|s| s.use_mana.trim() == "0");
                                if all_zero {
                                    let _ = zero_all_spell_mana(p);
                                }
                                match (r1, r2, r3) {
                                    (Ok(()), Ok(n), Ok(_)) => {
                                        self.log(format!(
                                            "已保存回蓝/传送门时长/穿过扣秒({})，并更新 {n} 项法术参数（已自动备份）。",
                                            self.magic_portal_dec.trim()
                                        ));
                                    }
                                    (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
                                        self.log(format!("[保存魔法失败] {e}"));
                                    }
                                }
                            }
                        }
                        if ui.add(self.pill_btn("恢复魔法原版", false)).clicked() {
                            if let Some(ref p) = self.game_dir.clone() {
                                match restore_magic_from_backup(p) {
                                    Ok((n, wvals)) => {
                                        self.magic_spells = read_magic_spells(p);
                                        for (k, v) in wvals {
                                            self.world_vals.insert(k, v);
                                        }
                                        let pd = read_mportal_decrease_time(p);
                                        self.magic_portal_dec = if pd.is_empty() { "5".to_string() } else { pd };
                                        self.log(format!("已从备份恢复魔法原版（更新 {n} 项法术、回蓝速度与传送门扣秒）。"));
                                    }
                                    Err(e) => self.log(format!("[恢复魔法失败] {e}")),
                                }
                            }
                        }
                    });
                    ui.add_space(6.0);

                    let orig_map: HashMap<String, String> = self
                        .magic_orig
                        .iter()
                        .map(|o| (o.name.clone(), o.use_mana.clone()))
                        .collect();
                    let mod_col = if self.pal.is_dark {
                        egui::Color32::from_rgb(0x4A, 0xDE, 0x80)
                    } else {
                        egui::Color32::from_rgb(0x15, 0x80, 0x3D)
                    };
                    egui::Grid::new("magic_spells_grid")
                        .num_columns(5)
                        .striped(true)
                        .spacing([6.0, 4.0])
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new("法术").strong().size(11.5));
                            ui.label(egui::RichText::new("蓝耗").strong().size(11.5));
                            ui.label(egui::RichText::new("范围").strong().size(11.5));
                            ui.label(egui::RichText::new("时长").strong().size(11.5));
                            ui.label(egui::RichText::new("威力/数量").strong().size(11.5));
                            ui.end_row();

                            for sp in &mut self.magic_spells {
                                let orig_mana = orig_map.get(&sp.name).map(|s| s.as_str()).unwrap_or("");
                                let modified = !orig_mana.is_empty() && orig_mana != sp.use_mana;
                                let title = format!("{}", sp.cn_name);
                                let lbl = if modified {
                                    egui::RichText::new(title).size(11.5).color(mod_col).strong()
                                } else {
                                    egui::RichText::new(title).size(11.5)
                                };
                                ui.label(lbl).on_hover_text(format!(
                                    "{} ({})\n文件: data/{}\n原版蓝耗: {}",
                                    sp.cn_name,
                                    sp.name,
                                    sp.file_name,
                                    if orig_mana.is_empty() { "?" } else { orig_mana }
                                ));
                                ui.add(egui::TextEdit::singleline(&mut sp.use_mana).desired_width(36.0));
                                if sp.has_radius {
                                    ui.add(egui::TextEdit::singleline(&mut sp.radius).desired_width(36.0));
                                } else {
                                    ui.label(egui::RichText::new("-").color(self.pal.muted));
                                }
                                if sp.has_time {
                                    ui.add(egui::TextEdit::singleline(&mut sp.time).desired_width(42.0));
                                } else {
                                    ui.label(egui::RichText::new("-").color(self.pal.muted));
                                }
                                if !sp.power_key.is_empty() {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 2.0;
                                        ui.label(egui::RichText::new(if sp.power_key == "attack" { "攻" } else { "血" }).size(10.5).color(self.pal.muted));
                                        ui.add(egui::TextEdit::singleline(&mut sp.power_val).desired_width(40.0));
                                    });
                                } else if sp.has_count {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 2.0;
                                        ui.label(egui::RichText::new("数").size(10.5).color(self.pal.muted));
                                        ui.add(egui::TextEdit::singleline(&mut sp.count).desired_width(36.0));
                                    });
                                } else {
                                    ui.label(egui::RichText::new("-").color(self.pal.muted));
                                }
                                ui.end_row();
                            }
                        });
                });
            });

            // Right: visual game-style item backpack
            self.card_frame().show(&mut cols[1], |ui| {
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
                    if ui.add(self.pill_btn("清空", false)).clicked() {
                        self.bp_search.clear();
                        self.bp_page = 0;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    for &(cid, clbl) in CATEGORIES {
                        if ui.add(self.pill_btn(clbl, self.bp_cat == cid)).clicked() {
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

                let page_size = 42usize;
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
                            .fill(self.pal.slot_panel)
                            .rounding(egui::Rounding::same(10.0))
                            .inner_margin(egui::Margin::same(6.0))
                            .show(ui, |ui| {
                                let tile_w = 68.0_f32;
                                let gap_x = 4.0_f32;
                                let cols_n = ((ui.available_width() - 4.0) / (tile_w + gap_x)).floor().max(4.0) as usize;
                                let mut clicked_id = None;
                                let mut double_id = None;
                                for chunk in page_ids.chunks(cols_n) {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = gap_x;
                                        for id in chunk {
                                            let is_sel = self.bp_selected.as_deref() == Some(id.as_str());
                                            let tex = self.get_icon(ctx, id);
                                            let cn = self.item_cn(id).to_string();
                                            let desc = self.item_desc(id).to_string();
                                            let short: String = if cn.chars().count() > 5 {
                                                format!("{}…", cn.chars().take(4).collect::<String>())
                                            } else {
                                                cn.clone()
                                            };
                                            let frame_resp = egui::Frame::none()
                                                .fill(if is_sel { self.pal.slot_sel } else { self.pal.slot_bg })
                                                .stroke(egui::Stroke::new(
                                                    if is_sel { 1.5_f32 } else { 1.0_f32 },
                                                    if is_sel { self.pal.amber } else { egui::Color32::from_rgb(0x4B, 0x52, 0x60) },
                                                ))
                                                .rounding(egui::Rounding::same(6.0))
                                                .inner_margin(egui::Margin::same(3.0))
                                                .show(ui, |ui| {
                                                    ui.set_min_size(egui::vec2(tile_w - 6.0, 62.0));
                                                    ui.set_max_width(tile_w - 6.0);
                                                    ui.vertical_centered(|ui| {
                                                        if let Some(tid) = tex {
                                                            ui.add(egui::Image::new((tid, egui::vec2(44.0, 44.0))));
                                                        } else {
                                                            ui.add_sized([44.0, 44.0], egui::Label::new(egui::RichText::new("?").size(22.0).color(egui::Color32::GRAY)));
                                                        }
                                                        ui.label(egui::RichText::new(short).size(10.5).color(egui::Color32::WHITE));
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
                                        }
                                    });
                                    ui.add_space(4.0);
                                }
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
                    if ui.add(self.pill_btn(strings(self.cfg.lang).prev_page, false)).clicked() && self.bp_page > 0 {
                        self.bp_page -= 1;
                    }
                    ui.label(format!("第 {}/{} 页（共 {} 件）", self.bp_page + 1, total_pages, filtered.len()));
                    if ui.add(self.pill_btn(strings(self.cfg.lang).next_page, false)).clicked() && self.bp_page + 1 < total_pages {
                        self.bp_page += 1;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("数量：");
                    ui.add(egui::TextEdit::singleline(&mut self.bp_qty).desired_width(56.0));
                    for q in [1, 10, 99] {
                        if ui.add(self.pill_btn(&q.to_string(), false)).clicked() {
                            self.bp_qty = q.to_string();
                        }
                    }
                    if ui.add(self.primary_btn("添加选中")).clicked() {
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
        ui.heading(strings(self.cfg.lang).save_title);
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
            if ui.add(self.pill_btn(strings(self.cfg.lang).refresh_lbl, false)).clicked() { self.refresh_saves(); }
            if ui.add(self.pill_btn("打开存档目录", false)).clicked() {
                Self::open_in_explorer(&default_saves_root());
            }
            if ui.add(self.pill_btn("还原此存档", false)).clicked() {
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
            if ui.checkbox(&mut self.sav_only_owned, strings(self.cfg.lang).only_owned).changed() {
                self.sav_page = 0;
            }
            ui.label("搜索：");
            if ui.add(egui::TextEdit::singleline(&mut self.sav_search).desired_width(170.0)).changed() {
                self.sav_page = 0;
            }
            for &(cid, clbl) in CATEGORIES {
                let r = ui.add(self.pill_btn(clbl, self.sav_cat == cid));
                self.reg_ref(&format!("@c_sav_{cid}"), "tab", clbl, r.rect);
                if r.clicked() {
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

        let gap_x = 4.0_f32;
        let base_tile_w = 72.0_f32;
        let inner_avail = (ui.available_width() - 30.0).max(460.0);
        let cols_n = (inner_avail / (base_tile_w + gap_x)).floor().max(6.0) as usize;
        let tile_w = ((inner_avail - gap_x * (cols_n as f32 - 1.0)) / cols_n as f32 - 3.0).max(62.0);
        let page_size = cols_n * 5;
        let total_pages = ((filtered.len() + page_size - 1) / page_size).max(1);
        if self.sav_page >= total_pages {
            self.sav_page = total_pages - 1;
        }
        let s0 = self.sav_page * page_size;
        let s1 = (s0 + page_size).min(filtered.len());
        let page_items = if s0 < filtered.len() { filtered[s0..s1].to_vec() } else { Vec::new() };

        let sav_grid_out = egui::ScrollArea::vertical()
            .id_salt("sav_grid_scroll")
            .max_height((ui.available_height() - 138.0).max(200.0))
            .show(ui, |ui| {
                egui::Frame::none()
                    .fill(self.pal.slot_panel)
                    .rounding(egui::Rounding::same(10.0))
                    .inner_margin(egui::Margin::same(6.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let mut clicked = None;
                        for chunk in page_items.chunks(cols_n) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap_x;
                                for (id, qty) in chunk {
                                    let is_sel = self.sav_selected.as_deref() == Some(id.as_str());
                                    let is_mod = self.sav_pending.contains_key(id);
                                    let bg = if is_sel { self.pal.slot_sel } else if is_mod { self.pal.slot_mod } else { self.pal.slot_bg };
                                    let bd = if is_sel { self.pal.amber } else if is_mod { egui::Color32::from_rgb(0xF5, 0x9E, 0x0B) } else { egui::Color32::from_rgb(0x4B, 0x52, 0x60) };
                                    let tex = self.get_icon(ctx, id);
                                    let cn = self.item_cn(id).to_string();
                                    let short: String = if cn.chars().count() > 5 {
                                        format!("{}…", cn.chars().take(4).collect::<String>())
                                    } else {
                                        cn.clone()
                                    };
                                    let fr = egui::Frame::none()
                                        .fill(bg)
                                        .stroke(egui::Stroke::new(if is_sel || is_mod { 1.5_f32 } else { 1.0_f32 }, bd))
                                        .rounding(egui::Rounding::same(6.0))
                                        .inner_margin(egui::Margin::same(3.0))
                                        .show(ui, |ui| {
                                            ui.set_min_size(egui::vec2(tile_w - 6.0, 72.0));
                                            ui.set_max_width(tile_w - 6.0);
                                            ui.vertical_centered(|ui| {
                                                if let Some(tid) = tex {
                                                    ui.add(egui::Image::new((tid, egui::vec2(46.0, 46.0))));
                                                } else {
                                                    ui.add_sized([46.0, 46.0], egui::Label::new(egui::RichText::new("?").size(22.0).color(egui::Color32::GRAY)));
                                                }
                                                ui.label(egui::RichText::new(short).size(10.5).color(egui::Color32::WHITE));
                                                let qc = if is_mod { egui::Color32::from_rgb(0xFD, 0xE0, 0x47) } else if *qty > 0 { egui::Color32::from_rgb(0x86, 0xEF, 0xAC) } else { egui::Color32::GRAY };
                                                ui.label(egui::RichText::new(format!("×{qty}")).size(10.5).strong().color(qc));
                                            });
                                        });
                                    let resp = fr.response.interact(egui::Sense::click());
                                    if resp.clicked() {
                                        clicked = Some((id.clone(), *qty));
                                    }
                                    resp.on_hover_text(format!("{cn} ({id})\n当前数量：{qty}"));
                                }
                            });
                            ui.add_space(4.0);
                        }
                        if let Some((id, q)) = clicked {
                            self.sav_selected = Some(id);
                            self.sav_qty = q.to_string();
                        }
                    });
            });
        self.reg_ref(
            "@s_sav_grid",
            "scroll",
            "存档背包网格",
            sav_grid_out.inner_rect,
        );

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.add(self.pill_btn(strings(self.cfg.lang).prev_page, false)).clicked() && self.sav_page > 0 { self.sav_page -= 1; }
            ui.label(format!("第 {}/{} 页（共 {} 项）", self.sav_page + 1, total_pages, filtered.len()));
            if ui.add(self.pill_btn(strings(self.cfg.lang).next_page, false)).clicked() && self.sav_page + 1 < total_pages { self.sav_page += 1; }
        });

        let cat_label = CATEGORIES
            .iter()
            .find(|&&(cid, _)| cid == self.sav_cat)
            .map(|&(_, clbl)| clbl)
            .unwrap_or("全部");
        let bulk_ids: Vec<String> = filtered.iter().map(|(id, _)| id.clone()).collect();
        let bulk_scope = if !kw.is_empty() {
            format!("批量改「{cat_label}」搜索结果（{} 项）：", bulk_ids.len())
        } else if self.sav_only_owned {
            format!("批量改「{cat_label}」现有库存（{} 项）：", bulk_ids.len())
        } else {
            format!("批量改「{cat_label}」全部（{} 项）：", bulk_ids.len())
        };

        self.card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let lbl = self
                    .sav_selected
                    .as_deref()
                    .map(|id| format!("{} ({id})", self.item_cn(id)))
                    .unwrap_or_else(|| "点击上方物品图标修改".to_string());
                ui.label(egui::RichText::new(lbl).strong());
                ui.add(egui::TextEdit::singleline(&mut self.sav_qty).desired_width(88.0));
                for q in [0u32, 50, 99, 999, 9999] {
                    if ui.add(self.pill_btn(&q.to_string(), false)).clicked() {
                        self.sav_qty = q.to_string();
                        self.stage_sav_qty();
                    }
                }
                if ui.add(self.pill_btn("暂存", false)).clicked() {
                    self.stage_sav_qty();
                }
                ui.separator();
                ui.label(egui::RichText::new(format!("待保存: {}", self.sav_pending.len())).color(self.pal.amber_text));
                if !self.sav_pending.is_empty() && ui.add(self.pill_btn("清空暂存", false)).clicked() {
                    self.sav_pending.clear();
                    if let Some(sel) = self.sav_selected.as_deref() {
                        let orig = self
                            .sav_records
                            .iter()
                            .find(|r| r.item_id == sel)
                            .map(|r| r.count)
                            .unwrap_or(0);
                        self.sav_qty = orig.to_string();
                    }
                    self.log("已清空所有待保存的背包暂存修改。");
                }
                if ui.add(self.primary_btn(strings(self.cfg.lang).save_btn)).clicked() {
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

            ui.add_space(4.0);
            ui.separator();
            ui.add_space(2.0);

            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(&bulk_scope)
                        .strong()
                        .color(self.pal.amber_text),
                )
                .on_hover_text("会统一修改上方当前分类与筛选条件下的全部物品（跨所有分页），先暂存到「待保存」，点「保存修改到存档」才写入硬盘。");
                ui.add(egui::TextEdit::singleline(&mut self.sav_bulk_qty).desired_width(88.0))
                    .on_hover_text("输入任意非负整数数量，点右侧「一键修改本类」即可批量暂存。");
                for q in [0u32, 50, 99, 999, 9999] {
                    let tip = if q == 0 {
                        "将当前筛选全部物品设为 0（仅暂存，可点「清空暂存」撤销）"
                    } else {
                        "一键将当前筛选全部物品暂存为此数量"
                    };
                    if ui
                        .add(self.pill_btn(&q.to_string(), false))
                        .on_hover_text(tip)
                        .clicked()
                    {
                        self.sav_bulk_qty = q.to_string();
                        self.stage_sav_bulk(&bulk_ids);
                    }
                }
                let btn_txt = format!("一键修改本类 ({} 项)", bulk_ids.len());
                let resp = ui
                    .add_enabled(
                        !bulk_ids.is_empty(),
                        self.primary_btn(&btn_txt),
                    )
                    .on_hover_text("将当前分类筛选结果中的所有物品数量统一暂存为左侧输入的数量；确认无误后点上方「保存修改到存档」写入硬盘。");
                self.reg_ref("@b_sav_bulk", "button", &btn_txt, resp.rect);
                if resp.clicked() {
                    self.stage_sav_bulk(&bulk_ids);
                }
            });
        });
    }

    fn stage_sav_bulk(&mut self, item_ids: &[String]) {
        if item_ids.is_empty() {
            self.log("当前分类筛选结果为空，没有可批量修改的物品。");
            return;
        }
        let Ok(nq) = self.sav_bulk_qty.trim().parse::<u32>() else {
            self.log("批量修改失败：请输入有效的非负整数数量。");
            return;
        };
        let nq = nq.min(99_999_999);
        let orig_map: HashMap<&str, u32> = self
            .sav_records
            .iter()
            .map(|r| (r.item_id.as_str(), r.count))
            .collect();
        let mut staged = 0usize;
        let mut reverted = 0usize;
        for id in item_ids {
            let orig = orig_map.get(id.as_str()).copied().unwrap_or(0);
            if nq == orig {
                if self.sav_pending.remove(id).is_some() {
                    reverted += 1;
                }
            } else {
                self.sav_pending.insert(id.clone(), nq);
                staged += 1;
            }
        }
        if let Some(sel) = self.sav_selected.as_deref() {
            if item_ids.iter().any(|id| id == sel) {
                self.sav_qty = nq.to_string();
            }
        }
        let cat_label = CATEGORIES
            .iter()
            .find(|&&(cid, _)| cid == self.sav_cat)
            .map(|&(_, clbl)| clbl)
            .unwrap_or("全部");
        if reverted > 0 {
            self.log(format!(
                "已批量暂存「{cat_label}」{staged} 项为 {nq}（还原原值 {reverted} 项），点「保存修改到存档」生效。"
            ));
        } else {
            self.log(format!(
                "已批量暂存「{cat_label}」{staged} 项为 {nq}，点「保存修改到存档」生效。"
            ));
        }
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
        ui.heading(strings(self.cfg.lang).dwarf_title);
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let cur = self
                .saves
                .get(self.selected_save)
                .map(|s| s.display_text())
                .unwrap_or_else(|| "未找到存档".to_string());
            let mut pick = None;
            egui::ComboBox::from_id_salt("dwarf_sav_combo")
                .width(420.0)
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
            let r_btn = ui.add(self.pill_btn(strings(self.cfg.lang).refresh_lbl, false));
            self.reg_ref("@b_dwarf_refresh", "button", "刷新存档矮人", r_btn.rect);
            if r_btn.clicked() {
                self.refresh_saves();
                self.log(format!("已重新读取存档矮人装备与状态（共 {} 名）。", self.dwarves.len()));
            }
            if ui.add(self.pill_btn("打开存档目录", false)).clicked() {
                Self::open_in_explorer(&default_saves_root());
            }
        });
        ui.add_space(2.0);
        let male = self.dwarves.iter().filter(|d| d.creature_type == "worker").count();
        let female = self.dwarves.len().saturating_sub(male);
        ui.label(format!(
            "当前存档矮人：共 {} 名（男 {male} / 女 {female}）  |  玩家可控矮人仅男/女 2 种，职业差异来自 14 种技能与装备。",
            self.dwarves.len()
        ));
        ui.add_space(8.0);

        let avail_h = (ui.available_height() - 10.0).max(400.0);
        ui.horizontal_top(|ui| {
            // Fixed-width left dwarf list (220px)
            ui.allocate_ui_with_layout(
                egui::vec2(220.0, avail_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    self.card_frame().show(ui, |ui| {
                        ui.set_width(192.0);
                        ui.set_min_height(avail_h - 30.0);
                        ui.label(egui::RichText::new("矮人列表（点击切换）").strong());
                        ui.add_space(6.0);
                        egui::ScrollArea::vertical()
                            .id_salt("dwarf_list_scroll")
                            .max_height(avail_h - 70.0)
                            .show(ui, |ui| {
                                for (i, d) in self.dwarves.iter().enumerate() {
                                    let sk: String = d
                                        .skills
                                        .iter()
                                        .map(|s| skill_cn(s))
                                        .collect::<Vec<_>>()
                                        .join("、");
                                    let sk = if sk.is_empty() { "无专精".to_string() } else { sk };
                                    let txt = format!("#{:02} {} — {}", d.index, d.gender_cn, sk);
                                    if ui
                                        .add_sized([186.0, 28.0], egui::SelectableLabel::new(i == self.selected_dwarf, txt))
                                        .clicked()
                                    {
                                        self.selected_dwarf = i;
                                    }
                                }
                            });
                    });
                },
            );

            ui.add_space(10.0);

            // Right game-style paper-doll panel (clean fixed slot sizes!)
            let right_w = ui.available_width().max(520.0);
            ui.allocate_ui_with_layout(
                egui::vec2(right_w, avail_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::Frame::none()
                        .fill(self.pal.slot_panel)
                        .rounding(egui::Rounding::same(14.0))
                        .inner_margin(egui::Margin::same(18.0))
                        .show(ui, |ui| {
                            ui.set_width((right_w - 36.0).max(480.0));
                            ui.set_min_height(avail_h - 36.0);
                            let Some(d) = self.dwarves.get(self.selected_dwarf).cloned() else {
                                ui.label(egui::RichText::new("未检测到玩家矮人").color(egui::Color32::GRAY));
                                return;
                            };
                            let sk: String = d.skills.iter().map(|s| skill_cn(s)).collect::<Vec<_>>().join("、");
                            let sk = if sk.is_empty() { "无专精".to_string() } else { sk };

                            // Center the 3-column paper-doll group horizontally
                            let slot_w = 114.0_f32;
                            let slot_h = 74.0_f32;
                            let center_w = 186.0_f32;
                            let gap = 22.0_f32;
                            let total_w = slot_w * 2.0 + center_w + gap * 2.0;
                            let pad = ((ui.available_width() - total_w) * 0.5).max(0.0);

                            ui.horizontal(|ui| {
                                ui.add_space(pad);

                                // Left 4 primary slots
                                ui.vertical(|ui| {
                                    for (idx, lbl) in [(0, "头盔"), (1, "护甲"), (2, "靴子"), (3, "副手")] {
                                        self.draw_equip_slot(ui, ctx, lbl, &d.slots_primary[idx], slot_w, slot_h);
                                        ui.add_space(6.0);
                                    }
                                });

                                ui.add_space(gap);

                                // Center dwarf status card (exact fixed width)
                                ui.allocate_ui_with_layout(
                                    egui::vec2(center_w, slot_h * 4.0 + 18.0),
                                    egui::Layout::top_down(egui::Align::Center),
                                    |ui| {
                                        egui::Frame::none()
                                            .fill(self.pal.center_card)
                                            .stroke(egui::Stroke::new(1.5_f32, self.pal.amber))
                                            .rounding(egui::Rounding::same(12.0))
                                            .inner_margin(egui::Margin::same(12.0))
                                            .show(ui, |ui| {
                                                ui.set_width(center_w - 24.0);
                                                ui.set_height(slot_h * 4.0 - 6.0);
                                                ui.vertical(|ui| {
                                                    let sym = if d.creature_type == "worker" { "♂" } else { "♀" };
                                                    let col = if d.creature_type == "worker" {
                                                        egui::Color32::from_rgb(0x60, 0xA5, 0xFA)
                                                    } else {
                                                        egui::Color32::from_rgb(0xF4, 0x72, 0xB6)
                                                    };
                                                    ui.add_space(14.0);
                                                    ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                                                        ui.label(egui::RichText::new(sym).size(48.0).color(col).strong());
                                                        ui.add_space(4.0);
                                                        ui.label(egui::RichText::new(format!("#{:02} {}", d.index, d.gender_cn)).size(16.0).color(egui::Color32::WHITE).strong());
                                                        ui.label(egui::RichText::new(format!("({})", d.creature_type)).size(11.0).color(egui::Color32::from_rgb(0x9C, 0xA3, 0xAF)));
                                                        ui.add_space(16.0);
                                                        ui.label(egui::RichText::new(format!("生命 {:.1}", d.hp)).size(12.0).color(egui::Color32::from_rgb(0x86, 0xEF, 0xAC)).strong());
                                                        let hp_frac = (d.hp / 10.0).clamp(0.0, 1.0);
                                                        let (hrect, _) = ui.allocate_exact_size(egui::vec2(126.0, 8.0), egui::Sense::hover());
                                                        ui.painter().rect_filled(hrect, egui::Rounding::same(4.0), egui::Color32::from_rgb(0x1F, 0x29, 0x37));
                                                        let mut hfill = hrect;
                                                        hfill.set_width(hrect.width() * hp_frac);
                                                        ui.painter().rect_filled(hfill, egui::Rounding::same(4.0), egui::Color32::from_rgb(0x22, 0xC5, 0x5E));

                                                        ui.add_space(10.0);
                                                        ui.label(egui::RichText::new(format!("饱食 {:.1}", d.satiety)).size(12.0).color(egui::Color32::from_rgb(0xFD, 0xE0, 0x47)).strong());
                                                        let sat_frac = (d.satiety / 10.0).clamp(0.0, 1.0);
                                                        let (srect, _) = ui.allocate_exact_size(egui::vec2(126.0, 8.0), egui::Sense::hover());
                                                        ui.painter().rect_filled(srect, egui::Rounding::same(4.0), egui::Color32::from_rgb(0x1F, 0x29, 0x37));
                                                        let mut sfill = srect;
                                                        sfill.set_width(srect.width() * sat_frac);
                                                        ui.painter().rect_filled(sfill, egui::Rounding::same(4.0), egui::Color32::from_rgb(0xEA, 0xB3, 0x08));

                                                        ui.add_space(16.0);
                                                        ui.label(egui::RichText::new("已学技能").size(10.5).color(egui::Color32::from_rgb(0x9C, 0xA3, 0xAF)));
                                                        ui.label(egui::RichText::new(sk).size(13.0).color(egui::Color32::WHITE).strong());
                                                    });
                                                });
                                            });
                                    },
                                );

                                ui.add_space(gap);

                                // Right 4 primary slots
                                ui.vertical(|ui| {
                                    for (idx, lbl) in [(4, "备用"), (5, "挂件"), (6, "工具"), (7, "主手")] {
                                        self.draw_equip_slot(ui, ctx, lbl, &d.slots_primary[idx], slot_w, slot_h);
                                        ui.add_space(6.0);
                                    }
                                });
                            });

                            ui.add_space(18.0);
                            let sec_w = 88.0_f32;
                            let sec_h = 72.0_f32;
                            let sec_gap = 8.0_f32;
                            let sec_total = sec_w * 4.0 + sec_gap * 3.0;
                            let sec_pad = ((ui.available_width() - sec_total) * 0.5).max(0.0);

                            ui.horizontal(|ui| {
                                ui.add_space(sec_pad);
                                ui.label(egui::RichText::new("备用武器 / 额外装备栏（槽位 8~15）").color(egui::Color32::from_rgb(0xCB, 0xD5, 0xE1)).size(12.0).strong());
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.add_space(sec_pad);
                                egui::Grid::new("dwarf_sec_grid").spacing([sec_gap, sec_gap]).show(ui, |ui| {
                                    for (i, id) in d.slots_secondary.iter().enumerate() {
                                        self.draw_equip_slot(ui, ctx, &format!("槽 {}", i + 8), id, sec_w, sec_h);
                                        if i == 3 {
                                            ui.end_row();
                                        }
                                    }
                                });
                            });
                        });
                },
            );
        });
    }

    fn draw_equip_slot(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, title: &str, item_id: &str, w: f32, h: f32) {
        let tex = if item_id.is_empty() { None } else { self.get_icon(ctx, item_id) };
        let cn = if item_id.is_empty() { "（空）".to_string() } else { self.item_cn(item_id).to_string() };
        let short: String = if cn.chars().count() > 6 {
            format!("{}…", cn.chars().take(6).collect::<String>())
        } else {
            cn.clone()
        };
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect(
            rect,
            egui::Rounding::same(8.0),
            self.pal.slot_bg,
            egui::Stroke::new(1.0_f32, self.pal.slot_border),
        );
        painter.text(
            egui::pos2(rect.center().x, rect.top() + 11.0),
            egui::Align2::CENTER_CENTER,
            title,
            egui::FontId::proportional(10.0),
            egui::Color32::from_rgb(0x9C, 0xA3, 0xAF),
        );
        if let Some(tid) = tex {
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(rect.center().x, rect.center().y + 1.0),
                egui::vec2(32.0, 32.0),
            );
            painter.image(
                tid,
                icon_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        } else if !item_id.is_empty() {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "?",
                egui::FontId::proportional(16.0),
                egui::Color32::GRAY,
            );
        }
        let name_col = if item_id.is_empty() {
            egui::Color32::from_rgb(0x6B, 0x72, 0x80)
        } else {
            egui::Color32::from_rgb(0xF9, 0xFA, 0xFB)
        };
        painter.text(
            egui::pos2(rect.center().x, rect.bottom() - 11.0),
            egui::Align2::CENTER_CENTER,
            &short,
            egui::FontId::proportional(10.5),
            name_col,
        );
        if !item_id.is_empty() {
            resp.on_hover_text(format!("{title}：{cn} ({item_id})"));
        }
    }

    fn draw_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let tr = strings(self.cfg.lang);
        ui.heading(tr.settings_title);
        ui.add_space(6.0);

        egui::ScrollArea::vertical().id_salt("settings_scroll").show(ui, |ui| {
            // 1. Theme switcher
            self.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new(tr.theme_section).size(15.0).strong());
                ui.add_space(3.0);
                ui.label(egui::RichText::new(tr.theme_hint).color(self.pal.muted));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    self.theme_icon_btn(ui, ctx, ThemeMode::Light, 50.0, tr.tip_light);
                    ui.add_space(8.0);
                    self.theme_icon_btn(ui, ctx, ThemeMode::Dark, 50.0, tr.tip_dark);
                    ui.add_space(8.0);
                    self.theme_icon_btn(ui, ctx, ThemeMode::System, 50.0, tr.tip_system);
                    ui.add_space(16.0);
                    let cur = match self.cfg.theme_mode {
                        ThemeMode::Light => tr.theme_light_cur,
                        ThemeMode::Dark => tr.theme_dark_cur,
                        ThemeMode::System => tr.theme_sys_cur,
                    };
                    ui.label(egui::RichText::new(cur).strong().color(self.pal.amber_text));
                });
            });

            ui.add_space(8.0);

            // 2. Language switcher (4 languages)
            self.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new(tr.lang_section).size(15.0).strong());
                ui.add_space(3.0);
                ui.label(egui::RichText::new(tr.lang_hint).color(self.pal.muted));
                ui.add_space(10.0);
                let mut picked_lang = None;
                ui.horizontal_wrapped(|ui| {
                    for &lang in Lang::ALL {
                        if ui.add(self.pill_btn(lang.label(), self.cfg.lang == lang)).clicked() {
                            picked_lang = Some(lang);
                        }
                    }
                });
                if let Some(l) = picked_lang {
                    self.set_lang(l);
                }
            });

            ui.add_space(8.0);

            // 3. Check for Updates
            let target_tag = match &self.update_status {
                Some(UpdateResult::Available { tag, .. }) => tag.clone(),
                _ => format!("v{}", env!("CARGO_PKG_VERSION")),
            };
            self.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(tr.update_section).size(15.0).strong());
                    egui::Frame::none()
                        .fill(self.pal.amber_soft)
                        .rounding(egui::Rounding::same(99.0))
                        .inner_margin(egui::Margin::symmetric(8.0, 2.0))
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new(format!("v{}", env!("CARGO_PKG_VERSION"))).size(11.0).color(self.pal.amber_text).strong());
                        });
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut self.cfg.auto_check_update, tr.auto_update_lbl).changed() {
                        save_config(&self.cfg);
                    }
                    ui.add_space(12.0);
                    if ui.add(self.primary_btn(tr.btn_check_update)).clicked() && !self.update_checking {
                        self.trigger_update_check();
                    }
                    if ui.add(self.pill_btn(tr.btn_open_github, false)).clicked() {
                        open_url(RELEASES_URL);
                    }
                });
                ui.add_space(6.0);
                if self.update_checking {
                    ui.label(egui::RichText::new(tr.update_checking).color(self.pal.muted));
                } else if let Some(ref st) = self.update_status {
                    match st {
                        UpdateResult::UpToDate(tag) => {
                            ui.label(egui::RichText::new(format!("{} ({tag})", tr.update_latest)).color(egui::Color32::from_rgb(0x16, 0xA3, 0x4A)).strong());
                        }
                        UpdateResult::Available { tag, page_url } => {
                            let url = page_url.clone();
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(format!("{}{tag}", tr.update_new_prefix)).color(self.pal.amber).strong());
                                if ui.add(self.pill_btn("GitHub Release", true)).clicked() {
                                    open_url(&url);
                                }
                            });
                        }
                        UpdateResult::Error(err) => {
                            ui.label(egui::RichText::new(format!("{}{err}", tr.update_fail_prefix)).color(egui::Color32::from_rgb(0xDC, 0x26, 0x26)));
                        }
                    }
                }
                if let Some((done, total)) = self.dl_progress {
                    ui.add_space(6.0);
                    let frac = if total > 0 { (done as f32 / total as f32).clamp(0.0, 1.0) } else { 0.0 };
                    let txt = if total > 0 {
                        format!("静默下载中：{:.2} / {:.2} MB ({:.0}%)", done as f64 / 1_048_576.0, total as f64 / 1_048_576.0, frac * 100.0)
                    } else {
                        format!("静默下载中：{:.2} MB", done as f64 / 1_048_576.0)
                    };
                    ui.add(egui::ProgressBar::new(frac).text(txt).animate(true));
                }
                if let Some(ref err) = self.dl_error {
                    ui.label(egui::RichText::new(format!("下载失败：{err}")).color(egui::Color32::from_rgb(0xDC, 0x26, 0x26)));
                }
                if let Some(new_exe) = self.dl_ready_path.clone() {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("新版本已下载完成！").color(egui::Color32::from_rgb(0x16, 0xA3, 0x4A)).strong());
                        if ui.add(self.primary_btn("立即重启并安装更新")).clicked() {
                            match apply_downloaded_update(&new_exe) {
                                Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                                Err(e) => self.log(format!("[安装失败] {e}")),
                            }
                        }
                    });
                }
            });

            ui.add_space(8.0);

            // 4. GitHub Mirror Accelerated Download cards (gh-proxy.org style!)
            self.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new(tr.mirror_section).size(15.0).strong());
                ui.add_space(3.0);
                ui.label(egui::RichText::new(tr.mirror_hint).color(self.pal.muted));
                ui.add_space(8.0);

                for (idx, node) in MIRRORS.iter().enumerate() {
                    let url = build_exe_url(&target_tag, idx);
                    let is_active = self.cfg.mirror_idx == idx;
                    egui::Frame::none()
                        .fill(self.pal.slot_panel)
                        .stroke(egui::Stroke::new(
                            if is_active { 1.5_f32 } else { 1.0_f32 },
                            if is_active { self.pal.amber } else { self.pal.slot_border },
                        ))
                        .rounding(egui::Rounding::same(10.0))
                        .inner_margin(egui::Margin::same(12.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                egui::Frame::none()
                                    .fill(egui::Color32::from_rgb(0x13, 0x4E, 0x4A))
                                    .rounding(egui::Rounding::same(99.0))
                                    .inner_margin(egui::Margin::symmetric(8.0, 2.0))
                                    .show(ui, |ui| {
                                        ui.label(egui::RichText::new(node.label).size(11.0).color(egui::Color32::from_rgb(0x5E, 0xEA, 0xD4)).strong());
                                    });
                                if node.recommended {
                                    egui::Frame::none()
                                        .fill(egui::Color32::from_rgb(0x78, 0x35, 0x0F))
                                        .rounding(egui::Rounding::same(99.0))
                                        .inner_margin(egui::Margin::symmetric(8.0, 2.0))
                                        .show(ui, |ui| {
                                            ui.label(egui::RichText::new(node.badge).size(11.0).color(egui::Color32::from_rgb(0xFD, 0xBA, 0x74)).strong());
                                        });
                                } else {
                                    ui.label(egui::RichText::new(node.badge).size(11.0).color(egui::Color32::from_rgb(0x9C, 0xA3, 0xAF)));
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(egui::RichText::new(node.desc).size(11.0).color(egui::Color32::from_rgb(0x9C, 0xA3, 0xAF)));
                                });
                            });
                            ui.add_space(6.0);
                            egui::Frame::none()
                                .fill(egui::Color32::from_rgb(0x18, 0x1A, 0x20))
                                .rounding(egui::Rounding::same(6.0))
                                .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(egui::RichText::new(&url).monospace().size(11.0).color(egui::Color32::from_rgb(0xE5, 0xE7, 0xEB)));
                                });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                if ui.add(self.pill_btn(tr.btn_copy_link, false)).clicked() {
                                    ui.output_mut(|o| o.copied_text = url.clone());
                                    self.cfg.mirror_idx = idx;
                                    save_config(&self.cfg);
                                    self.log(tr.copied_toast);
                                }
                                if ui.add(self.primary_btn("静默下载并更新")).clicked() && self.dl_rx.is_none() {
                                    self.cfg.mirror_idx = idx;
                                    save_config(&self.cfg);
                                    self.start_silent_download(url.clone());
                                }
                                if ui.add(self.pill_btn(tr.btn_open_download, false)).clicked() {
                                    self.cfg.mirror_idx = idx;
                                    save_config(&self.cfg);
                                    open_url(&url);
                                }
                            });
                        });
                    ui.add_space(6.0);
                }
            });

            ui.add_space(8.0);

            // 5. AI & MCP Universal Access
            self.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new("AI & MCP 通用接入（支持任意 AI）").size(15.0).strong());
                ui.add_space(3.0);
                ui.label(
                    egui::RichText::new("标准 MCP stdio（ctw-mcp.exe）+ 本机 127.0.0.1 桥接联动。可直接让 Antigravity、Claude、Cursor、Windsurf、Cline、Codex、Gemini CLI 等修改游戏并热刷新窗口。")
                        .size(11.5)
                        .color(self.pal.muted),
                );
                ui.add_space(6.0);

                let mut en = self.cfg.enable_mcp_bridge;
                if ui.checkbox(&mut en, "启动时开启本地 AI 联动桥接（127.0.0.1，改后重启生效）").changed() {
                    self.cfg.enable_mcp_bridge = en;
                    save_config(&self.cfg);
                    self.log(if en {
                        "已开启本地 AI 联动桥接（重启后生效）。"
                    } else {
                        "已关闭本地 AI 联动桥接（重启后生效）。"
                    });
                }

                let mcp_exe = Self::detect_mcp_exe_path();
                let mcp_exists = mcp_exe.is_file();
                let mcp_real = mcp_exe.to_string_lossy().replace('\\', "/");
                let mcp_placeholder = "<你的程序目录>/ctw-mcp.exe";
                let mcp_preview = if self.mcp_show_real_path {
                    mcp_real.as_str()
                } else {
                    mcp_placeholder
                };
                ui.add_space(4.0);
                let bridge_status = if let Some(ref b) = self.bridge {
                    format!("桥接在线：http://127.0.0.1:{}（已启用本机 Token 校验）", b.port)
                } else {
                    "桥接未启动（可在上方勾选并重启）".to_string()
                };
                ui.label(egui::RichText::new(bridge_status).size(12.0));
                ui.label(
                    egui::RichText::new(format!(
                        "MCP 程序：{}（{}，自动识别同目录，每人电脑路径不同）",
                        if self.mcp_show_real_path { mcp_real.as_str() } else { "ctw-mcp.exe" },
                        if mcp_exists { "已找到" } else { "未找到，请与 CTW-ZHRust.exe 放同目录" }
                    ))
                    .size(11.5)
                    .color(if mcp_exists { self.pal.ink } else { self.pal.amber_text }),
                );
                ui.checkbox(&mut self.mcp_show_real_path, "预览显示本机真实路径（默认脱敏，方便截图分享）");
                ui.add_space(4.0);

                let mcp_json_preview = serde_json::to_string_pretty(&serde_json::json!({
                    "mcpServers": {
                        "ctw": {
                            "command": mcp_preview,
                            "args": []
                        }
                    }
                }))
                .unwrap_or_default();
                let mcp_json_local = serde_json::to_string_pretty(&serde_json::json!({
                    "mcpServers": {
                        "ctw": {
                            "command": mcp_real,
                            "args": []
                        }
                    }
                }))
                .unwrap_or_default();
                let mcp_json_template = serde_json::to_string_pretty(&serde_json::json!({
                    "mcpServers": {
                        "ctw": {
                            "command": mcp_placeholder,
                            "args": []
                        }
                    }
                }))
                .unwrap_or_default();

                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(0x18, 0x1A, 0x20))
                    .rounding(egui::Rounding::same(6.0))
                    .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            egui::RichText::new(&mcp_json_preview)
                                .monospace()
                                .size(11.0)
                                .color(egui::Color32::from_rgb(0xE5, 0xE7, 0xEB)),
                        );
                    });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.add(self.primary_btn("复制本机可用 MCP 配置")).clicked() {
                        ctx.copy_text(mcp_json_local);
                        self.log("已复制本机实际路径的 MCP 配置到剪贴板（仅本机使用，不会上传）。");
                    }
                    if ui.add(self.pill_btn("复制通用模板（脱敏）", false)).clicked() {
                        ctx.copy_text(mcp_json_template);
                        self.log("已复制脱敏通用模板（含 <你的程序目录> 占位符），可直接分享给其他人。");
                    }
                    if ui.add(self.pill_btn("复制 AI 调用示例", false)).clicked() {
                        let demo = "请先调用 ctw_status 检查我的《打造世界》目录和桥接状态，然后帮我把骑士剑改成吸血20%且攻击x3，再切到物品与属性页定位骑士剑给我看。";
                        ctx.copy_text(demo.to_string());
                        self.log("已复制 AI 调用示例提示词。");
                    }
                    if let Some(ref b) = self.bridge {
                        if ui.add(self.pill_btn("复制 HTTP 桥接信息", false)).clicked() {
                            let info = serde_json::to_string_pretty(&serde_json::json!({
                                "url": format!("http://127.0.0.1:{}", b.port),
                                "token_header": "X-CTW-Token",
                                "token": b.token,
                                "endpoints": ["GET /health", "GET /state", "POST /rpc"]
                            }))
                            .unwrap_or_default();
                            ctx.copy_text(info);
                            self.log("已复制本地 HTTP 桥接地址与 Token（仅限本机访问，勿公开截图）。");
                        }
                    }
                });
            });

            ui.add_space(8.0);

            // 6. Quick paths & About
            self.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new(tr.shortcuts_section).size(15.0).strong());
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(self.pill_btn(tr.open_dir, false)).clicked() {
                        if let Some(ref p) = self.game_dir {
                            Self::open_in_explorer(p);
                        }
                    }
                    if ui.add(self.pill_btn("重建索引", false)).clicked() {
                        self.rebuild_all_index();
                    }
                    if ui.add(self.pill_btn(tr.btn_open_saves, false)).clicked() {
                        Self::open_in_explorer(&default_saves_root());
                    }
                });
            });

            ui.add_space(8.0);
            self.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new(tr.about_section).size(15.0).strong());
                ui.add_space(4.0);
                ui.label(format!("CTW-ZHRust v{}", env!("CARGO_PKG_VERSION")));
                ui.label("License: MIT + NO CLAUDE License (MITNC-1.0)");
                ui.hyperlink(REPO_URL);
            });
        });
    }

    fn detect_mcp_exe_path() -> PathBuf {
        if let Ok(cur) = std::env::current_exe() {
            if let Some(dir) = cur.parent() {
                let p = dir.join(if cfg!(windows) { "ctw-mcp.exe" } else { "ctw-mcp" });
                return p;
            }
        }
        PathBuf::from(if cfg!(windows) { "ctw-mcp.exe" } else { "ctw-mcp" })
    }

    fn resolve_page_token(tok: &str) -> Option<Page> {
        let low = tok.trim().to_ascii_lowercase();
        match low.as_str() {
            "@p1" | "p1" | "overview" => Some(Page::Overview),
            "@p2" | "p2" | "explevels" | "exp" => Some(Page::ExpLevels),
            "@p3" | "p3" | "techtree" | "tech" => Some(Page::TechTree),
            "@p4" | "p4" | "workerskills" | "worker" | "skills" => Some(Page::WorkerSkills),
            "@p5" | "p5" | "multipliers" | "mul" => Some(Page::Multipliers),
            "@p6" | "p6" | "dropseditor" | "drops" => Some(Page::DropsEditor),
            "@p7" | "p7" | "itemsmod" | "items" => Some(Page::ItemsMod),
            "@p8" | "p8" | "backpackrewards" | "backpack" | "world" => Some(Page::BackpackRewards),
            "@p9" | "p9" | "extras" | "lua" | "components" => Some(Page::Extras),
            "@p10" | "p10" | "saveeditor" | "save" => Some(Page::SaveEditor),
            "@p11" | "p11" | "dwarves" => Some(Page::Dwarves),
            "@p12" | "p12" | "settings" => Some(Page::Settings),
            _ => None,
        }
    }

    fn build_bridge_state_json(&self) -> serde_json::Value {
        let p_idx = Self::page_index(self.page);
        let meta = page_meta(p_idx);
        serde_json::json!({
            "ok": true,
            "app": "CTW-ZHRust",
            "version": env!("CARGO_PKG_VERSION"),
            "space": if self.is_qa { "qa" } else { "user" },
            "read_only": self.is_qa,
            "stealth_exstyle": format!("0x{:08X}", self.qa_stealth_exstyle),
            "window_size": self.last_viewport_size,
            "page_ref": meta.ref_id,
            "page_key": meta.page_key,
            "page_title": meta.title,
            "game_dir": self.game_dir.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
            "state": self.current_ai_state_summary(),
            "catalog_count": self.catalog.len(),
            "imod_count": self.imod_items.len(),
            "drop_count": self.drop_targets.len(),
            "save_count": self.saves.len(),
            "toast": self.toast,
        })
    }

    fn poll_bridge(&mut self) {
        let mut cmds = Vec::new();
        if let Some(ref b) = self.bridge {
            while let Ok(cmd) = b.rx.try_recv() {
                cmds.push(cmd);
            }
        } else {
            return;
        }
        let dirty_state = !cmds.is_empty();
        for cmd in cmds {
            let ans = self.handle_bridge_cmd(&cmd.req);
            let _ = cmd.reply.send(ans);
        }
        let should_sync = dirty_state
            || self
                .last_bridge_sync
                .map(|t| t.elapsed() >= std::time::Duration::from_millis(350))
                .unwrap_or(true);
        if should_sync {
            let snap = self.build_bridge_state_json();
            if let Some(ref b) = self.bridge {
                b.update_state(snap);
            }
            self.last_bridge_sync = Some(std::time::Instant::now());
        }
    }

    fn handle_bridge_cmd(&mut self, req: &serde_json::Value) -> serde_json::Value {
        let action = req.get("action").and_then(|v| v.as_str()).unwrap_or("state");
        match action {
            "state" => self.build_bridge_state_json(),
            "snapshot" => {
                let p_idx = Self::page_index(self.page);
                let meta = page_meta(p_idx);
                serde_json::json!({
                    "ok": true,
                    "page_ref": meta.ref_id,
                    "page_title": meta.title,
                    "window_size": self.last_viewport_size,
                    "count": self.ui_refs.len(),
                    "refs": self.ui_refs,
                })
            }
            "navigate" => {
                let target = req.get("page").and_then(|v| v.as_str()).unwrap_or("");
                if let Some(p) = Self::resolve_page_token(target) {
                    self.page = p;
                    match p {
                        Page::ItemsMod if self.imod_items.is_empty() || self.bind_entries.is_empty() => {
                            self.reload_items_mod();
                        }
                        Page::DropsEditor if self.drop_targets.is_empty() => {
                            self.reload_drops_mode(false);
                        }
                        _ => {}
                    }
                    let meta = page_meta(Self::page_index(p));
                    self.log(format!("AI 桥接已切换到 {} ({})", meta.title, meta.ref_id));
                    serde_json::json!({ "ok": true, "page_ref": meta.ref_id, "page_key": meta.page_key })
                } else {
                    serde_json::json!({ "ok": false, "error": format!("未知页面标识: {target}") })
                }
            }
            "focus_item" => {
                let id_q = req.get("item_id").and_then(|v| v.as_str()).unwrap_or("").trim();
                let kind = req.get("kind").and_then(|v| v.as_str()).unwrap_or("item");
                if id_q.is_empty() {
                    return serde_json::json!({ "ok": false, "error": "缺少 item_id" });
                }
                match kind {
                    "block" | "creature" => {
                        let dk = if kind == "creature" { DropKind::Creature } else { DropKind::Block };
                        self.drop_kind = dk;
                        self.reload_drops_mode(false);
                        self.drop_search.clear();
                        self.drop_show_subparts = true;
                        self.drop_only_with_items = false;
                        self.page = Page::DropsEditor;
                        let ql = id_q.to_lowercase();
                        if let Some((idx, t)) = self
                            .drop_targets
                            .iter()
                            .enumerate()
                            .find(|(_, t)| t.name.eq_ignore_ascii_case(id_q))
                            .or_else(|| {
                                self.drop_targets.iter().enumerate().find(|(_, t)| {
                                    t.name.to_lowercase().contains(&ql)
                                        || t.display_name.to_lowercase().contains(&ql)
                                })
                            })
                        {
                            self.drop_selected = idx;
                            self.drop_tgt_page = idx / 36;
                            let name = format!("{} ({})", t.display_name, t.name);
                            self.log(format!("AI 桥接已定位掉落目标: {name}"));
                            serde_json::json!({ "ok": true, "page_ref": "@p6", "matched": name })
                        } else {
                            serde_json::json!({ "ok": false, "error": format!("未找到掉落目标: {id_q}") })
                        }
                    }
                    "bind" => {
                        if self.bind_entries.is_empty() {
                            self.reload_items_mod();
                        }
                        self.page = Page::ItemsMod;
                        self.imod_tab = 1;
                        self.bind_filter = 0;
                        self.bind_map_filter = "all_map";
                        self.bind_search = id_q.to_string();
                        self.log(format!("AI 桥接已定位跨图绑定: {id_q}"));
                        serde_json::json!({ "ok": true, "page_ref": "@p7", "filter": id_q })
                    }
                    _ => {
                        if self.imod_items.is_empty() {
                            self.reload_items_mod();
                        }
                        self.page = Page::ItemsMod;
                        self.imod_tab = 0;
                        self.imod_cat = "all";
                        self.imod_dlc_filter = "all_dlc";
                        self.imod_map_filter = "all_map";
                        self.imod_search.clear();
                        let ql = id_q.to_lowercase();
                        if let Some((idx, m)) = self
                            .imod_items
                            .iter()
                            .enumerate()
                            .find(|(_, m)| m.name.eq_ignore_ascii_case(id_q))
                            .or_else(|| {
                                self.imod_items.iter().enumerate().find(|(_, m)| {
                                    m.name.to_lowercase().contains(&ql)
                                        || m.cn_name.to_lowercase().contains(&ql)
                                })
                            })
                        {
                            self.imod_selected = idx;
                            self.imod_page = idx / 36;
                            let name = format!("{} ({})", m.cn_name, m.name);
                            self.log(format!("AI 桥接已定位物品: {name}"));
                            serde_json::json!({ "ok": true, "page_ref": "@p7", "matched": name })
                        } else {
                            serde_json::json!({ "ok": false, "error": format!("未找到物品: {id_q}") })
                        }
                    }
                }
            }
            "reload" => {
                let scope = req.get("scope").and_then(|v| v.as_str()).unwrap_or("all");
                match scope {
                    "items" => self.reload_items_mod(),
                    "drops" => self.reload_drops_mode(true),
                    "tweaker" => {
                        self.reload_tweaker_values();
                        self.mod_profile = load_profile();
                    }
                    "saves" => {
                        self.refresh_saves();
                        if let Some(sp) = self.sav_path.clone() {
                            self.load_save(sp);
                        }
                    }
                    "profile" => {
                        self.mod_profile = load_profile();
                    }
                    _ => {
                        self.reload_tweaker_values();
                        self.reload_items_mod();
                        self.reload_drops_mode(false);
                        self.refresh_saves();
                        self.mod_profile = load_profile();
                    }
                }
                if let Some(msg) = req.get("message").and_then(|v| v.as_str()) {
                    if !msg.is_empty() {
                        self.log(msg.to_string());
                    }
                } else {
                    self.log(format!("AI 桥接已刷新数据 ({scope})。"));
                }
                serde_json::json!({ "ok": true, "scope": scope })
            }
            "click" => {
                let (x, y, used_ref) = match self.resolve_target_pos(req) {
                    Ok(v) => v,
                    Err(e) => return serde_json::json!({ "ok": false, "error": e }),
                };
                let is_double = req.get("double").and_then(|v| v.as_bool()).unwrap_or(false);
                let button = match req.get("button").and_then(|v| v.as_str()).unwrap_or("left") {
                    "right" | "secondary" => egui::PointerButton::Secondary,
                    "middle" => egui::PointerButton::Middle,
                    _ => egui::PointerButton::Primary,
                };
                let pos = egui::pos2(x, y);
                let mods = egui::Modifiers::NONE;
                self.synthetic_input_queue.push_back(vec![egui::Event::PointerMoved(pos)]);
                self.synthetic_input_queue.push_back(vec![egui::Event::PointerButton { pos, button, pressed: true, modifiers: mods }]);
                self.synthetic_input_queue.push_back(vec![egui::Event::PointerButton { pos, button, pressed: false, modifiers: mods }]);
                if is_double {
                    self.synthetic_input_queue.push_back(vec![egui::Event::PointerButton { pos, button, pressed: true, modifiers: mods }]);
                    self.synthetic_input_queue.push_back(vec![egui::Event::PointerButton { pos, button, pressed: false, modifiers: mods }]);
                }
                serde_json::json!({ "ok": true, "queued": "click", "ref": used_ref, "x": x, "y": y, "double": is_double })
            }
            "hover" => {
                let (x, y, used_ref) = match self.resolve_target_pos(req) {
                    Ok(v) => v,
                    Err(e) => return serde_json::json!({ "ok": false, "error": e }),
                };
                let pos = egui::pos2(x, y);
                self.synthetic_input_queue.push_back(vec![egui::Event::PointerMoved(pos)]);
                self.synthetic_input_queue.push_back(vec![egui::Event::PointerMoved(pos)]);
                serde_json::json!({ "ok": true, "queued": "hover", "ref": used_ref, "x": x, "y": y })
            }
            "scroll" => {
                let (x, y, used_ref) = match self.resolve_target_pos(req) {
                    Ok(v) => v,
                    Err(e) => return serde_json::json!({ "ok": false, "error": e }),
                };
                let dx = req.get("dx").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let dy = req.get("dy").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let pos = egui::pos2(x, y);
                self.synthetic_input_queue.push_back(vec![egui::Event::PointerMoved(pos)]);
                // Split large scroll into smooth steps so ScrollArea inertia & clamping behave naturally
                let steps = ((dx.abs().max(dy.abs()) / 120.0).ceil() as usize).clamp(1, 12);
                let step_delta = egui::vec2(dx / steps as f32, dy / steps as f32);
                for _ in 0..steps {
                    self.synthetic_input_queue.push_back(vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: step_delta,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]);
                }
                serde_json::json!({ "ok": true, "queued": "scroll", "ref": used_ref, "x": x, "y": y, "dx": dx, "dy": dy, "steps": steps })
            }
            "drag" => {
                let x1 = req.get("x1").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let y1 = req.get("y1").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let x2 = req.get("x2").and_then(|v| v.as_f64()).unwrap_or(x1 as f64) as f32;
                let y2 = req.get("y2").and_then(|v| v.as_f64()).unwrap_or(y1 as f64) as f32;
                let steps = req.get("steps").and_then(|v| v.as_u64()).unwrap_or(8).clamp(2, 30) as usize;
                let mods = egui::Modifiers::NONE;
                let p1 = egui::pos2(x1, y1);
                let p2 = egui::pos2(x2, y2);
                self.synthetic_input_queue.push_back(vec![egui::Event::PointerMoved(p1)]);
                self.synthetic_input_queue.push_back(vec![egui::Event::PointerButton { pos: p1, button: egui::PointerButton::Primary, pressed: true, modifiers: mods }]);
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    let cur = egui::pos2(x1 + (x2 - x1) * t, y1 + (y2 - y1) * t);
                    self.synthetic_input_queue.push_back(vec![egui::Event::PointerMoved(cur)]);
                }
                self.synthetic_input_queue.push_back(vec![egui::Event::PointerButton { pos: p2, button: egui::PointerButton::Primary, pressed: false, modifiers: mods }]);
                serde_json::json!({ "ok": true, "queued": "drag", "steps": steps })
            }
            "type" => {
                let txt = req.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string();
                self.synthetic_input_queue.push_back(vec![egui::Event::Text(txt.clone())]);
                serde_json::json!({ "ok": true, "queued": "type", "text": txt })
            }
            "resize" => {
                let w = req.get("width").and_then(|v| v.as_f64()).unwrap_or(1200.0).clamp(960.0, 2560.0) as f32;
                let h = req.get("height").and_then(|v| v.as_f64()).unwrap_or(760.0).clamp(620.0, 1600.0) as f32;
                self.pending_viewport_size = Some(egui::vec2(w, h));
                serde_json::json!({ "ok": true, "width": w, "height": h })
            }
            "close" => {
                self.pending_close = true;
                serde_json::json!({ "ok": true, "closing": true })
            }
            "notify" => {
                let msg = req.get("message").and_then(|v| v.as_str()).unwrap_or("");
                if !msg.is_empty() {
                    self.log(msg.to_string());
                }
                serde_json::json!({ "ok": true })
            }
            "screenshot" => {
                let out_path = if let Some(s) = req.get("path").and_then(|v| v.as_str()) {
                    let t = s.trim();
                    if !t.is_empty() {
                        PathBuf::from(t)
                    } else {
                        ctw_core::app_data_dir()
                            .unwrap_or_else(|| PathBuf::from("."))
                            .join("last_screenshot.png")
                    }
                } else {
                    ctw_core::app_data_dir()
                        .unwrap_or_else(|| PathBuf::from("."))
                        .join("last_screenshot.png")
                };
                match crate::bridge::capture_window_png(self.last_hwnd, &out_path) {
                    Ok((w, h)) => {
                        let pstr = out_path.to_string_lossy().to_string();
                        self.log(format!("AI 桥接已截图: {w}×{h}"));
                        serde_json::json!({ "ok": true, "path": pstr, "width": w, "height": h })
                    }
                    Err(e) => serde_json::json!({ "ok": false, "error": e }),
                }
            }
            _ => serde_json::json!({ "ok": false, "error": format!("未知 action: {action}") }),
        }
    }
}
