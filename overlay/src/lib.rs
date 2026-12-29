mod ai_auth;
mod ai_bridge;
mod game_api;
mod guide;
mod ime_fix;
mod pdb;
mod smart_ai;
mod world_state;
mod zh_names;

use std::ffi::{c_int, c_void};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use hudhook::hooks::dx11::ImguiDx11Hooks;
use hudhook::imgui::{
    self, Condition, Context, FontConfig, FontGlyphRanges, FontSource, Io, Ui,
};
use hudhook::windows::Win32::Foundation::HINSTANCE;
use hudhook::windows::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use hudhook::{Hudhook, ImguiRenderLoop, MessageFilter, RenderContext};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_F7, VK_F8};

use crate::game_api::{
    add_exp, install_game_hooks, note_render_tick, read_active_dialog_anchor, read_daytime,
    read_game_speed, read_monsters_count, read_selected_charinv_worker, read_selected_dialog_item,
    read_shelter_bounds, read_warehouse_summary, read_workers_hp_summary, read_world_mouse_pos,
    read_world_mouse_tile, restore_all_monsters_hp, search_warehouse_items, set_all_items_count,
    set_all_monsters_hp_one, set_all_workers_damage, set_all_workers_hp, set_all_workers_satiety,
    set_day_or_night, set_draw_houses_debug, set_game_speed, set_mana, set_single_item_count,
    set_worker_all_skills, set_worker_hp, set_worker_satiety, set_worker_skill,
    spawn_monsters_near_shelter, ResourceItemRow, ShelterBounds, SpawnMode, DIG_MANA_BLOCK_COUNT,
    DIG_REFILL_COUNT, FREEZE_DAYTIME, FREE_DIG_MACHINE, GOD_BLOCK_COUNT, GOD_MODE_DWARVES,
    LOCK_PORTALS, OHK_HIT_COUNT, ONE_HIT_KILL, PORTAL_BLOCK_COUNT,
};
use crate::ai_bridge::{BridgeMode, BridgeState};
use crate::guide::{GuideState, SECTION_TITLES};
use crate::pdb::{check_pdb_files, scan_game_symbols, write_m2_targets_file, PdbScanReport};
use crate::smart_ai::{
    install_smart_ai_hook, note_frame_dt, read_skill_policy_label,
    read_stats as read_smart_ai_stats, AI_SKILL_LOW_HP_RETREAT, AI_SKILL_POLICY, SMART_AI_ENABLED,
    SMART_AI_IGNORE_WALLS, SMART_AI_RADIUS_TILES, TASK_SHORT_EXCLUDE,
};

static MODULE_RAW: AtomicIsize = AtomicIsize::new(0);
static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
static LOG_LOCK: Mutex<()> = Mutex::new(());

fn log_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("ctw_zh_overlay.log")))
        .unwrap_or_else(|| PathBuf::from("ctw_zh_overlay.log"))
}

fn cfg_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("ctw_zh_overlay.cfg")))
        .unwrap_or_else(|| PathBuf::from("ctw_zh_overlay.cfg"))
}

fn load_saved_toggles() -> (bool, bool, bool, bool, bool) {
    let mut vals = (false, false, false, false, false);
    if let Ok(txt) = std::fs::read_to_string(cfg_path()) {
        for ln in txt.lines() {
            if let Some((k, v)) = ln.split_once('=') {
                let on = v.trim() == "1";
                match k.trim() {
                    "freeze_daytime" => vals.0 = on,
                    "lock_portals" => vals.1 = on,
                    "god_mode_dwarves" => vals.2 = on,
                    "one_hit_kill" => vals.3 = on,
                    "free_dig_machine" => vals.4 = on,
                    _ => {}
                }
            }
        }
    }
    vals
}

fn save_toggles(fd: bool, lp: bool, gm: bool, ohk: bool, fdm: bool) {
    let b = |v: bool| if v { '1' } else { '0' };
    let body = format!(
        "freeze_daytime={}\nlock_portals={}\ngod_mode_dwarves={}\none_hit_kill={}\nfree_dig_machine={}\n",
        b(fd), b(lp), b(gm), b(ohk), b(fdm)
    );
    let _ = std::fs::write(cfg_path(), body);
}

fn load_fab_pos() -> Option<[f32; 2]> {
    let txt = std::fs::read_to_string(cfg_path().with_file_name("ai_fab_pos.txt")).ok()?;
    let (xs, ys) = txt.trim().split_once(',')?;
    let x = xs.trim().parse::<f32>().ok()?;
    let y = ys.trim().parse::<f32>().ok()?;
    if x.is_finite() && y.is_finite() {
        Some([x, y])
    } else {
        None
    }
}

fn save_fab_pos(pos: [f32; 2]) {
    let _ = std::fs::write(
        cfg_path().with_file_name("ai_fab_pos.txt"),
        format!("{:.1},{:.1}\n", pos[0], pos[1]),
    );
}

fn load_ai_theme() -> u8 {
    std::fs::read_to_string(cfg_path().with_file_name("ai_theme.txt"))
        .ok()
        .and_then(|s| s.trim().parse::<u8>().ok())
        .map(|v| v % 4)
        .unwrap_or(1) // default: U2 深空星曜四色流光
}

fn save_ai_theme(idx: u8) {
    let _ = std::fs::write(
        cfg_path().with_file_name("ai_theme.txt"),
        format!("{}\n", idx % 4),
    );
}

fn load_item_bar_pos() -> Option<[f32; 2]> {
    let txt = std::fs::read_to_string(cfg_path().with_file_name("item_bar_pos.txt")).ok()?;
    let (xs, ys) = txt.trim().split_once(',')?;
    let x = xs.trim().parse::<f32>().ok()?;
    let y = ys.trim().parse::<f32>().ok()?;
    if x.is_finite() && y.is_finite() {
        Some([x, y])
    } else {
        None
    }
}

fn save_item_bar_pos(pos: [f32; 2]) {
    let _ = std::fs::write(
        cfg_path().with_file_name("item_bar_pos.txt"),
        format!("{:.1},{:.1}\n", pos[0], pos[1]),
    );
}

struct AiThemePalette {
    name: &'static str,
    ribbon: bool,
    win_bg: [f32; 4],
    border: [f32; 4],
    title_bg: [f32; 4],
    title_active: [f32; 4],
    child_bg: [f32; 4],
    frame_bg: [f32; 4],
    frame_hover: [f32; 4],
    frame_active: [f32; 4],
    text: [f32; 4],
    muted: [f32; 4],
    user_text: [f32; 4],
    hover_text: [f32; 4],
    sep: [f32; 4],
    rec_btn: [f32; 4],
    rec_hover: [f32; 4],
    shot_btn: [f32; 4],
    shot_hover: [f32; 4],
    send_btn: [f32; 4],
    send_hover: [f32; 4],
    clr_btn: [f32; 4],
    clr_hover: [f32; 4],
    clr_text: [f32; 4],
    btn_text: [f32; 4],
    dot_ring: [f32; 4],
}

fn ai_theme_palette(idx: u8) -> AiThemePalette {
    match idx % 4 {
        // U1 · 流光极简浅玻璃
        0 => AiThemePalette {
            name: "U1 浅白流光",
            ribbon: true,
            win_bg: [0.97, 0.98, 0.99, 0.96],
            border: [0.80, 0.84, 0.91, 1.0],
            title_bg: [0.93, 0.95, 0.98, 1.0],
            title_active: [0.90, 0.93, 0.98, 1.0],
            child_bg: [0.94, 0.96, 0.99, 1.0],
            frame_bg: [1.0, 1.0, 1.0, 1.0],
            frame_hover: [0.92, 0.95, 1.0, 1.0],
            frame_active: [0.87, 0.92, 0.99, 1.0],
            text: [0.12, 0.16, 0.24, 1.0],
            muted: [0.46, 0.51, 0.60, 1.0],
            user_text: [0.18, 0.44, 0.86, 1.0],
            hover_text: [0.24, 0.34, 0.48, 1.0],
            sep: [0.82, 0.86, 0.92, 1.0],
            rec_btn: [0.20, 0.66, 0.33, 1.0],
            rec_hover: [0.25, 0.72, 0.38, 1.0],
            shot_btn: [0.26, 0.52, 0.96, 1.0],
            shot_hover: [0.34, 0.58, 0.98, 1.0],
            send_btn: [0.26, 0.52, 0.96, 1.0],
            send_hover: [0.34, 0.58, 0.98, 1.0],
            clr_btn: [0.92, 0.94, 0.97, 1.0],
            clr_hover: [0.85, 0.89, 0.95, 1.0],
            clr_text: [0.25, 0.30, 0.40, 1.0],
            btn_text: [1.0, 1.0, 1.0, 1.0],
            dot_ring: [0.18, 0.44, 0.86, 1.0],
        },
        // U2 · 深空星曜四色流光（默认）
        1 => AiThemePalette {
            name: "U2 深空星曜",
            ribbon: true,
            win_bg: [0.07, 0.09, 0.14, 0.95],
            border: [0.27, 0.34, 0.46, 0.92],
            title_bg: [0.09, 0.12, 0.18, 1.0],
            title_active: [0.11, 0.15, 0.23, 1.0],
            child_bg: [0.05, 0.06, 0.10, 0.98],
            frame_bg: [0.10, 0.13, 0.20, 1.0],
            frame_hover: [0.15, 0.19, 0.28, 1.0],
            frame_active: [0.18, 0.24, 0.35, 1.0],
            text: [0.88, 0.91, 0.96, 1.0],
            muted: [0.54, 0.60, 0.70, 1.0],
            user_text: [0.46, 0.74, 1.0, 1.0],
            hover_text: [0.69, 0.78, 0.90, 1.0],
            sep: [0.20, 0.25, 0.35, 1.0],
            rec_btn: [0.14, 0.52, 0.29, 1.0],
            rec_hover: [0.18, 0.60, 0.35, 1.0],
            shot_btn: [0.18, 0.40, 0.82, 1.0],
            shot_hover: [0.24, 0.48, 0.92, 1.0],
            send_btn: [0.26, 0.52, 0.96, 1.0],
            send_hover: [0.34, 0.60, 0.98, 1.0],
            clr_btn: [0.14, 0.17, 0.24, 1.0],
            clr_hover: [0.21, 0.25, 0.34, 1.0],
            clr_text: [0.78, 0.83, 0.91, 1.0],
            btn_text: [0.97, 0.99, 1.0, 1.0],
            dot_ring: [0.95, 0.97, 1.0, 0.95],
        },
        // U3 · 香槟金游戏羊皮
        2 => AiThemePalette {
            name: "U3 香槟羊皮",
            ribbon: false,
            win_bg: [0.98, 0.96, 0.91, 0.96],
            border: [0.75, 0.67, 0.45, 1.0],
            title_bg: [0.92, 0.88, 0.76, 1.0],
            title_active: [0.89, 0.84, 0.70, 1.0],
            child_bg: [0.96, 0.93, 0.87, 1.0],
            frame_bg: [1.0, 0.99, 0.97, 1.0],
            frame_hover: [0.95, 0.92, 0.84, 1.0],
            frame_active: [0.91, 0.87, 0.77, 1.0],
            text: [0.24, 0.19, 0.10, 1.0],
            muted: [0.54, 0.47, 0.34, 1.0],
            user_text: [0.18, 0.42, 0.74, 1.0],
            hover_text: [0.42, 0.33, 0.19, 1.0],
            sep: [0.82, 0.75, 0.58, 1.0],
            rec_btn: [0.23, 0.60, 0.29, 1.0],
            rec_hover: [0.28, 0.67, 0.35, 1.0],
            shot_btn: [0.89, 0.52, 0.16, 1.0],
            shot_hover: [0.95, 0.58, 0.22, 1.0],
            send_btn: [0.26, 0.52, 0.92, 1.0],
            send_hover: [0.34, 0.58, 0.96, 1.0],
            clr_btn: [0.92, 0.88, 0.78, 1.0],
            clr_hover: [0.86, 0.81, 0.68, 1.0],
            clr_text: [0.36, 0.29, 0.17, 1.0],
            btn_text: [1.0, 1.0, 1.0, 1.0],
            dot_ring: [0.48, 0.36, 0.14, 1.0],
        },
        // U4 · 深海琉璃 HUD（通透半透明）
        _ => AiThemePalette {
            name: "U4 深海琉璃",
            ribbon: true,
            win_bg: [0.05, 0.11, 0.19, 0.80],
            border: [0.36, 0.70, 0.93, 0.78],
            title_bg: [0.07, 0.15, 0.26, 0.86],
            title_active: [0.08, 0.18, 0.31, 0.90],
            child_bg: [0.04, 0.09, 0.15, 0.72],
            frame_bg: [0.06, 0.13, 0.23, 0.84],
            frame_hover: [0.10, 0.20, 0.33, 0.90],
            frame_active: [0.13, 0.25, 0.40, 0.94],
            text: [0.90, 0.96, 1.0, 1.0],
            muted: [0.60, 0.75, 0.86, 1.0],
            user_text: [0.52, 0.84, 1.0, 1.0],
            hover_text: [0.72, 0.88, 0.99, 1.0],
            sep: [0.27, 0.53, 0.74, 0.55],
            rec_btn: [0.11, 0.58, 0.42, 0.92],
            rec_hover: [0.16, 0.67, 0.50, 0.96],
            shot_btn: [0.85, 0.54, 0.13, 0.92],
            shot_hover: [0.94, 0.62, 0.18, 0.96],
            send_btn: [0.22, 0.58, 0.97, 0.95],
            send_hover: [0.30, 0.65, 1.0, 0.98],
            clr_btn: [0.10, 0.21, 0.34, 0.86],
            clr_hover: [0.16, 0.29, 0.45, 0.92],
            clr_text: [0.82, 0.91, 0.99, 1.0],
            btn_text: [0.98, 1.0, 1.0, 1.0],
            dot_ring: [0.48, 0.86, 1.0, 1.0],
        },
    }
}

fn draw_4color_ribbon(ui: &Ui, wp: [f32; 2], win_w: f32) {
    let dl = ui.get_window_draw_list();
    let ry = wp[1] + 2.0;
    let rx0 = wp[0] + 14.0;
    let rx1 = wp[0] + win_w - 14.0;
    let seg = (rx1 - rx0) * 0.25;
    let rcols: [[f32; 4]; 4] = [
        [0.26, 0.52, 0.96, 1.0],
        [0.20, 0.66, 0.33, 1.0],
        [0.98, 0.74, 0.02, 1.0],
        [0.92, 0.26, 0.21, 1.0],
    ];
    for (ci, cc) in rcols.iter().enumerate() {
        let sx = rx0 + seg * ci as f32;
        dl.add_rect([sx, ry], [sx + seg + 0.5, ry + 3.5], *cc)
            .filled(true)
            .build();
    }
}

/// Shared 4-dot theme switcher capsule; returns `true` when clicked.
fn draw_theme_dots_btn(ui: &Ui, id: &str, th: &AiThemePalette, active_idx: u8) -> bool {
    let dots_w = 60.0f32;
    let dots_h = 20.0f32;
    let dp = ui.cursor_screen_pos();
    let clicked = ui.invisible_button(id, [dots_w, dots_h]);
    let hov = ui.is_item_hovered();
    let dl = ui.get_window_draw_list();
    let dot_cols: [[f32; 4]; 4] = [
        [0.95, 0.97, 1.0, 1.0],
        [0.24, 0.34, 0.56, 1.0],
        [0.86, 0.72, 0.38, 1.0],
        [0.22, 0.72, 0.92, 1.0],
    ];
    let bg_pill = if hov {
        [th.border[0], th.border[1], th.border[2], 0.42]
    } else {
        [th.border[0], th.border[1], th.border[2], 0.18]
    };
    dl.add_rect(dp, [dp[0] + dots_w, dp[1] + dots_h], bg_pill)
        .filled(true)
        .rounding(10.0)
        .build();
    let active_i = (active_idx % 4) as usize;
    for (di, dc) in dot_cols.iter().enumerate() {
        let cx = dp[0] + 10.5 + di as f32 * 13.0;
        let cy = dp[1] + dots_h * 0.5;
        let r = if di == active_i { 4.3 } else { 3.5 };
        dl.add_circle([cx, cy], r, *dc)
            .filled(true)
            .num_segments(20)
            .build();
        if di == active_i {
            dl.add_circle([cx, cy], r + 1.6, th.dot_ring)
                .thickness(1.5)
                .num_segments(20)
                .build();
        }
    }
    if hov {
        ui.tooltip_text(format!(
            "切换风格（当前：{}）\n点击依次切换：浅白 / 深空 / 羊皮 / 琉璃",
            th.name
        ));
    }
    clicked
}

pub(crate) fn log_line(msg: &str) {
    let _g = LOG_LOCK.lock();
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path())
    {
        let _ = writeln!(f, "[ctw_zh_overlay] {msg}");
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PanelTab {
    Console,
    Guide,
    Ai,
    Policy,
}

struct OverlayApp {
    visible: bool,
    f8_was_down: bool,
    f7_was_down: bool,
    v_was_down: bool,
    b_was_down: bool,
    frame_count: u64,
    panel_tab: PanelTab,
    ai_bridge: BridgeState,
    ai_auth: ai_auth::AiAuthStore,
    ai_win_open: bool,
    ai_fab_pos: Option<[f32; 2]>,
    ai_fab_dragging: bool,
    ai_fab_drag_off: [f32; 2],
    ai_fab_tex: Option<imgui::TextureId>,
    fusion_fab_tex: Option<imgui::TextureId>,
    fusion_pos: Option<[f32; 2]>,
    fusion_dragging: bool,
    fusion_drag_off: [f32; 2],
    ai_theme_idx: u8,
    item_bar_pos: Option<[f32; 2]>,
    item_bar_dragging: bool,
    item_bar_drag_off: [f32; 2],
    char_panel_pos: Option<[f32; 2]>,
    char_panel_dragging: bool,
    char_panel_drag_off: [f32; 2],
    last_logged_sel_id: Option<(i32, &'static str)>,
    last_logged_worker_ptr: usize,
    hover_bar_text: String,
    last_hover_world: Option<String>,
    locked_world_state: Option<String>,
    last_hover_poll: Option<Instant>,
    pdb_report: PdbScanReport,
    filter_text: String,
    show_core_only: bool,
    exp_input: String,
    mana_input: String,
    item_qty_input: String,
    item_search: String,
    item_search_last: String,
    item_results: Vec<ResourceItemRow>,
    item_results_frame: u64,
    single_qty_input: String,
    hp_input: String,
    satiety_input: String,
    damage_input: String,
    warehouse_cache: Option<(usize, usize)>,
    warehouse_cache_frame: u64,
    workers_hp_cache: Option<(usize, f32, f32, f32, f32)>,
    workers_hp_cache_frame: u64,
    monsters_cache: Option<usize>,
    shelter_cache: Option<ShelterBounds>,
    draw_houses: bool,
    spawn_mode: SpawnMode,
    selected_mob_idx: usize,
    last_world_tile: Option<(i32, i32)>,
    last_screen_pos: Option<[f32; 2]>,
    freeze_daytime: bool,
    lock_portals: bool,
    god_mode_dwarves: bool,
    one_hit_kill: bool,
    free_dig_machine: bool,
    status_line: String,
    hook_status: String,
    guide: GuideState,
}

impl OverlayApp {
    fn new() -> Self {
        let (main_pdb, eng_pdb) = check_pdb_files();
        let (fd, lp, gm, ohk, fdm) = load_saved_toggles();
        FREEZE_DAYTIME.store(fd, Ordering::Relaxed);
        LOCK_PORTALS.store(lp, Ordering::Relaxed);
        GOD_MODE_DWARVES.store(gm, Ordering::Relaxed);
        ONE_HIT_KILL.store(ohk, Ordering::Relaxed);
        FREE_DIG_MACHINE.store(fdm, Ordering::Relaxed);
        Self {
            visible: true,
            f8_was_down: false,
            f7_was_down: false,
            v_was_down: false,
            b_was_down: false,
            frame_count: 0,
            pdb_report: PdbScanReport {
                scanned: false,
                main_pdb_exists: main_pdb,
                engine_pdb_exists: eng_pdb,
                status: "尚未扫描（需要排查新符号时点击下方按钮）".to_string(),
                ..Default::default()
            },
            filter_text: String::new(),
            show_core_only: true,
            exp_input: "1000".to_string(),
            mana_input: "999".to_string(),
            item_qty_input: "999".to_string(),
            item_search: String::new(),
            item_search_last: "\0".to_string(),
            item_results: Vec::new(),
            item_results_frame: 0,
            single_qty_input: "100".to_string(),
            hp_input: "200".to_string(),
            satiety_input: "100".to_string(),
            damage_input: "30".to_string(),
            warehouse_cache: None,
            warehouse_cache_frame: 0,
            workers_hp_cache: None,
            workers_hp_cache_frame: 0,
            monsters_cache: None,
            shelter_cache: None,
            draw_houses: false,
            spawn_mode: SpawnMode::RandomPerimeter,
            selected_mob_idx: 0,
            last_world_tile: None,
            last_screen_pos: None,
            freeze_daytime: fd,
            lock_portals: lp,
            god_mode_dwarves: gm,
            one_hit_kill: ohk,
            free_dig_machine: fdm,
            status_line: "v0.234 就绪（古金四色玻璃「智能融合」徽章 + 本机桥接引导优化）· 按 F8 显示/隐藏".to_string(),
            hook_status: "等待挂载 Hook...".to_string(),
            panel_tab: PanelTab::Console,
            ai_bridge: BridgeState::new(),
            ai_auth: ai_auth::AiAuthStore::load(),
            ai_win_open: false,
            ai_fab_pos: load_fab_pos(),
            ai_fab_dragging: false,
            ai_fab_drag_off: [0.0, 0.0],
            ai_fab_tex: None,
            fusion_fab_tex: None,
            fusion_pos: None,
            fusion_dragging: false,
            fusion_drag_off: [0.0, 0.0],
            ai_theme_idx: load_ai_theme(),
            item_bar_pos: None,
            item_bar_dragging: false,
            item_bar_drag_off: [0.0, 0.0],
            char_panel_pos: None,
            char_panel_dragging: false,
            char_panel_drag_off: [0.0, 0.0],
            last_logged_sel_id: None,
            last_logged_worker_ptr: 0,
            hover_bar_text: "悬停：空 | 坐标 (0,0)".to_string(),
            last_hover_world: None,
            locked_world_state: None,
            last_hover_poll: None,
            guide: GuideState::new(),
        }
    }

    fn persist(&self) {
        save_toggles(
            self.freeze_daytime,
            self.lock_portals,
            self.god_mode_dwarves,
            self.one_hit_kill,
            self.free_dig_machine,
        );
    }

    fn load_chinese_font(ctx: &mut Context) {
        let candidates = [
            r"C:\Windows\Fonts\msyh.ttc",
            r"C:\Windows\Fonts\simhei.ttf",
            r"C:\Windows\Fonts\simsun.ttc",
        ];
        for path in candidates {
            if let Ok(bytes) = std::fs::read(path) {
                let leaked: &'static [u8] = Box::leak(bytes.into_boxed_slice());
                ctx.fonts().add_font(&[FontSource::TtfData {
                    data: leaked,
                    size_pixels: 22.0,
                    config: Some(FontConfig {
                        glyph_ranges: FontGlyphRanges::chinese_full(),
                        ..FontConfig::default()
                    }),
                }]);
                log_line(&format!("Loaded full CJK font (22px): {path}"));
                return;
            }
        }
        log_line("Warning: no Chinese system font found.");
    }

    fn apply_warm_dark_style(ctx: &mut Context) {
        let style = ctx.style_mut();
        style.window_rounding = 10.0;
        style.frame_rounding = 6.0;
        style.grab_rounding = 5.0;
        style.scrollbar_size = 16.0;
        style.window_padding = [16.0, 14.0];
        style.frame_padding = [10.0, 6.0];
        style.item_spacing = [10.0, 8.0];
        style[imgui::StyleColor::WindowBg] = [0.10, 0.10, 0.12, 0.95];
        style[imgui::StyleColor::TitleBg] = [0.16, 0.12, 0.08, 1.0];
        style[imgui::StyleColor::TitleBgActive] = [0.76, 0.36, 0.06, 1.0];
        style[imgui::StyleColor::Button] = [0.24, 0.18, 0.12, 1.0];
        style[imgui::StyleColor::ButtonHovered] = [0.82, 0.40, 0.08, 1.0];
        style[imgui::StyleColor::ButtonActive] = [0.92, 0.48, 0.10, 1.0];
        style[imgui::StyleColor::FrameBg] = [0.16, 0.16, 0.19, 1.0];
        style[imgui::StyleColor::Border] = [0.48, 0.30, 0.14, 0.90];
    }

    fn spawn_preset(idx: usize) -> (&'static str, &'static str, usize) {
        match idx {
            1 => ("刷骷髅×5", "skeleton", 5),
            2 => ("刷蜘蛛×5", "spider", 5),
            3 => ("刷眼魔×2", "beholder", 2),
            4 => ("刷Boss×1", "zombie_boss", 1),
            _ => ("刷僵尸×5", "zombie", 5),
        }
    }

    fn poll_hotkey(&mut self, want_capture_keyboard: bool) {
        let down = unsafe { (GetAsyncKeyState(VK_F8 as i32) as u16 & 0x8000) != 0 };
        if down && !self.f8_was_down {
            self.visible = !self.visible;
        }
        self.f8_was_down = down;

        // Single-tap V: toggle AI window and lock live cursor target/world_state on open.
        // Single-tap B: 3-state voice flow (record -> stop_stt fill input -> confirm send).
        const VK_V: i32 = 0x56;
        const VK_B: i32 = 0x42;
        const VK_SHIFT: i32 = 0x10;
        const VK_CONTROL: i32 = 0x11;
        const VK_MENU: i32 = 0x12;
        let mod_down = unsafe {
            (GetAsyncKeyState(VK_CONTROL) as u16 & 0x8000) != 0
                || (GetAsyncKeyState(VK_MENU) as u16 & 0x8000) != 0
                || (GetAsyncKeyState(VK_SHIFT) as u16 & 0x8000) != 0
        };
        let v_down = unsafe { (GetAsyncKeyState(VK_V) as u16 & 0x8000) != 0 };
        if v_down && !self.v_was_down && !want_capture_keyboard && !mod_down {
            self.ai_win_open = !self.ai_win_open;
            if self.ai_win_open {
                self.locked_world_state = world_state::capture_snapshot_json();
            } else {
                self.locked_world_state = None;
            }
        }
        self.v_was_down = v_down;

        let b_down = unsafe { (GetAsyncKeyState(VK_B) as u16 & 0x8000) != 0 };
        let b_allowed = self.ai_bridge.recording || (!want_capture_keyboard && !mod_down);
        if b_down && !self.b_was_down && b_allowed {
            if self.ai_bridge.recording {
                self.ai_bridge.trigger(BridgeMode::VoiceStopStt, String::new());
            } else if !self.ai_bridge.query.trim().is_empty() {
                if !self.ai_win_open {
                    self.ai_win_open = true;
                    self.locked_world_state = world_state::capture_snapshot_json();
                }
                let q = self.ai_bridge.query.clone();
                let ws = self
                    .locked_world_state
                    .clone()
                    .or_else(world_state::capture_snapshot_json);
                self.ai_bridge.trigger_with_world_state(BridgeMode::AskAi, q, ws);
            } else {
                if !self.ai_win_open {
                    self.ai_win_open = true;
                    self.locked_world_state = world_state::capture_snapshot_json();
                }
                self.ai_bridge.trigger(BridgeMode::VoiceStart, String::new());
            }
        }
        self.b_was_down = b_down;

        // F7: instant spawn at live world cursor (works even when console window is hidden)
        let f7_down = unsafe { (GetAsyncKeyState(VK_F7 as i32) as u16 & 0x8000) != 0 };
        if f7_down && !self.f7_was_down {
            let (_lbl, mob, cnt) = Self::spawn_preset(self.selected_mob_idx);
            let live_tile = read_world_mouse_tile().map(|(tx, ty)| (tx.max(2), ty.max(2)));
            let r = spawn_monsters_near_shelter(mob, cnt, SpawnMode::Mouse, live_tile);
            self.report(r);
        }
        self.f7_was_down = f7_down;
    }

    fn report(&mut self, res: Result<String, String>) {
        match res {
            Ok(msg) => {
                self.status_line = msg.clone();
                log_line(&msg);
            }
            Err(err) => {
                self.status_line = format!("错误：{err}");
                log_line(&self.status_line);
            }
        }
    }

    /// 攻略页：仅首次打开和点击“刷新/重试”时读取 guide.txt；失败保留上次成功内容与页签。
    fn guide_process_pending(&mut self) {
        if self.guide.needs_load {
            let path = guide::default_guide_path();
            let ok = self.guide.reload(path.as_deref());
            match (&self.guide.last_error, ok) {
                (Some(e), false) => log_line(&format!("Guide load failed: {}", e.message())),
                _ => log_line("Guide loaded from guide.txt."),
            }
        }
    }

    /// 攻略页主体（同一 ImGui 窗口内，与控制台内容互斥）。正文只经 ui.text_wrapped 绘制，
    /// 外部文本不会作为 printf 格式串；错误与状态消息均为本程序内置的中文文案。
    fn draw_guide(&mut self, ui: &Ui) {
        let mut pick_section: Option<usize> = None;
        let mut retry_clicked = false;
        ui.child_window("guide_tabs")
            .size([340.0, 0.0])
            .border(false)
            .build(|| {
                for (i, title) in SECTION_TITLES.iter().enumerate() {
                    let lbl = if self.guide.section == i {
                        format!("【{}】##g_tab{}", title, i)
                    } else {
                        format!("{}##g_tab{}", title, i)
                    };
                    if ui.button(lbl) {
                        pick_section = Some(i);
                    }
                }
                if self.guide.can_retry() && ui.button("重试") {
                    retry_clicked = true;
                }
            });
        ui.same_line();
        ui.child_window("guide_text")
            .size([0.0, 0.0])
            .border(true)
            .build(|| {
                ui.text_disabled("来源：guide/guide.txt（点「刷新」重读）");
                if let Some(text) = self.guide.current_text() {
                    ui.separator();
                    ui.text_wrapped(text);
                } else if self.guide.cache.is_none() {
                    ui.text_colored([0.98, 0.55, 0.35, 1.0], "尚未载入有效攻略内容。");
                    ui.text_disabled(format!("请将攻略放在游戏目录下：{}", guide::GUIDE_REL_PATH));
                    ui.text_disabled("文件内容修正后点“刷新”或“重试”即可重新读取。");
                }
                if self.guide.scroll_reset {
                    // 子窗口内复位到顶部，并在绘制阶段消费标志（本帧滚动后下一帧按此位置显示）。
                    ui.set_scroll_y(0.0);
                    self.guide.scroll_reset = false;
                }
            });
        if let Some(i) = pick_section {
            self.guide.select_section(i);
        }
        if retry_clicked {
            self.guide.request_refresh();
        }
    }

    /// 独立精简「AI 助手」聊天弹窗（不跟 F8 控制台混在一起，截屏前自动隐身 0.2s）。
    fn draw_ai_window(&mut self, ui: &Ui) {
        self.ai_bridge.poll();
        if !self.ai_win_open {
            return;
        }
        let ds = ui.io().display_size;
        let win_w = 560.0;
        let win_h = 540.0;
        let def_x = (ds[0] - win_w - 108.0).max(20.0);
        let def_y = 108.0f32.min((ds[1] - win_h - 20.0).max(20.0));

        let th = ai_theme_palette(self.ai_theme_idx);
        let _c_bg = ui.push_style_color(imgui::StyleColor::WindowBg, th.win_bg);
        let _c_bd = ui.push_style_color(imgui::StyleColor::Border, th.border);
        let _c_tb = ui.push_style_color(imgui::StyleColor::TitleBg, th.title_bg);
        let _c_ta = ui.push_style_color(imgui::StyleColor::TitleBgActive, th.title_active);
        let _c_tc = ui.push_style_color(imgui::StyleColor::TitleBgCollapsed, th.title_bg);
        let _c_cb_bg = ui.push_style_color(imgui::StyleColor::ChildBg, th.child_bg);
        let _c_fb = ui.push_style_color(imgui::StyleColor::FrameBg, th.frame_bg);
        let _c_fh = ui.push_style_color(imgui::StyleColor::FrameBgHovered, th.frame_hover);
        let _c_fa = ui.push_style_color(imgui::StyleColor::FrameBgActive, th.frame_active);
        let _c_bt = ui.push_style_color(imgui::StyleColor::Button, th.clr_btn);
        let _c_bh = ui.push_style_color(imgui::StyleColor::ButtonHovered, th.clr_hover);
        let _c_ba = ui.push_style_color(imgui::StyleColor::ButtonActive, th.clr_hover);
        let _c_tx = ui.push_style_color(imgui::StyleColor::Text, th.text);
        let _c_td = ui.push_style_color(imgui::StyleColor::TextDisabled, th.muted);
        let _c_sp = ui.push_style_color(imgui::StyleColor::Separator, th.sep);
        let _v_wr = ui.push_style_var(imgui::StyleVar::WindowRounding(14.0));
        let _v_cr = ui.push_style_var(imgui::StyleVar::ChildRounding(10.0));
        let _v_fr = ui.push_style_var(imgui::StyleVar::FrameRounding(8.0));
        let _v_wp = ui.push_style_var(imgui::StyleVar::WindowPadding([14.0, 12.0]));

        // 顶部悬停栏：鼠标在游戏世界(!want_capture_mouse)时每 100ms 实时刷新；
        // 鼠标进入 AI 弹窗后停止轮询，保留最后一次世界悬停值显示。
        if !ui.io().want_capture_mouse
            && self.last_hover_poll.map(|t| t.elapsed().as_millis() >= 100).unwrap_or(true)
        {
            self.last_hover_poll = Some(Instant::now());
            match world_state::capture_hover_summary() {
                Some(s) => {
                    self.hover_bar_text = s.clone();
                    self.last_hover_world = Some(s);
                }
                None => {
                    self.hover_bar_text = "悬停：未进存档".to_string();
                    self.last_hover_world = None;
                }
            }
        }
        let mut open = self.ai_win_open;
        ui.window("AI 助手##ctw_ai_chat")
            .opened(&mut open)
            .position([def_x, def_y], Condition::FirstUseEver)
            .size([win_w, win_h], Condition::FirstUseEver)
            .build(|| {
                // Top 4-color Google-spectrum accent ribbon inside panel (blue -> green -> yellow -> red)
                let wp = ui.window_pos();
                let ws_sz = ui.window_size();
                if th.ribbon {
                    draw_4color_ribbon(ui, wp, ws_sz[0]);
                }

                // Inline AI Login / Account Switcher view (persistent across restarts!)
                if self.ai_auth.show_login || self.ai_auth.active.is_none() {
                    let _hc = ui.push_style_color(imgui::StyleColor::Text, th.user_text);
                    ui.text("AI 登录 / 账号切换（保存一次永久生效）");
                    drop(_hc);
                    ui.separator();
                    ui.text_disabled("快捷预设：");
                    let _pb_tx = ui.push_style_color(imgui::StyleColor::Text, th.clr_text);
                    for (idx, (pid, plbl)) in [
                        (0u8, "DeepSeek"),
                        (1u8, "OpenAI"),
                        (2u8, "智谱GLM"),
                        (3u8, "本机桥接(需脚本)"),
                        (4u8, "自定义"),
                    ]
                    .iter()
                    .enumerate()
                    {
                        if idx != 3 {
                            ui.same_line();
                        }
                        if ui.button(format!("{plbl}##aip_{pid}")) {
                            self.ai_auth.apply_preset(*pid);
                        }
                    }
                    drop(_pb_tx);
                    ui.spacing();
                    let _lw = ui.push_item_width(-92.0);
                    ui.input_text("备注名##ai_lbl", &mut self.ai_auth.draft_label).build();
                    ui.input_text("接口地址##ai_url", &mut self.ai_auth.draft_url)
                        .hint("https://api.deepseek.com/v1")
                        .build();
                    if !self.ai_auth.draft_is_bridge {
                        if self.ai_auth.show_key {
                            ui.input_text("API Key##ai_key", &mut self.ai_auth.draft_key).build();
                        } else {
                            ui.input_text("API Key##ai_key_p", &mut self.ai_auth.draft_key)
                                .password(true)
                                .build();
                        }
                        drop(_lw);
                        ui.same_line();
                        let _sb_tx = ui.push_style_color(imgui::StyleColor::Text, th.clr_text);
                        if ui.button(if self.ai_auth.show_key { "隐藏##ak" } else { "显示##ak" }) {
                            self.ai_auth.show_key = !self.ai_auth.show_key;
                        }
                        drop(_sb_tx);
                        let _mw = ui.push_item_width(-92.0);
                        ui.input_text("模型名##ai_mdl", &mut self.ai_auth.draft_model)
                            .hint("deepseek-chat")
                            .build();
                        drop(_mw);
                    } else {
                        drop(_lw);
                        ui.text_disabled("本机桥接模式：需先运行 start_ai_bridge.bat（支持语音/截屏）。");
                        ui.text_disabled("没有桥接脚本？请点上方 DeepSeek / OpenAI / 智谱GLM 填 Key 直连。");
                    }
                    ui.spacing();
                    let _cs = ui.push_style_color(imgui::StyleColor::Button, th.send_btn);
                    let _csh = ui.push_style_color(imgui::StyleColor::ButtonHovered, th.send_hover);
                    let _cst = ui.push_style_color(imgui::StyleColor::Text, th.btn_text);
                    if ui.button("保存并登录##ai_save_login") {
                        match self.ai_auth.save_and_login() {
                            Ok(m) => {
                                self.ai_bridge.status = m;
                                self.ai_auth.auth_msg.clear();
                            }
                            Err(e) => self.ai_auth.auth_msg = e,
                        }
                    }
                    drop(_cst);
                    drop(_csh);
                    drop(_cs);
                    if self.ai_auth.active.is_some() {
                        ui.same_line();
                        if ui.button("返回对话##ai_back") {
                            self.ai_auth.show_login = false;
                            self.ai_auth.auth_msg.clear();
                        }
                    }
                    if !self.ai_auth.auth_msg.is_empty() {
                        let _ec = ui.push_style_color(
                            imgui::StyleColor::Text,
                            [0.95, 0.36, 0.28, 1.0],
                        );
                        ui.text_wrapped(&self.ai_auth.auth_msg);
                        drop(_ec);
                    }
                    if !self.ai_auth.accounts.is_empty() {
                        ui.spacing();
                        ui.separator();
                        ui.text_disabled("已保存账号（一键切换）：");
                        let mut act_sw: Option<usize> = None;
                        let mut act_del: Option<usize> = None;
                        for (i, a) in self.ai_auth.accounts.iter().enumerate() {
                            let is_cur = self.ai_auth.active == Some(i);
                            ui.text(format!(
                                "{} {}",
                                if is_cur { "[当前]" } else { "      " },
                                a.display_tag()
                            ));
                            ui.same_line();
                            let sw_lbl = if is_cur {
                                format!("进入对话##aisw_{i}")
                            } else {
                                format!("切换##aisw_{i}")
                            };
                            if ui.button(sw_lbl) {
                                act_sw = Some(i);
                            }
                            ui.same_line();
                            if ui.button(format!("删除##aidel_{i}")) {
                                act_del = Some(i);
                            }
                        }
                        if let Some(i) = act_sw {
                            if let Ok(m) = self.ai_auth.switch_to(i) {
                                self.ai_bridge.status = m;
                            }
                        }
                        if let Some(i) = act_del {
                            if let Ok(m) = self.ai_auth.remove(i) {
                                self.ai_bridge.status = m;
                            }
                        }
                    }
                    // Bottom row with 4-dot theme switcher on login view too
                    let avail_h = ui.content_region_avail()[1];
                    if avail_h > 28.0 {
                        ui.dummy([0.0, avail_h - 24.0]);
                    }
                    let st_cur = ui.cursor_pos();
                    let avail_w = ui.content_region_avail()[0];
                    ui.text_disabled("配置保存于 ai_accounts.cfg");
                    let dots_w = 60.0f32;
                    if avail_w > dots_w + 40.0 {
                        ui.set_cursor_pos([st_cur[0] + avail_w - dots_w, st_cur[1] - 1.0]);
                        if draw_theme_dots_btn(ui, "##ai_theme_dots_login", &th, self.ai_theme_idx)
                        {
                            self.ai_theme_idx = (self.ai_theme_idx + 1) % 4;
                            save_ai_theme(self.ai_theme_idx);
                        }
                    }
                    return;
                }

                // Active logged-in account strip: [account] [切换] [退出]
                if let Some(cur_acc) = self.ai_auth.current().cloned() {
                    let _ac = ui.push_style_color(imgui::StyleColor::Text, th.muted);
                    ui.text(format!("已登录：{}", cur_acc.display_tag()));
                    drop(_ac);
                    ui.same_line();
                    if ui.small_button("切换##ai_sw_open") {
                        self.ai_auth.show_login = true;
                        self.ai_auth.auth_msg.clear();
                    }
                    ui.same_line();
                    if ui.small_button("退出##ai_logout") {
                        if let Ok(m) = self.ai_auth.logout() {
                            self.ai_bridge.status = m;
                        }
                    }
                }

                let has_draft = !self.ai_bridge.query.trim().is_empty();
                let (voice_lbl, vcol, vhcol) = if self.ai_bridge.recording {
                    (
                        "停止识别(B)",
                        [0.86, 0.24, 0.20, 1.0],
                        [0.94, 0.32, 0.27, 1.0],
                    )
                } else if self.ai_bridge.busy {
                    // busy 时顶部键不再显示成可发送状态
                    ("处理中…", th.clr_btn, th.clr_hover)
                } else if has_draft {
                    (
                        "发送草稿(B/回车)",
                        [0.90, 0.54, 0.14, 1.0],
                        [0.96, 0.62, 0.22, 1.0],
                    )
                } else {
                    ("录音(B)", th.rec_btn, th.rec_hover)
                };
                let main_w = (ui.content_region_avail()[0] - 10.0) * 0.66;
                let _cv = ui.push_style_color(imgui::StyleColor::Button, vcol);
                let _cvh = ui.push_style_color(imgui::StyleColor::ButtonHovered, vhcol);
                let _cva = ui.push_style_color(imgui::StyleColor::ButtonActive, vhcol);
                let _cvt = ui.push_style_color(imgui::StyleColor::Text, th.btn_text);
                if ui.button_with_size(voice_lbl, [main_w, 36.0]) {
                    if self.ai_bridge.recording {
                        self.ai_bridge.trigger(BridgeMode::VoiceStopStt, String::new());
                    } else if !self.ai_bridge.busy {
                        if has_draft {
                            let q = self.ai_bridge.query.clone();
                            let ws = self
                                .locked_world_state
                                .clone()
                                .or_else(world_state::capture_snapshot_json);
                            match self.ai_auth.current().cloned() {
                                Some(acc) if !acc.is_bridge => {
                                    self.ai_bridge.trigger_direct_chat(acc, q, ws);
                                }
                                _ => self
                                    .ai_bridge
                                    .trigger_with_world_state(BridgeMode::AskAi, q, ws),
                            }
                        } else {
                            self.ai_bridge.trigger(BridgeMode::VoiceStart, String::new());
                        }
                    } else {
                        // busy：点击不重复入队
                    }
                }
                drop(_cvt);
                drop(_cva);
                drop(_cvh);
                drop(_cv);
                ui.same_line();
                let _cb = ui.push_style_color(imgui::StyleColor::Button, th.shot_btn);
                let _cbh = ui.push_style_color(imgui::StyleColor::ButtonHovered, th.shot_hover);
                let _cba = ui.push_style_color(imgui::StyleColor::ButtonActive, th.shot_hover);
                let _cbt = ui.push_style_color(imgui::StyleColor::Text, th.btn_text);
                let scr_lbl = if self.ai_bridge.busy {
                    "分析中…"
                } else {
                    "截屏问"
                };
                if ui.button_with_size(scr_lbl, [-1.0, 36.0]) {
                    let q = self.ai_bridge.query.clone();
                    let ws = self
                        .locked_world_state
                        .clone()
                        .or_else(world_state::capture_snapshot_json);
                    self.ai_bridge.trigger_with_world_state(BridgeMode::AskScreen, q, ws);
                }
                drop(_cbt);
                drop(_cba);
                drop(_cbh);
                drop(_cb);

                let _th = ui.push_style_color(imgui::StyleColor::Text, th.hover_text);
                let bar_txt = self
                    .last_hover_world
                    .as_deref()
                    .unwrap_or(&self.hover_bar_text);
                ui.text_wrapped(bar_txt);
                drop(_th);

                ui.spacing();
                let out_h = (ui.content_region_avail()[1] - 78.0).max(160.0);
                ui.child_window("ai_chat_out")
                    .size([0.0, out_h])
                    .border(true)
                    .build(|| {
                        let has_pending =
                            self.ai_bridge.busy && self.ai_bridge.pending_question.is_some();
                        if self.ai_bridge.history.is_empty() && !has_pending {
                            if self.ai_bridge.output.is_empty() {
                                ui.text_wrapped("暂无对话，点上方「截屏问」或直接输入提问。");
                            } else {
                                ui.text_wrapped(&self.ai_bridge.output);
                            }
                        } else {
                            for (q, a) in &self.ai_bridge.history {
                                let _tq = ui.push_style_color(
                                    imgui::StyleColor::Text,
                                    th.user_text,
                                );
                                ui.text_wrapped(format!("你：{}", q));
                                drop(_tq);
                                ui.text_wrapped(a);
                                ui.spacing();
                                ui.separator();
                                ui.spacing();
                            }
                            if has_pending {
                                if let Some(ref pq) = self.ai_bridge.pending_question {
                                    let _tq = ui.push_style_color(
                                        imgui::StyleColor::Text,
                                        th.user_text,
                                    );
                                    ui.text_wrapped(format!("你：{}", pq));
                                    drop(_tq);
                                }
                                let _tp = ui.push_style_color(
                                    imgui::StyleColor::Text,
                                    th.muted,
                                );
                                ui.text_wrapped(&self.ai_bridge.output);
                                drop(_tp);
                            } else if self.ai_bridge.status.contains("失败")
                                && !self.ai_bridge.output.is_empty()
                            {
                                let _te = ui.push_style_color(
                                    imgui::StyleColor::Text,
                                    [0.98, 0.52, 0.36, 1.0],
                                );
                                ui.text_wrapped(&self.ai_bridge.output);
                                drop(_te);
                                if self.ai_auth.current().map(|a| a.is_bridge).unwrap_or(false) {
                                    ui.spacing();
                                    let _cs = ui.push_style_color(imgui::StyleColor::Button, th.send_btn);
                                    let _csh = ui.push_style_color(imgui::StyleColor::ButtonHovered, th.send_hover);
                                    let _cst = ui.push_style_color(imgui::StyleColor::Text, th.btn_text);
                                    if ui.button("改用 API Key 直连##ai_switch_api") {
                                        self.ai_auth.apply_preset(0);
                                        self.ai_auth.show_login = true;
                                    }
                                    drop(_cst);
                                    drop(_csh);
                                    drop(_cs);
                                }
                            }
                        }
                        if self.ai_bridge.auto_scroll {
                            ui.set_scroll_here_y_with_ratio(1.0);
                            self.ai_bridge.auto_scroll = false;
                        }
                    });

                ui.spacing();
                let _wi = ui.push_item_width(-152.0);
                let enter_send = ui
                    .input_text("##ai_chat_in", &mut self.ai_bridge.query)
                    .hint("输入问题，回车发送...")
                    .enter_returns_true(true)
                    .build();
                drop(_wi);
                if ui.is_item_active() {
                    let rp = ui.item_rect_min();
                    ime_fix::set_composition_pos(rp[0], rp[1] - 4.0);
                    ime_fix::draw_candidate_overlay(ui, rp[0], rp[1] - 8.0);
                }
                if enter_send {
                    let q = self.ai_bridge.query.clone();
                    let ws = self
                        .locked_world_state
                        .clone()
                        .or_else(world_state::capture_snapshot_json);
                    match self.ai_auth.current().cloned() {
                        Some(acc) if !acc.is_bridge => {
                            self.ai_bridge.trigger_direct_chat(acc, q, ws);
                        }
                        _ => self.ai_bridge.trigger_with_world_state(BridgeMode::AskAi, q, ws),
                    }
                }
                let _v_bfp = ui.push_style_var(imgui::StyleVar::FramePadding([6.0, 5.0]));
                let _v_bis = ui.push_style_var(imgui::StyleVar::ItemSpacing([5.0, 6.0]));
                ui.same_line();
                let send_lbl = if self.ai_bridge.busy {
                    "发送中…"
                } else {
                    "发送"
                };
                let _cs = ui.push_style_color(imgui::StyleColor::Button, th.send_btn);
                let _csh = ui.push_style_color(imgui::StyleColor::ButtonHovered, th.send_hover);
                let _csa = ui.push_style_color(imgui::StyleColor::ButtonActive, th.send_hover);
                let _cst = ui.push_style_color(imgui::StyleColor::Text, th.btn_text);
                if ui.button(send_lbl) {
                    let q = self.ai_bridge.query.clone();
                    let ws = self
                        .locked_world_state
                        .clone()
                        .or_else(world_state::capture_snapshot_json);
                    match self.ai_auth.current().cloned() {
                        Some(acc) if !acc.is_bridge => {
                            self.ai_bridge.trigger_direct_chat(acc, q, ws);
                        }
                        _ => self.ai_bridge.trigger_with_world_state(BridgeMode::AskAi, q, ws),
                    }
                }
                drop(_cst);
                drop(_csa);
                drop(_csh);
                drop(_cs);
                ui.same_line();
                let _cc = ui.push_style_color(imgui::StyleColor::Button, th.clr_btn);
                let _cch = ui.push_style_color(imgui::StyleColor::ButtonHovered, th.clr_hover);
                let _cca = ui.push_style_color(imgui::StyleColor::ButtonActive, th.clr_hover);
                let _cct = ui.push_style_color(imgui::StyleColor::Text, th.clr_text);
                if ui.button("清空") {
                    self.ai_bridge.trigger(BridgeMode::ChatClear, String::new());
                }
                drop(_cct);
                drop(_cca);
                drop(_cch);
                drop(_cc);
                drop(_v_bis);
                drop(_v_bfp);

                // Bottom row: status text on the left + 4-dot theme switcher on the far right
                let st_cur = ui.cursor_pos();
                let avail_w = ui.content_region_avail()[0];
                ui.text_disabled(&self.ai_bridge.status);
                let dots_w = 60.0f32;
                if avail_w > dots_w + 40.0 {
                    ui.set_cursor_pos([st_cur[0] + avail_w - dots_w, st_cur[1] - 1.0]);
                    if draw_theme_dots_btn(ui, "##ai_theme_dots", &th, self.ai_theme_idx) {
                        self.ai_theme_idx = (self.ai_theme_idx + 1) % 4;
                        save_ai_theme(self.ai_theme_idx);
                    }
                }
            });
        if !open && self.ai_win_open {
            self.locked_world_state = None;
        }
        self.ai_win_open = open;
    }

    fn draw_policy_panel(&mut self, ui: &Ui) {
        ui.text_colored([0.98, 0.72, 0.30, 1.0], "矮人 AI 策略技能（实时作用于 Worker::GetEnemy 钩子）");
        ui.separator();
        let cur = AI_SKILL_POLICY.load(Ordering::Relaxed);
        let items: [(u32, &str, &str); 5] = [
            (4, "智能融合(推荐)", "综合原版均衡/战斗/采集优点：家危护门、家安点杀探索者、残血补刀、低血(<30%)自动避战+防扎堆+短冷却重试。"),
            (0, "默认均衡", "庇护所内与 Boss 适度优先，防扎堆。"),
            (1, "守门护家", "强优先攻击闯入庇护所范围的敌人，不追远怪。"),
            (2, "集火探索者", "超高优先级集火 alien_explorer（唯一必掉磁谐振器）。"),
            (3, "优先斩杀残血", "按敌人剩余血量加权，快速收割减员。"),
        ];
        for (id, label, desc) in items {
            let btn_lbl = if cur == id {
                format!("【已启用】{label}##pol_{id}")
            } else {
                format!("启用 {label}##pol_{id}")
            };
            if ui.button(btn_lbl) {
                AI_SKILL_POLICY.store(id, Ordering::Relaxed);
                SMART_AI_ENABLED.store(true, Ordering::Relaxed);
            }
            ui.same_line();
            ui.text_disabled(desc);
        }
        ui.separator();
        let mut retreat = AI_SKILL_LOW_HP_RETREAT.load(Ordering::Relaxed);
        if ui.checkbox("低血暂避（矮人血量 < 30% 时不主动追怪）", &mut retreat) {
            AI_SKILL_LOW_HP_RETREAT.store(retreat, Ordering::Relaxed);
        }
        let st = read_smart_ai_stats();
        ui.separator();
        ui.text_wrapped(format!(
            "当前策略：{} | 智能寻敌：{} | 敌人：{} | 已分配目标：{} | 低血避战累计：{} | 任务短冷却缩短：{}",
            read_skill_policy_label(),
            if SMART_AI_ENABLED.load(Ordering::Relaxed) { "开" } else { "关" },
            st.enemies,
            st.assigned_targets,
            st.retreat_skips,
            st.exclude_shortened
        ));
        ui.spacing();
        ui.separator();
        ui.text_colored([0.98, 0.72, 0.30, 1.0], "对照原版任务滑块（来自 data/task_presets.csv）");
        ui.text_wrapped("原版缺陷：平衡/备战的「搜索距离」仅 0.15/0.16（太近）、3 种预设「按技能分配」全卡在 0.50、备战把「搬运/烹饪」清零导致饿死或漏物资。");
        ui.text_wrapped("建议在左侧「自定义」页调成：距离 0.55 | 勇气 0.72 | 按技能 0.90 | 挖矿 0.55 | 伐木 0.65 | 搬运 0.85 | 兵器 0.95 | 建造 0.90 | 烹饪 0.45。");
        ui.spacing();
        ui.text_disabled("说明：敌方 AI 策略（围门/包抄/分波）需先逆向敌方寻路钩子，本版暂未接入。");
    }

    /// 左上角原版策略栏旁与 AI 按钮同款古金四色玻璃「智能融合」圆形徽章（仅进存档后显示，左键开/关，中键拖动）。
    fn draw_fusion_quick_chip(&mut self, ui: &Ui) {
        if self.warehouse_cache.is_none() && self.frame_count % 60 != 0 {
            return;
        }
        if self.warehouse_cache.is_none() {
            self.warehouse_cache = read_warehouse_summary();
        }
        if self.warehouse_cache.is_none() {
            return;
        }
        let ds = ui.io().display_size;
        let scale = (ds[1] / 1440.0).clamp(0.62, 1.5);
        let size = (82.0 * scale).round().clamp(52.0, 118.0);
        let max_x = (ds[0] - size - 6.0).max(6.0);
        let max_y = (ds[1] - size - 6.0).max(6.0);
        // Sits cleanly right of the native green gear icon (x=425, cy=111 at 2560x1440), zero overlap.
        let def_x = (440.0 * scale).clamp(6.0, max_x);
        let def_y = (111.0 * scale - size * 0.5).clamp(6.0, max_y);
        let mut pos = self.fusion_pos.unwrap_or([def_x, def_y]);
        pos[0] = pos[0].clamp(6.0, max_x);
        pos[1] = pos[1].clamp(6.0, max_y);

        if self.fusion_dragging {
            if ui.is_mouse_down(imgui::MouseButton::Middle) {
                let mp = ui.io().mouse_pos;
                pos[0] = (mp[0] - self.fusion_drag_off[0]).clamp(6.0, max_x);
                pos[1] = (mp[1] - self.fusion_drag_off[1]).clamp(6.0, max_y);
                self.fusion_pos = Some(pos);
            } else {
                self.fusion_dragging = false;
            }
        }

        let active_mode = SMART_AI_ENABLED.load(Ordering::Relaxed)
            && AI_SKILL_POLICY.load(Ordering::Relaxed) == 4;
        let tex_opt = self.fusion_fab_tex;
        let _c_bg = ui.push_style_color(imgui::StyleColor::WindowBg, [0.0, 0.0, 0.0, 0.0]);
        let _c_bd = ui.push_style_color(imgui::StyleColor::Border, [0.0, 0.0, 0.0, 0.0]);
        let _v_wb = ui.push_style_var(imgui::StyleVar::WindowBorderSize(0.0));
        let _v_wp = ui.push_style_var(imgui::StyleVar::WindowPadding([0.0, 0.0]));

        let mut clicked = false;
        let mut hovered = false;
        ui.window("##ctw_fusion_medallion")
            .position(pos, Condition::Always)
            .size([size, size], Condition::Always)
            .title_bar(false)
            .resizable(false)
            .scroll_bar(false)
            .movable(false)
            .build(|| {
                let win_pos = ui.window_pos();
                let center = [win_pos[0] + size * 0.5, win_pos[1] + size * 0.5];
                clicked = ui.invisible_button("##fusion_medallion_btn", [size, size]);
                hovered = ui.is_item_hovered();
                let pressed = ui.is_item_active();
                let dl = ui.get_window_draw_list();
                let draw_r = if pressed { size * 0.45 } else { size * 0.485 };

                // Subtle dark wooden socket backdrop so it blends natively with TaskEqualizer bar.
                dl.add_circle(center, draw_r + 2.0, [0.22f32, 0.14, 0.07, 0.85])
                    .filled(true)
                    .num_segments(48)
                    .build();

                // Radiant golden halo when Smart Fusion is active (or hovered).
                if active_mode {
                    dl.add_circle(center, draw_r + 2.6, [1.0f32, 0.84, 0.30, 0.82])
                        .thickness(2.6)
                        .num_segments(48)
                        .build();
                } else if hovered {
                    dl.add_circle(center, draw_r + 2.0, [0.95f32, 0.86, 0.55, 0.50])
                        .thickness(2.0)
                        .num_segments(48)
                        .build();
                }

                let p_min = [center[0] - draw_r, center[1] - draw_r];
                let p_max = [center[0] + draw_r, center[1] + draw_r];
                if let Some(tex_id) = tex_opt {
                    let tint = if pressed {
                        [0.88f32, 0.82, 0.72, 1.0]
                    } else if active_mode {
                        [1.0f32, 1.0, 1.0, 1.0]
                    } else {
                        [0.58f32, 0.56, 0.54, 0.90]
                    };
                    dl.add_image(tex_id, p_min, p_max).col(tint).build();
                } else {
                    dl.add_circle(center, draw_r - 2.0, [0.76f32, 0.62, 0.28, 1.0])
                        .filled(true)
                        .num_segments(48)
                        .build();
                }
                if hovered {
                    let st_txt = if active_mode { "已开启" } else { "已关闭" };
                    ui.tooltip_text(format!(
                        "智能融合矮人策略：{st_txt}\n左键开/关 · 中键拖动微调\n（护门+探索者+补刀+低血避战 · 详见 F8 策略）"
                    ));
                }
            });

        if clicked {
            if active_mode {
                AI_SKILL_POLICY.store(0, Ordering::Relaxed);
                self.report(Ok("已切回：默认均衡（原版权重）".to_string()));
            } else {
                AI_SKILL_POLICY.store(4, Ordering::Relaxed);
                SMART_AI_ENABLED.store(true, Ordering::Relaxed);
                self.report(Ok("已开启：智能融合（护门+探索者+补刀+低血避战）".to_string()));
            }
        }
        if hovered && ui.is_mouse_clicked(imgui::MouseButton::Middle) {
            let mp = ui.io().mouse_pos;
            self.fusion_dragging = true;
            self.fusion_drag_off = [mp[0] - pos[0], mp[1] - pos[1]];
        }
    }

    /// 选中物品后，在「作坊/仓库」或「商店」的 (i) 按钮左侧出现的紧凑增减胶囊条
    /// （优先读取游戏 engLayoutObject 实时坐标，自适应任意分辨率/DPI/窗口化；装备界面整合到右侧角色面板）。
    fn draw_selected_item_bar(&mut self, ui: &Ui) {
        let Some(item) = read_selected_dialog_item() else {
            self.item_bar_dragging = false;
            self.last_logged_sel_id = None;
            return;
        };
        if item.source == "装备" {
            // In CharInvDialog there is no bottom (i) button — handled cleanly inside draw_char_editor_panel.
            self.item_bar_dragging = false;
            return;
        }
        let key = (item.id, item.source);
        if self.last_logged_sel_id != Some(key) {
            self.last_logged_sel_id = Some(key);
            log_line(&format!(
                "SelectedItem [{}]: id={} name={} zh={} count={}",
                item.source, item.id, item.name, item.zh, item.count
            ));
        }

        let ds = ui.io().display_size;
        let scale = (ds[1] / 1440.0).clamp(0.65, 1.5);
        let bar_w = (248.0 * scale).round().clamp(196.0, 320.0);
        let bar_h = (34.0 * scale).round().clamp(28.0, 46.0);
        let max_x = (ds[0] - bar_w - 4.0).max(4.0);
        let max_y = (ds[1] - bar_h - 4.0).max(4.0);
        let anchor = read_active_dialog_anchor(ds);
        let (def_x, def_y) = if let Some(ir) = anchor.info_rect {
            // Directly below the bottom gold (i) button (outside the frame so it never covers item name).
            ((ir[0] + ir[2]) * 0.5 - bar_w * 0.5, ir[3] + 10.0 * scale)
        } else if let Some(dr) = anchor.rect {
            // Outside the bottom wooden rim of InventoryDialog/ShopDialog, centered right beneath (i).
            let dw = dr[2] - dr[0];
            let dh = dr[3] - dr[1];
            if anchor.state == 5 {
                (dr[0] + dw * 0.50 - bar_w * 0.5, dr[1] + dh * 0.90)
            } else {
                (dr[0] + dw * 0.535 - bar_w, dr[1] + dh * 0.875)
            }
        } else {
            // Height-scaled centered dialog fallback (resolution/aspect-ratio independent).
            let half_h = ds[1] * 0.5;
            let cx = ds[0] * 0.5;
            (cx + 0.295 * ds[1] - bar_w, half_h + 0.359 * ds[1] - bar_h * 0.5)
        };
        let mut pos = self.item_bar_pos.unwrap_or([def_x, def_y]);
        pos[0] = pos[0].clamp(4.0, max_x);
        pos[1] = pos[1].clamp(4.0, max_y);

        if self.item_bar_dragging {
            if ui.is_mouse_down(imgui::MouseButton::Middle) {
                let mp = ui.io().mouse_pos;
                pos[0] = (mp[0] - self.item_bar_drag_off[0]).clamp(4.0, max_x);
                pos[1] = (mp[1] - self.item_bar_drag_off[1]).clamp(4.0, max_y);
                self.item_bar_pos = Some(pos);
            } else {
                self.item_bar_dragging = false;
                save_item_bar_pos(pos);
            }
        }

        let th = ai_theme_palette(self.ai_theme_idx);
        let _c_bg = ui.push_style_color(imgui::StyleColor::WindowBg, th.win_bg);
        let _c_bd = ui.push_style_color(imgui::StyleColor::Border, th.border);
        let _c_bt = ui.push_style_color(imgui::StyleColor::Button, th.clr_btn);
        let _c_bh = ui.push_style_color(imgui::StyleColor::ButtonHovered, th.clr_hover);
        let _c_ba = ui.push_style_color(imgui::StyleColor::ButtonActive, th.clr_hover);
        let _c_tx = ui.push_style_color(imgui::StyleColor::Text, th.text);
        let _v_wr = ui.push_style_var(imgui::StyleVar::WindowRounding(10.0));
        let _v_fr = ui.push_style_var(imgui::StyleVar::FrameRounding(6.0));
        let _v_wp = ui.push_style_var(imgui::StyleVar::WindowPadding([6.0, 5.0]));
        let _v_fp = ui.push_style_var(imgui::StyleVar::FramePadding([5.0, 3.0]));
        let _v_sp = ui.push_style_var(imgui::StyleVar::ItemSpacing([4.0, 3.0]));

        let mut delta_act: Option<i32> = None;
        let mut bar_hovered = false;
        ui.window("##ctw_selected_item_bar")
            .position(pos, Condition::Always)
            .size([bar_w, bar_h], Condition::Always)
            .title_bar(false)
            .resizable(false)
            .scroll_bar(false)
            .movable(false)
            .build(|| {
                let mut first = true;
                for (lbl, target) in [
                    ("-10", (item.count - 10).max(0)),
                    ("-1", (item.count - 1).max(0)),
                ] {
                    if !first {
                        ui.same_line();
                    }
                    first = false;
                    if ui.button(format!("{lbl}##qib_{lbl}")) {
                        delta_act = Some(target);
                    }
                }
                ui.same_line();
                let _tc = ui.push_style_color(imgui::StyleColor::Text, th.user_text);
                ui.text(format!("{}", item.count));
                drop(_tc);
                if ui.is_item_hovered() {
                    ui.tooltip_text(format!(
                        "{} · {} ({})\n中键拖动微调位置",
                        item.source, item.zh, item.name
                    ));
                }
                for (lbl, target) in [
                    ("+1", (item.count + 1).min(99_999)),
                    ("+10", (item.count + 10).min(99_999)),
                    ("999", 999),
                ] {
                    ui.same_line();
                    let is_999 = lbl == "999";
                    let _cb_opt = if is_999 {
                        Some((
                            ui.push_style_color(imgui::StyleColor::Button, th.send_btn),
                            ui.push_style_color(imgui::StyleColor::ButtonHovered, th.send_hover),
                            ui.push_style_color(imgui::StyleColor::Text, th.btn_text),
                        ))
                    } else {
                        None
                    };
                    if ui.button(format!("{lbl}##qib_{lbl}")) {
                        delta_act = Some(target);
                    }
                    drop(_cb_opt);
                }
                bar_hovered = ui.is_window_hovered();
            });

        if bar_hovered && ui.is_mouse_clicked(imgui::MouseButton::Middle) {
            let mp = ui.io().mouse_pos;
            self.item_bar_dragging = true;
            self.item_bar_drag_off = [mp[0] - pos[0], mp[1] - pos[1]];
        }
        if let Some(target) = delta_act {
            let r = set_single_item_count(item.id, &item.zh, target);
            self.report(r);
            self.item_results_frame = 0;
            self.warehouse_cache_frame = 0;
        }
    }

    /// 角色/装备界面（CharInvDialog）右侧停靠的紧凑修改面板：血量 / 饥饿 / 技能熟练度 / 当前选中装备数量。
    /// 优先贴合游戏 `engLayoutObject` 实时右边界，未命中时按视口高度等比居中回退，适配任意分辨率与设备。
    fn draw_char_editor_panel(&mut self, ui: &Ui) {
        let Some(w) = read_selected_charinv_worker() else {
            self.char_panel_dragging = false;
            self.last_logged_worker_ptr = 0;
            return;
        };
        if self.last_logged_worker_ptr != w.ptr {
            self.last_logged_worker_ptr = w.ptr;
            log_line(&format!(
                "CharEditor: worker=0x{:X} #{}/{} hp={:.0}/{:.0} sat={:.0} skills={}",
                w.ptr,
                w.idx + 1,
                w.total,
                w.hp,
                w.max_hp,
                w.satiety,
                w.skills.len()
            ));
        }
        let sel_item = read_selected_dialog_item().filter(|it| it.source == "装备");

        let ds = ui.io().display_size;
        let scale = (ds[1] / 1440.0).clamp(0.65, 1.45);
        let panel_w = (310.0 * scale).round().clamp(240.0, 380.0);
        let anchor = read_active_dialog_anchor(ds);
        let (def_x, def_y) = if let Some(dr) = anchor.rect {
            (dr[2] + 8.0 * scale, dr[1] + 18.0 * scale)
        } else {
            // Centered height-scaled CharInvDialog right edge fallback (1080p/1440p/4K/ultrawide safe).
            (ds[0] * 0.5 + 0.312 * ds[1], ds[1] * 0.5 - 0.39 * ds[1])
        };
        let max_x = (ds[0] - panel_w - 6.0).max(6.0);
        let max_y = (ds[1] - 200.0).max(6.0);
        let mut pos = self.char_panel_pos.unwrap_or([def_x, def_y]);
        pos[0] = pos[0].clamp(6.0, max_x);
        pos[1] = pos[1].clamp(6.0, max_y);

        if self.char_panel_dragging {
            if ui.is_mouse_down(imgui::MouseButton::Middle) {
                let mp = ui.io().mouse_pos;
                pos[0] = (mp[0] - self.char_panel_drag_off[0]).clamp(6.0, max_x);
                pos[1] = (mp[1] - self.char_panel_drag_off[1]).clamp(6.0, max_y);
                self.char_panel_pos = Some(pos);
            } else {
                self.char_panel_dragging = false;
            }
        }

        let th = ai_theme_palette(self.ai_theme_idx);
        let _c_bg = ui.push_style_color(imgui::StyleColor::WindowBg, th.win_bg);
        let _c_bd = ui.push_style_color(imgui::StyleColor::Border, th.border);
        let _c_bt = ui.push_style_color(imgui::StyleColor::Button, th.clr_btn);
        let _c_bh = ui.push_style_color(imgui::StyleColor::ButtonHovered, th.clr_hover);
        let _c_ba = ui.push_style_color(imgui::StyleColor::ButtonActive, th.clr_hover);
        let _c_tx = ui.push_style_color(imgui::StyleColor::Text, th.text);
        let _c_sp = ui.push_style_color(imgui::StyleColor::Separator, th.sep);
        let _v_wr = ui.push_style_var(imgui::StyleVar::WindowRounding(10.0));
        let _v_fr = ui.push_style_var(imgui::StyleVar::FrameRounding(6.0));
        let _v_wp = ui.push_style_var(imgui::StyleVar::WindowPadding([10.0, 8.0]));
        let _v_fp = ui.push_style_var(imgui::StyleVar::FramePadding([6.0, 3.0]));
        let _v_sp = ui.push_style_var(imgui::StyleVar::ItemSpacing([5.0, 4.0]));

        let mut action_msg: Option<Result<String, String>> = None;
        let mut panel_hovered = false;
        ui.window("##ctw_char_editor_panel")
            .position(pos, Condition::Always)
            .size([panel_w, 0.0], Condition::Always)
            .title_bar(false)
            .resizable(false)
            .scroll_bar(false)
            .movable(false)
            .build(|| {
                let wp = ui.window_pos();
                draw_4color_ribbon(ui, wp, panel_w);
                ui.dummy([0.0, 4.0]);
                let _hc = ui.push_style_color(imgui::StyleColor::Text, th.user_text);
                ui.text(format!("角色快捷修改  #{}/{}", w.idx + 1, w.total));
                drop(_hc);
                ui.same_line();
                let _mc = ui.push_style_color(imgui::StyleColor::Text, th.muted);
                ui.text("(中键拖动)");
                drop(_mc);
                ui.separator();

                // 血量
                ui.text(format!("血量：{:.0} / {:.0}", w.hp, w.max_hp));
                if ui.button("-10##chp_m10") {
                    action_msg = Some(set_worker_hp(w.ptr, w.hp - 10.0, false));
                }
                ui.same_line();
                if ui.button("+10##chp_p10") {
                    action_msg = Some(set_worker_hp(w.ptr, w.hp + 10.0, false));
                }
                ui.same_line();
                if ui.button("满血##chp_full") {
                    action_msg = Some(set_worker_hp(w.ptr, w.max_hp, false));
                }
                for preset in [100.0f32, 200.0, 500.0, 999.0] {
                    if preset > 100.0 {
                        ui.same_line();
                    }
                    let is_999 = preset >= 999.0;
                    let _cb = if is_999 {
                        Some((
                            ui.push_style_color(imgui::StyleColor::Button, th.send_btn),
                            ui.push_style_color(imgui::StyleColor::ButtonHovered, th.send_hover),
                            ui.push_style_color(imgui::StyleColor::Text, th.btn_text),
                        ))
                    } else {
                        None
                    };
                    if ui.button(format!("{preset:.0}##chp_{preset:.0}")) {
                        action_msg = Some(set_worker_hp(w.ptr, preset, true));
                    }
                    drop(_cb);
                }

                ui.separator();
                // 饥饿
                ui.text(format!("饥饿：{:.0} / 100", w.satiety));
                if ui.button("-20##csat_m20") {
                    action_msg = Some(set_worker_satiety(w.ptr, w.satiety - 20.0));
                }
                ui.same_line();
                if ui.button("+20##csat_p20") {
                    action_msg = Some(set_worker_satiety(w.ptr, w.satiety + 20.0));
                }
                ui.same_line();
                let _cs = ui.push_style_color(imgui::StyleColor::Button, th.send_btn);
                let _csh = ui.push_style_color(imgui::StyleColor::ButtonHovered, th.send_hover);
                let _cst = ui.push_style_color(imgui::StyleColor::Text, th.btn_text);
                if ui.button("满饱 100##csat_100") {
                    action_msg = Some(set_worker_satiety(w.ptr, 100.0));
                }
                drop(_cst);
                drop(_csh);
                drop(_cs);

                ui.separator();
                // 技能熟练度
                ui.text(format!("技能熟练度 ({} 项)", w.skills.len()));
                if w.skills.is_empty() {
                    let _mc = ui.push_style_color(imgui::StyleColor::Text, th.muted);
                    ui.text("当前角色暂无已激活技能");
                    drop(_mc);
                } else {
                    for sk in &w.skills {
                        ui.text(format!("{}  {:.0}", sk.zh, sk.value));
                        ui.same_line();
                        if ui.button(format!("-10##skm_{}", sk.index)) {
                            action_msg = Some(set_worker_skill(w.ptr, sk.index, sk.value - 10.0));
                        }
                        ui.same_line();
                        if ui.button(format!("+1##sk1_{}", sk.index)) {
                            action_msg = Some(set_worker_skill(w.ptr, sk.index, sk.value + 1.0));
                        }
                        ui.same_line();
                        if ui.button(format!("+10##sk10_{}", sk.index)) {
                            action_msg = Some(set_worker_skill(w.ptr, sk.index, sk.value + 10.0));
                        }
                        ui.same_line();
                        let _cb = ui.push_style_color(imgui::StyleColor::Button, th.send_btn);
                        let _cbh = ui.push_style_color(imgui::StyleColor::ButtonHovered, th.send_hover);
                        let _cbt = ui.push_style_color(imgui::StyleColor::Text, th.btn_text);
                        if ui.button(format!("100##skmax_{}", sk.index)) {
                            action_msg = Some(set_worker_skill(w.ptr, sk.index, 100.0));
                        }
                        drop(_cbt);
                        drop(_cbh);
                        drop(_cb);
                    }
                    if ui.button("全部 +10##skall_p10") {
                        action_msg = Some(set_worker_all_skills(w.ptr, Some(10.0), 100.0));
                    }
                    ui.same_line();
                    let _cb = ui.push_style_color(imgui::StyleColor::Button, th.send_btn);
                    let _cbh = ui.push_style_color(imgui::StyleColor::ButtonHovered, th.send_hover);
                    let _cbt = ui.push_style_color(imgui::StyleColor::Text, th.btn_text);
                    if ui.button("全部 100##skall_100") {
                        action_msg = Some(set_worker_all_skills(w.ptr, None, 100.0));
                    }
                    drop(_cbt);
                    drop(_cbh);
                    drop(_cb);
                }

                // 选中装备/物品快捷数量
                if let Some(ref it) = sel_item {
                    ui.separator();
                    let _mc = ui.push_style_color(imgui::StyleColor::Text, th.muted);
                    ui.text(format!("当前装备：{} ({})", it.zh, it.count));
                    drop(_mc);
                    for (lbl, tgt) in [
                        ("-10", (it.count - 10).max(0)),
                        ("-1", (it.count - 1).max(0)),
                        ("+1", (it.count + 1).min(99_999)),
                        ("+10", (it.count + 10).min(99_999)),
                        ("999", 999),
                    ] {
                        if lbl != "-10" {
                            ui.same_line();
                        }
                        let is_999 = lbl == "999";
                        let _cb = if is_999 {
                            Some((
                                ui.push_style_color(imgui::StyleColor::Button, th.send_btn),
                                ui.push_style_color(imgui::StyleColor::ButtonHovered, th.send_hover),
                                ui.push_style_color(imgui::StyleColor::Text, th.btn_text),
                            ))
                        } else {
                            None
                        };
                        if ui.button(format!("{lbl}##ch_it_{lbl}")) {
                            action_msg = Some(set_single_item_count(it.id, &it.zh, tgt));
                        }
                        drop(_cb);
                    }
                }
                panel_hovered = ui.is_window_hovered();
            });

        if panel_hovered && ui.is_mouse_clicked(imgui::MouseButton::Middle) {
            let mp = ui.io().mouse_pos;
            self.char_panel_dragging = true;
            self.char_panel_drag_off = [mp[0] - pos[0], mp[1] - pos[1]];
        }
        if let Some(res) = action_msg {
            self.report(res);
            self.workers_hp_cache_frame = 0;
            self.warehouse_cache_frame = 0;
            self.item_results_frame = 0;
        }
    }

    /// 科技树下方原生画风「AI」圆形徽章（等比对齐右侧三个原生圆按钮；左键开/关，中键拖动记忆位置）。
    fn draw_ai_fab(&mut self, ui: &Ui) {
        let ds = ui.io().display_size;
        // Match native right-side Spine buttons (~84px ring at 2560x1440, proportional to viewport height).
        let scale = (ds[1] / 1440.0).clamp(0.62, 1.5);
        let size = (86.0 * scale).round();
        let max_x = (ds[0] - size - 4.0).max(4.0);
        let max_y = (ds[1] - size - 4.0).max(4.0);
        let def_x = (ds[0] - 49.0 * scale - size * 0.5).clamp(4.0, max_x);
        let def_y = (416.0 * scale).clamp(4.0, max_y);
        let mut pos = self.ai_fab_pos.unwrap_or([def_x, def_y]);
        pos[0] = pos[0].clamp(4.0, max_x);
        pos[1] = pos[1].clamp(4.0, max_y);

        if self.ai_fab_dragging {
            if ui.is_mouse_down(imgui::MouseButton::Middle) {
                let mp = ui.io().mouse_pos;
                pos[0] = (mp[0] - self.ai_fab_drag_off[0]).clamp(4.0, max_x);
                pos[1] = (mp[1] - self.ai_fab_drag_off[1]).clamp(4.0, max_y);
                self.ai_fab_pos = Some(pos);
            } else {
                self.ai_fab_dragging = false;
                save_fab_pos(pos);
            }
        }

        // Completely transparent frameless window so only the circular gold medallion shows.
        let _c_bg = ui.push_style_color(imgui::StyleColor::WindowBg, [0.0, 0.0, 0.0, 0.0]);
        let _c_bd = ui.push_style_color(imgui::StyleColor::Border, [0.0, 0.0, 0.0, 0.0]);
        let _v_wb = ui.push_style_var(imgui::StyleVar::WindowBorderSize(0.0));
        let _v_wp = ui.push_style_var(imgui::StyleVar::WindowPadding([0.0, 0.0]));

        let mut clicked = false;
        let mut hovered = false;
        let open_now = self.ai_win_open;
        let tex_opt = self.ai_fab_tex;
        ui.window("##ctw_ai_fab")
            .position(pos, Condition::Always)
            .size([size, size], Condition::Always)
            .title_bar(false)
            .resizable(false)
            .scroll_bar(false)
            .movable(false)
            .build(|| {
                let win_pos = ui.window_pos();
                let center = [win_pos[0] + size * 0.5, win_pos[1] + size * 0.5];
                clicked = ui.invisible_button("##ai_medallion_btn", [size, size]);
                hovered = ui.is_item_hovered();
                let active = ui.is_item_active();
                let dl = ui.get_window_draw_list();

                let draw_r = if active { size * 0.46 } else { size * 0.49 };
                let p_min = [center[0] - draw_r, center[1] - draw_r];
                let p_max = [center[0] + draw_r, center[1] + draw_r];

                // Soft hover / open-state golden halo ring matching game UI polish.
                if open_now || hovered {
                    let ring_col = if open_now {
                        [0.35f32, 0.85, 1.0, 0.70]
                    } else {
                        [1.0f32, 0.88, 0.45, 0.60]
                    };
                    dl.add_circle(center, draw_r + 1.0, ring_col)
                        .thickness(2.4)
                        .num_segments(48)
                        .build();
                }

                if let Some(tex_id) = tex_opt {
                    let tint = if active {
                        [0.88f32, 0.84, 0.78, 1.0]
                    } else {
                        [1.0f32, 1.0, 1.0, 1.0]
                    };
                    dl.add_image(tex_id, p_min, p_max).col(tint).build();
                } else {
                    // Fallback vector medallion if texture upload ever fails.
                    dl.add_circle(center, draw_r - 1.0, [0.76f32, 0.68, 0.34, 1.0])
                        .filled(true)
                        .num_segments(48)
                        .build();
                    dl.add_circle(center, draw_r - 6.0, [0.24f32, 0.16, 0.09, 1.0])
                        .filled(true)
                        .num_segments(48)
                        .build();
                    dl.add_text(
                        [center[0] - 9.0, center[1] - 9.0],
                        [1.0f32, 0.86, 0.48, 1.0],
                        "AI",
                    );
                }

                if hovered {
                    ui.tooltip_text("AI 助手（左键开/关 · 中键拖动 · 双击 V 截屏问 AI）");
                }
            });

        if hovered && ui.is_mouse_clicked(imgui::MouseButton::Middle) {
            let mp = ui.io().mouse_pos;
            self.ai_fab_dragging = true;
            self.ai_fab_drag_off = [mp[0] - pos[0], mp[1] - pos[1]];
        }

        if clicked && !self.ai_fab_dragging {
            self.ai_win_open = !self.ai_win_open;
        }
    }
}

impl ImguiRenderLoop for OverlayApp {
    fn initialize<'a>(
        &'a mut self,
        ctx: &mut Context,
        render_context: &'a mut dyn RenderContext,
    ) {
        Self::load_chinese_font(ctx);
        Self::apply_warm_dark_style(ctx);
        const AI_MEDALLION_RGBA: &[u8] = include_bytes!("../assets/ai_medallion_160.rgba");
        match render_context.load_texture(AI_MEDALLION_RGBA, 160, 160) {
            Ok(tid) => {
                self.ai_fab_tex = Some(tid);
                log_line("Loaded circular gold AI medallion texture (160x160 RGBA).");
            }
            Err(e) => log_line(&format!("AI medallion texture load failed (using vector fallback): {e:?}")),
        }
        const FUSION_MEDALLION_RGBA: &[u8] = include_bytes!("../assets/fusion_medallion_160.rgba");
        match render_context.load_texture(FUSION_MEDALLION_RGBA, 160, 160) {
            Ok(tid) => {
                self.fusion_fab_tex = Some(tid);
                log_line("Loaded circular antique-gold Fusion medallion texture (160x160 RGBA).");
            }
            Err(e) => log_line(&format!("Fusion medallion texture load failed: {e:?}")),
        }
        match install_game_hooks() {
            Ok(msg) => {
                self.hook_status = msg.clone();
                log_line(&msg);
            }
            Err(e) => {
                self.hook_status = format!("Hook 异常：{e}");
                log_line(&self.hook_status);
            }
        }
        match install_smart_ai_hook() {
            Ok(()) => log_line("Smart AI hooks installed: Worker::GetEnemy (0x0084A900) + Worker::ExcludeTask (0x00848080)."),
            Err(e) => log_line(&format!("Smart AI hook failed: {e}")),
        }
        log_line("D3D11 ImGui overlay v0.234 initialized.");
    }

    fn render(&mut self, ui: &mut Ui) {
        self.frame_count = self.frame_count.saturating_add(1);
        if self.frame_count == 30 {
            let ok = ime_fix::ensure_installed();
            log_line(&format!("IME WndProc subclass installed={ok}"));
        }
        ime_fix::set_input_active((self.visible || self.ai_win_open) && ui.io().want_capture_keyboard);
        ime_fix::drain_chars();
        note_render_tick();
        note_frame_dt(ui.io().delta_time);
        if !ui.io().want_capture_mouse {
            if let Some((tx, ty)) = read_world_mouse_tile() {
                self.last_world_tile = Some((tx.max(2), ty.max(2)));
                self.last_screen_pos = Some(ui.io().mouse_pos);
            }
        }
        self.poll_hotkey(ui.io().want_capture_keyboard);

        // Draw crisp crosshair/circle at the recorded spawn point when Mouse mode is active
        if self.visible && self.spawn_mode == SpawnMode::Mouse {
            if let Some([sx, sy]) = self.last_screen_pos {
                let dl = ui.get_background_draw_list();
                let col: [f32; 4] = [1.0, 0.72, 0.16, 0.95];
                dl.add_circle([sx, sy], 22.0, col).thickness(2.0).build();
                dl.add_line([sx - 30.0, sy], [sx + 30.0, sy], col).thickness(2.0).build();
                dl.add_line([sx, sy - 30.0], [sx, sy + 30.0], col).thickness(2.0).build();
                let tag = if let Some((tx, ty)) = self.last_world_tile {
                    format!("刷怪点 ({tx},{ty}) | F7直刷")
                } else {
                    "刷怪点 | F7直刷".to_string()
                };
                dl.add_text([sx + 26.0, sy - 10.0], col, tag);
            }
        }

        // 截屏问 AI 期间自动隐身 0.2s，确保截到纯净游戏画面（不挡任务书/工坊）
        if self.ai_bridge.is_hidden_for_capture() {
            return;
        }

        // 顶部左侧原版 4 个策略按钮旁的小巧「智能融合」一键切换胶囊（仅在存档内显示）
        self.draw_fusion_quick_chip(ui);

        // 常驻科技树旁的暖铜「AI」悬浮小按钮 + 独立精简「AI 助手」聊天弹窗 + 作坊/商店/角色自适应面板
        self.draw_ai_fab(ui);
        self.draw_ai_window(ui);
        self.draw_selected_item_bar(ui);
        self.draw_char_editor_panel(ui);

        if !self.visible {
            return;
        }

        let th = ai_theme_palette(self.ai_theme_idx);
        let _fc_bg = ui.push_style_color(imgui::StyleColor::WindowBg, th.win_bg);
        let _fc_bd = ui.push_style_color(imgui::StyleColor::Border, th.border);
        let _fc_cb = ui.push_style_color(imgui::StyleColor::ChildBg, th.child_bg);
        let _fc_fb = ui.push_style_color(imgui::StyleColor::FrameBg, th.frame_bg);
        let _fc_fh = ui.push_style_color(imgui::StyleColor::FrameBgHovered, th.frame_hover);
        let _fc_fa = ui.push_style_color(imgui::StyleColor::FrameBgActive, th.frame_active);
        let _fc_bt = ui.push_style_color(imgui::StyleColor::Button, th.clr_btn);
        let _fc_bh = ui.push_style_color(imgui::StyleColor::ButtonHovered, th.clr_hover);
        let _fc_ba = ui.push_style_color(imgui::StyleColor::ButtonActive, th.clr_hover);
        let _fc_hd = ui.push_style_color(imgui::StyleColor::Header, th.frame_hover);
        let _fc_hh = ui.push_style_color(imgui::StyleColor::HeaderHovered, th.frame_active);
        let _fc_ha = ui.push_style_color(imgui::StyleColor::HeaderActive, th.frame_active);
        let _fc_cm = ui.push_style_color(imgui::StyleColor::CheckMark, th.send_btn);
        let _fc_tx = ui.push_style_color(imgui::StyleColor::Text, th.text);
        let _fc_td = ui.push_style_color(imgui::StyleColor::TextDisabled, th.muted);
        let _fc_sp = ui.push_style_color(imgui::StyleColor::Separator, th.sep);
        let _fv_wr = ui.push_style_var(imgui::StyleVar::WindowRounding(14.0));
        let _fv_cr = ui.push_style_var(imgui::StyleVar::ChildRounding(10.0));
        let _fv_fr = ui.push_style_var(imgui::StyleVar::FrameRounding(8.0));
        let _fv_wp = ui.push_style_var(imgui::StyleVar::WindowPadding([14.0, 12.0]));

        let mut open = self.visible;
        let mut hide_clicked = false;
        ui.window("CTW增强 游戏内实时控制台 v0.234")
            .title_bar(false)
            .opened(&mut open)
            .position([70.0, 60.0], Condition::FirstUseEver)
            .size([880.0, 820.0], Condition::FirstUseEver)
            .build(|| {
                // Custom sleek top title bar matching AI window + 4-dot theme switcher on far right!
                let wp = ui.window_pos();
                let ws_sz = ui.window_size();
                if th.ribbon {
                    draw_4color_ribbon(ui, wp, ws_sz[0]);
                }
                let bar_y = wp[1] + 5.0;
                ui.get_window_draw_list()
                    .add_rect(
                        [wp[0] + 1.0, bar_y],
                        [wp[0] + ws_sz[0] - 1.0, bar_y + 34.0],
                        th.title_bg,
                    )
                    .filled(true)
                    .rounding(8.0)
                    .build();

                let row_cur = ui.cursor_pos();
                let row_w = ui.content_region_avail()[0];
                let _tc_t = ui.push_style_color(imgui::StyleColor::Text, th.text);
                ui.text("▼  CTW增强 游戏内实时控制台 v0.234");
                drop(_tc_t);

                // Far right: 4-dot theme switcher + close button ×
                let close_w = 24.0f32;
                let dots_w = 60.0f32;
                let gap = 8.0f32;
                if row_w > dots_w + close_w + 180.0 {
                    ui.set_cursor_pos([row_cur[0] + row_w - dots_w - gap - close_w, row_cur[1] - 1.0]);
                    if draw_theme_dots_btn(ui, "##f8_theme_dots", &th, self.ai_theme_idx) {
                        self.ai_theme_idx = (self.ai_theme_idx + 1) % 4;
                        save_ai_theme(self.ai_theme_idx);
                    }
                    ui.set_cursor_pos([row_cur[0] + row_w - close_w, row_cur[1] - 2.0]);
                    let _cb_bg = ui.push_style_color(imgui::StyleColor::Button, [0.0, 0.0, 0.0, 0.0]);
                    let _cb_hv = ui.push_style_color(imgui::StyleColor::ButtonHovered, [0.88, 0.28, 0.24, 0.78]);
                    let _cb_tx = ui.push_style_color(imgui::StyleColor::Text, th.muted);
                    if ui.button_with_size("×##f8_close", [close_w, 22.0]) {
                        hide_clicked = true;
                    }
                    drop(_cb_tx);
                    drop(_cb_hv);
                    drop(_cb_bg);
                }
                ui.set_cursor_pos([row_cur[0], row_cur[1] + 28.0]);
                ui.separator();
                let mut next_tab: Option<PanelTab> = None;
                let mut reload_clicked = false;
                if self.panel_tab == PanelTab::Console {
                    if ui.button("攻略速查") {
                        next_tab = Some(PanelTab::Guide);
                    }
                    ui.same_line();
                    if ui.button("搜配方 / 问 AI") {
                        next_tab = Some(PanelTab::Ai);
                    }
                    ui.same_line();
                    if ui.button("AI 策略") {
                        next_tab = Some(PanelTab::Policy);
                    }
                    ui.separator();
                } else {
                    if ui.button("返回控制台") {
                        next_tab = Some(PanelTab::Console);
                    }
                    if self.panel_tab != PanelTab::Guide {
                        ui.same_line();
                        if ui.button("攻略速查##nav_g") {
                            next_tab = Some(PanelTab::Guide);
                        }
                    }
                    if self.panel_tab != PanelTab::Ai {
                        ui.same_line();
                        if ui.button("搜配方 / 问 AI##nav_a") {
                            next_tab = Some(PanelTab::Ai);
                        }
                    }
                    if self.panel_tab != PanelTab::Policy {
                        ui.same_line();
                        if ui.button("AI 策略##nav_p") {
                            next_tab = Some(PanelTab::Policy);
                        }
                    }
                    if self.panel_tab == PanelTab::Guide {
                        ui.same_line();
                        if ui.button("刷新") {
                            reload_clicked = true;
                        }
                        ui.same_line();
                        if let Some(msg) = self.guide.status_message() {
                            ui.text_colored([0.98, 0.55, 0.35, 1.0], &msg);
                        }
                    }
                    ui.separator();
                }
                if self.panel_tab == PanelTab::Guide {
                    self.draw_guide(ui);
                } else if self.panel_tab == PanelTab::Policy {
                    self.draw_policy_panel(ui);
                } else {
                ui.text_colored(th.user_text, &self.status_line);
                if self.workers_hp_cache_frame == 0
                    || self.frame_count.saturating_sub(self.workers_hp_cache_frame) >= 60
                {
                    self.workers_hp_cache = read_workers_hp_summary();
                    self.monsters_cache = read_monsters_count();
                    self.shelter_cache = read_shelter_bounds();
                    self.workers_hp_cache_frame = self.frame_count.max(1);
                }
                let mouse_str = read_world_mouse_pos()
                    .map(|(x, y)| format!("鼠标({x},{y})"))
                    .unwrap_or_else(|| "鼠标(--)".to_string());
                let mon_str = self
                    .monsters_cache
                    .map(|n| format!("生物:{n}"))
                    .unwrap_or_else(|| "生物:--".to_string());
                let day_str = read_daytime()
                    .map(|dt| format!("第{}天 {}", dt.day, if dt.state == 0 { "白天" } else { "黑夜" }))
                    .unwrap_or_else(|| "未进存档".to_string());
                let spd_str = read_game_speed()
                    .map(|s| format!("倍速:{s:.1}×"))
                    .unwrap_or_else(|| "倍速:--".to_string());
                ui.text_disabled(format!(
                    "{day_str} | {spd_str} | {mon_str} | {mouse_str} | 帧:{} | {}",
                    self.frame_count, self.hook_status
                ));
                if let Some(sb) = self.shelter_cache {
                    ui.text_disabled(format!(
                        "庇护所: {}间 | X[{:.0}..{:.0}] (宽{:.0}) | Y[{:.0}..{:.0}] (高{:.0})",
                        sb.rooms,
                        sb.min_x,
                        sb.max_x,
                        sb.max_x - sb.min_x,
                        sb.min_y,
                        sb.max_y,
                        sb.max_y - sb.min_y
                    ));
                }
                for sp in [1.0f32, 1.5, 2.0, 3.0, 4.0] {
                    if ui.button(format!("{sp}×")) {
                        let r = set_game_speed(sp);
                        self.report(r);
                    }
                    ui.same_line();
                }
                if ui.checkbox("房屋边框调试(DrawHouses)", &mut self.draw_houses) {
                    let r = set_draw_houses_debug(self.draw_houses);
                    self.report(r);
                }
                ui.text_disabled("刷怪位置:");
                ui.same_line();
                for (lbl, mode) in [
                    ("随机外围±10格", SpawnMode::RandomPerimeter),
                    ("屋顶中心", SpawnMode::Roof),
                    ("鼠标上次位置", SpawnMode::Mouse),
                ] {
                    let active = self.spawn_mode == mode;
                    let text = if active { format!("[{lbl}]") } else { lbl.to_string() };
                    if ui.button(text) {
                        self.spawn_mode = mode;
                    }
                    ui.same_line();
                }
                if self.spawn_mode == SpawnMode::Mouse {
                    if let Some((tx, ty)) = self.last_world_tile {
                        ui.text_disabled(format!("({tx},{ty})"));
                    }
                }
                ui.new_line();
                ui.text_disabled("一键刷怪测试 (点按钮同时设为 F7 直刷目标):");
                ui.same_line();
                for idx in 0..5usize {
                    let (label, mob, cnt) = Self::spawn_preset(idx);
                    let btn_txt = if self.selected_mob_idx == idx {
                        format!("[{label}]")
                    } else {
                        label.to_string()
                    };
                    if ui.button(btn_txt) {
                        self.selected_mob_idx = idx;
                        let r = spawn_monsters_near_shelter(mob, cnt, self.spawn_mode, self.last_world_tile);
                        self.report(r);
                    }
                    ui.same_line();
                }
                ui.new_line();
                ui.separator();

                // 0. Smart AI for ALL male/female dwarves + all 9 heroes
                ui.text_colored(th.user_text, "0. 全矮人/英雄智能寻敌 (男/女矮人 + 9大英雄 · Worker::GetEnemy)");
                let mut ai_on = SMART_AI_ENABLED.load(Ordering::Relaxed);
                if ui.checkbox("启用智能寻敌(分火+黏性+自适应降档)", &mut ai_on) {
                    SMART_AI_ENABLED.store(ai_on, Ordering::Relaxed);
                }
                ui.same_line();
                let mut iw = SMART_AI_IGNORE_WALLS.load(Ordering::Relaxed);
                if ui.checkbox("忽略墙体视线(360°穿墙索敌)", &mut iw) {
                    SMART_AI_IGNORE_WALLS.store(iw, Ordering::Relaxed);
                }
                ui.same_line();
                let mut ts = TASK_SHORT_EXCLUDE.load(Ordering::Relaxed);
                if ui.checkbox("任务防卡死短冷却(1.5s重试)", &mut ts) {
                    TASK_SHORT_EXCLUDE.store(ts, Ordering::Relaxed);
                }
                let mut r_val = SMART_AI_RADIUS_TILES.load(Ordering::Relaxed);
                ui.set_next_item_width(180.0);
                if ui.slider("寻敌半径(格)", 4, 40, &mut r_val) {
                    SMART_AI_RADIUS_TILES.store(r_val, Ordering::Relaxed);
                }
                ui.same_line();
                let st = read_smart_ai_stats();
                ui.text_disabled(format!(
                    "FPS:{:.0} 档:{} 扫描:{}us 怪:{} 分火:{} 锁定:{} 解锁:{}",
                    st.fps, st.tier_label, st.scan_us, st.enemies, st.assigned_targets, st.lock_count, st.exclude_shortened
                ));
                ui.separator();

                // 1. Live Experience
                ui.text_colored(th.hover_text, "1. 实时加经验 (CharLevels::AddExp)");
                for amt in [100i32, 500, 2000, 10000] {
                    if ui.button(format!("+{amt}")) {
                        let r = add_exp(amt);
                        self.report(r);
                    }
                    ui.same_line();
                }
                let _w1 = ui.push_item_width(110.0);
                ui.input_text("##exp_in", &mut self.exp_input).build();
                drop(_w1);
                ui.same_line();
                if ui.button("增加经验") {
                    let r = self
                        .exp_input
                        .trim()
                        .parse::<i32>()
                        .map_err(|_| "请输入正整数经验".to_string())
                        .and_then(add_exp);
                    self.report(r);
                }

                ui.separator();

                // 2. Live Mana
                ui.text_colored(th.hover_text, "2. 实时法力 / 回满蓝 (Game::SetMana)");
                if ui.button("补满蓝 (999)") {
                    let r = set_mana(999.0);
                    self.report(r);
                }
                ui.same_line();
                let _w2 = ui.push_item_width(110.0);
                ui.input_text("##mana_in", &mut self.mana_input).build();
                drop(_w2);
                ui.same_line();
                if ui.button("设置法力") {
                    let r = self
                        .mana_input
                        .trim()
                        .parse::<f32>()
                        .map_err(|_| "请输入有效数字".to_string())
                        .and_then(set_mana);
                    self.report(r);
                }

                ui.separator();

                // 3. Live Day / Night
                ui.text_colored(th.hover_text, "3. 昼夜切换与冻结 (DayTime)");
                if let Some(dt) = read_daytime() {
                    let phase = if dt.state == 0 { "白天" } else { "黑夜/过渡" };
                    ui.text(format!(
                        "当前：{phase}  |  {:.1}s / {:.1}s（state={}）",
                        dt.current, dt.cycle, dt.state
                    ));
                } else {
                    ui.text_disabled("请先进入存档以捕获实时 DayTime 实例");
                }
                if ui.button("切换白天") {
                    let r = set_day_or_night(false);
                    self.report(r);
                }
                ui.same_line();
                if ui.button("切换黑夜") {
                    let r = set_day_or_night(true);
                    self.report(r);
                }
                ui.same_line();
                if ui.checkbox("冻结昼夜时间", &mut self.freeze_daytime) {
                    FREEZE_DAYTIME.store(self.freeze_daytime, Ordering::Relaxed);
                    self.persist();
                    self.status_line = if self.freeze_daytime {
                        "已冻结昼夜时间流逝（已记住开关）".to_string()
                    } else {
                        "已恢复昼夜时间流逝（已记住开关）".to_string()
                    };
                }

                ui.separator();

                // 4. Portal Auto-Close Lock
                ui.text_colored(th.hover_text, "4. 魔法传送门永不自动关闭 (MPortal::Close)");
                if ui.checkbox("锁定传送门不关闭（阻止到期消失）", &mut self.lock_portals) {
                    LOCK_PORTALS.store(self.lock_portals, Ordering::Relaxed);
                    self.persist();
                    self.status_line = if self.lock_portals {
                        "已锁定魔法传送门不自动关闭（已记住开关）".to_string()
                    } else {
                        "已解除魔法传送门锁定（已记住开关）".to_string()
                    };
                }
                ui.same_line();
                ui.text_disabled(format!(
                    "已拦截自动关闭：{} 次",
                    PORTAL_BLOCK_COUNT.load(Ordering::Relaxed)
                ));

                ui.separator();

                // 5. Dwarf / Hero God Mode, One-Hit Kill & Safe Monster HP=1
                ui.text_colored(th.hover_text, "5. 矮人/英雄无敌 & 野怪压血 (实时生效)");
                if ui.checkbox("矮人/蛙仙人/美猴王无敌 (受击0伤害)", &mut self.god_mode_dwarves) {
                    GOD_MODE_DWARVES.store(self.god_mode_dwarves, Ordering::Relaxed);
                    self.persist();
                    self.status_line = if self.god_mode_dwarves {
                        "已开启矮人/全部英雄无敌锁血（已记住开关）".to_string()
                    } else {
                        "已关闭矮人/英雄无敌锁血（已记住开关）".to_string()
                    };
                }
                ui.same_line();
                ui.text_disabled(format!(
                    "已拦截：{} 次",
                    GOD_BLOCK_COUNT.load(Ordering::Relaxed)
                ));
                if ui.button("安全版：非矮人生物全压 1 血") {
                    let r = set_all_monsters_hp_one();
                    self.report(r);
                    self.workers_hp_cache_frame = 0;
                }
                ui.same_line();
                if ui.button("非矮人恢复满血") {
                    let r = restore_all_monsters_hp();
                    self.report(r);
                    self.workers_hp_cache_frame = 0;
                }
                ui.same_line();
                if ui.checkbox("全局秒杀 (慎用)", &mut self.one_hit_kill) {
                    ONE_HIT_KILL.store(self.one_hit_kill, Ordering::Relaxed);
                    self.persist();
                    self.status_line = if self.one_hit_kill {
                        "已开启全局一击秒怪（⚠ 任何>0伤害都会即死，含环境伤/飞行器直伤；召唤测试请先关闭）".to_string()
                    } else {
                        "已关闭全局一击秒怪（已记住开关）".to_string()
                    };
                }
                ui.same_line();
                ui.text_disabled(format!(
                    "秒杀：{} 次",
                    OHK_HIT_COUNT.load(Ordering::Relaxed)
                ));
                if self.one_hit_kill {
                    ui.text_colored(
                        [1.0, 0.35, 0.30, 1.0],
                        "⚠ 全局秒杀生效中：任何>0伤害都会一击致死生物（含飞行器直伤与任何环境伤害），刷怪观察/守卫调试请先关闭",
                    );
                }

                ui.separator();
                // 6. Boring Machine Zero-Consumption
                ui.text_colored(th.hover_text, "6. 挖掘机 0 耗蓝 & 无限铁轨/桥梁 (实时生效)");
                if ui.checkbox("挖掘机不耗蓝 & 铁轨/桥梁自动补满", &mut self.free_dig_machine) {
                    FREE_DIG_MACHINE.store(self.free_dig_machine, Ordering::Relaxed);
                    self.persist();
                    self.status_line = if self.free_dig_machine {
                        "已开启挖掘机 0 耗蓝 & 无限铁轨/桥梁（已记住开关）".to_string()
                    } else {
                        "已关闭挖掘机 0 耗蓝 & 无限铁轨/桥梁（已记住开关）".to_string()
                    };
                }
                ui.same_line();
                ui.text_disabled(format!(
                    "拦截耗蓝：{} 次 | 补满触发：{} 次",
                    DIG_MANA_BLOCK_COUNT.load(Ordering::Relaxed),
                    DIG_REFILL_COUNT.load(Ordering::Relaxed)
                ));
                ui.text_disabled("静态改速/容量：在 CTW-ZHRust @p9 选 items_1.xml（不是 items.xml）搜索 dig_machine_crystal；建议耗蓝写 0 而非 -1。");

                ui.separator();
                // 7. Warehouse Bulk Set to 999
                ui.text_colored(th.hover_text, "7. 仓库物品一键改数量 (实时生效，无需退存档)");
                if self.warehouse_cache_frame == 0
                    || self.frame_count.saturating_sub(self.warehouse_cache_frame) >= 60
                {
                    self.warehouse_cache = read_warehouse_summary();
                    self.warehouse_cache_frame = self.frame_count.max(1);
                }
                if let Some((total, owned)) = self.warehouse_cache {
                    ui.text(format!("当前仓库品种：总计 {total} 种  |  已有库存（>0）：{owned} 种"));
                } else {
                    ui.text_disabled("请先进入游戏存档以读取仓库列表");
                }
                let _w3 = ui.push_item_width(100.0);
                ui.input_text("##item_qty_in", &mut self.item_qty_input).build();
                drop(_w3);
                ui.same_line();
                if ui.button("已有物品全改") {
                    let r = self
                        .item_qty_input
                        .trim()
                        .parse::<i32>()
                        .map_err(|_| "请输入 0~99999 整数".to_string())
                        .and_then(|q| set_all_items_count(q, true));
                    self.report(r);
                    self.warehouse_cache_frame = 0;
                }
                ui.same_line();
                if ui.button("全部物品全改 (含未拥有)") {
                    let r = self
                        .item_qty_input
                        .trim()
                        .parse::<i32>()
                        .map_err(|_| "请输入 0~99999 整数".to_string())
                        .and_then(|q| set_all_items_count(q, false));
                    self.report(r);
                    self.warehouse_cache_frame = 0;
                }
                ui.same_line();
                if ui.button("一键全 999") {
                    self.item_qty_input = "999".to_string();
                    let r = set_all_items_count(999, false);
                    self.report(r);
                    self.warehouse_cache_frame = 0;
                }

                ui.separator();
                // 8. Live Dwarf/Hero Encrypted Stats Editor (HP / Max HP / Satiety / Damage)
                ui.text_colored(th.hover_text, "8. 实时修改全部矮人/英雄属性 (老存档直接生效)");
                if let Some((cnt, avg_cur, avg_max, avg_sat, avg_dmg)) = self.workers_hp_cache {
                    ui.text(format!(
                        "矮人/英雄：{cnt} 人  |  均血：{avg_cur:.0}/{avg_max:.0}  |  饱食：{avg_sat:.0}  |  攻击：{avg_dmg:.1}"
                    ));
                } else {
                    ui.text_disabled("请先进入游戏存档以读取矮人/英雄列表");
                }
                let _w4 = ui.push_item_width(88.0);
                ui.input_text("##hp_in", &mut self.hp_input).build();
                drop(_w4);
                ui.same_line();
                if ui.button("改血量(当前+上限)") {
                    let r = self
                        .hp_input
                        .trim()
                        .parse::<f32>()
                        .map_err(|_| "请输入 1~99999 数字".to_string())
                        .and_then(|v| set_all_workers_hp(Some(v)));
                    self.report(r);
                    self.workers_hp_cache_frame = 0;
                }
                ui.same_line();
                if ui.button("一键回满血") {
                    let r = set_all_workers_hp(None);
                    self.report(r);
                    self.workers_hp_cache_frame = 0;
                }
                for preset in [100i32, 200, 500, 999] {
                    ui.same_line();
                    if ui.button(format!("{preset}血")) {
                        self.hp_input = preset.to_string();
                        let r = set_all_workers_hp(Some(preset as f32));
                        self.report(r);
                        self.workers_hp_cache_frame = 0;
                    }
                }
                let _w5 = ui.push_item_width(88.0);
                ui.input_text("##sat_in", &mut self.satiety_input).build();
                drop(_w5);
                ui.same_line();
                if ui.button("全员改饱食") {
                    let r = self
                        .satiety_input
                        .trim()
                        .parse::<f32>()
                        .map_err(|_| "请输入 1~99999 数字".to_string())
                        .and_then(set_all_workers_satiety);
                    self.report(r);
                    self.workers_hp_cache_frame = 0;
                }
                ui.same_line();
                let _w6 = ui.push_item_width(88.0);
                ui.input_text("##dmg_in", &mut self.damage_input).build();
                drop(_w6);
                ui.same_line();
                if ui.button("全员改基础攻击") {
                    let r = self
                        .damage_input
                        .trim()
                        .parse::<f32>()
                        .map_err(|_| "请输入 0.1~99999 数字".to_string())
                        .and_then(set_all_workers_damage);
                    self.report(r);
                    self.workers_hp_cache_frame = 0;
                }

                ui.separator();
                // 9. Single-item search & give/set (supports Chinese names + live selected dialog item)
                if ui.collapsing_header("9. 单件物品精准搜索与增减 (支持中文 / 英文 ID)", imgui::TreeNodeFlags::DEFAULT_OPEN) {
                    if let Some(sel) = read_selected_dialog_item() {
                        ui.text_colored(
                            th.user_text,
                            format!("当前选中 [{}]：{} ({})  库存: {}", sel.source, sel.zh, sel.name, sel.count),
                        );
                        ui.same_line();
                        let tgt_sel = self.single_qty_input.trim().parse::<i32>().unwrap_or(100);
                        if ui.small_button(format!("设为{tgt_sel}##sel_set")) {
                            let r = set_single_item_count(sel.id, &sel.zh, tgt_sel);
                            self.report(r);
                            self.item_results_frame = 0;
                        }
                        ui.same_line();
                        if ui.small_button("设为999##sel_999") {
                            let r = set_single_item_count(sel.id, &sel.zh, 999);
                            self.report(r);
                            self.item_results_frame = 0;
                        }
                    }
                    let _ws = ui.push_item_width(220.0);
                    ui.input_text("搜物品##item_s", &mut self.item_search)
                        .hint("例: 石头 / 黏液 / wood")
                        .build();
                    drop(_ws);
                    ui.same_line();
                    ui.text("目标数:");
                    ui.same_line();
                    let _wq = ui.push_item_width(80.0);
                    ui.input_text("##single_qty", &mut self.single_qty_input).build();
                    drop(_wq);
                    ui.same_line();
                    if ui.button("刷新##item_ref") {
                        self.item_results_frame = 0;
                    }
                    if self.item_search != self.item_search_last
                        || self.item_results_frame == 0
                        || self.frame_count.saturating_sub(self.item_results_frame) >= 90
                    {
                        self.item_results = search_warehouse_items(&self.item_search, 30);
                        self.item_search_last = self.item_search.clone();
                        self.item_results_frame = self.frame_count.max(1);
                    }
                    let mut action: Option<(i32, String, i32)> = None;
                    let tgt_val = self.single_qty_input.trim().parse::<i32>().unwrap_or(100);
                    ui.child_window("single_item_list")
                        .size([0.0, 145.0])
                        .border(true)
                        .build(|| {
                            for it in &self.item_results {
                                let zh = zh_names::zh_label(&it.name);
                                ui.text(format!("[{:3}] {} ({})  库存: {}", it.id, zh, it.name, it.count));
                                ui.same_line();
                                if ui.small_button(format!("+10##a{}", it.id)) {
                                    action = Some((it.id, zh.clone(), (it.count + 10).min(99_999)));
                                }
                                ui.same_line();
                                if ui.small_button(format!("+100##b{}", it.id)) {
                                    action = Some((it.id, zh.clone(), (it.count + 100).min(99_999)));
                                }
                                ui.same_line();
                                if ui.small_button(format!("设为{tgt_val}##c{}", it.id)) {
                                    action = Some((it.id, zh, tgt_val));
                                }
                            }
                        });
                    if let Some((rid, rname, rtarget)) = action {
                        let r = set_single_item_count(rid, &rname, rtarget);
                        self.report(r);
                        self.item_results_frame = 0;
                        self.warehouse_cache_frame = 0;
                    }
                }

                ui.separator();
                if ui.collapsing_header("高级：PDB 符号扫描与 M2 核心符号导出", imgui::TreeNodeFlags::empty()) {
                    if ui.button("扫描游戏 PDB 符号 (去噪)") {
                        self.pdb_report = scan_game_symbols();
                        self.status_line = format!(
                            "扫描完成：核心 {} 条（过滤后总计 {} 条）",
                            self.pdb_report.core_matched, self.pdb_report.total_matched
                        );
                        log_line(&self.pdb_report.status);
                    }
                    ui.same_line();
                    if ui.button("导出 M2 核心符号表") {
                        if !self.pdb_report.scanned {
                            self.pdb_report = scan_game_symbols();
                        }
                        match write_m2_targets_file(&self.pdb_report) {
                            Ok(p) => {
                                self.status_line = format!(
                                    "已导出 {} 条核心符号到 {}",
                                    self.pdb_report.core_symbols.len(),
                                    p.file_name().unwrap_or_default().to_string_lossy()
                                );
                                log_line(&self.status_line);
                            }
                            Err(e) => {
                                self.status_line = format!("导出失败：{e}");
                                log_line(&self.status_line);
                            }
                        }
                    }
                    ui.checkbox("仅看核心 M2 符号", &mut self.show_core_only);
                    ui.input_text("关键词过滤", &mut self.filter_text)
                        .hint("例如: Creature / World / Healt")
                        .build();
                    let src = if self.show_core_only {
                        &self.pdb_report.core_symbols
                    } else {
                        &self.pdb_report.sample_symbols
                    };
                    let kw = self.filter_text.trim().to_ascii_lowercase();
                    let filtered: Vec<&String> = src
                        .iter()
                        .filter(|s| kw.is_empty() || s.to_ascii_lowercase().contains(&kw))
                        .collect();
                    ui.child_window("sym_list")
                        .size([0.0, 200.0])
                        .border(true)
                        .build(|| {
                            for s in filtered.iter().take(400) {
                                ui.text(*s);
                            }
                        });
                }

                ui.separator();
                if ui.button("隐藏面板 (F8)") {
                    hide_clicked = true;
                }
                }
                if let Some(t) = next_tab {
                    if t == PanelTab::Ai {
                        self.ai_win_open = true;
                    } else {
                        self.panel_tab = t;
                        if t == PanelTab::Guide {
                            self.guide.open_guide();
                        } else {
                            self.guide.back_to_console();
                        }
                    }
                }
                if reload_clicked {
                    self.guide.request_refresh();
                }
            });
        if self.guide.needs_load {
            self.guide_process_pending();
        }
        self.visible = open && !hide_clicked;
    }

    fn message_filter(&self, io: &Io) -> MessageFilter {
        if !self.visible && !self.ai_win_open {
            if io.want_capture_mouse {
                return MessageFilter::InputMouse | MessageFilter::InputRaw;
            }
            return MessageFilter::empty();
        }
        let mut f = MessageFilter::empty();
        if io.want_capture_mouse {
            f |= MessageFilter::InputMouse | MessageFilter::InputRaw;
        }
        if io.want_capture_keyboard {
            f |= MessageFilter::InputKeyboard;
        }
        f
    }
}

fn install_hook_once() {
    if HOOK_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let hraw = MODULE_RAW.load(Ordering::SeqCst);
    log_line("Installing standalone Rust D3D11 Present hook (v0.234)...");
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(800));
        let hmod = HINSTANCE(hraw as *mut c_void);
        let builder = Hudhook::builder().with::<ImguiDx11Hooks>(OverlayApp::new());
        let builder = if hraw != 0 {
            builder.with_hmodule(hmod)
        } else {
            builder
        };
        match builder.build().apply() {
            Ok(()) => log_line("Hudhook D3D11 Present hook applied successfully!"),
            Err(e) => {
                log_line(&format!("Failed to apply D3D11 hook: {e:?}"));
                HOOK_INSTALLED.store(false, Ordering::SeqCst);
            }
        }
    });
}

#[no_mangle]
pub unsafe extern "C" fn luaopen_ctw_zh_overlay(_l: *mut c_void) -> c_int {
    log_line("luaopen_ctw_zh_overlay called from game.lua.");
    install_hook_once();
    0
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(
    hmodule: HINSTANCE,
    reason: u32,
    _reserved: *mut c_void,
) -> i32 {
    if reason == DLL_PROCESS_ATTACH {
        MODULE_RAW.store(hmodule.0 as isize, Ordering::SeqCst);
        let mut pinned: windows_sys::Win32::Foundation::HMODULE = std::ptr::null_mut();
        windows_sys::Win32::System::LibraryLoader::GetModuleHandleExW(
            windows_sys::Win32::System::LibraryLoader::GET_MODULE_HANDLE_EX_FLAG_PIN
                | windows_sys::Win32::System::LibraryLoader::GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            hmodule.0 as *const u16,
            &mut pinned,
        );
        log_line("DllMain(DLL_PROCESS_ATTACH) loaded (module pinned).");
    }
    1
}
