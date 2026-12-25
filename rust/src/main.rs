#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod annotator;
mod catalog;
mod drops;
mod extras;
mod help;
mod i18n;
mod index;
mod items_mod;
mod profile;
mod save_ed;
mod scanner;
mod tweaker;
mod ui;
mod ui_extra;
mod updater;

use std::fs;
use std::path::PathBuf;

use eframe::egui;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum ThemeMode {
    Light,
    Dark,
    System,
}

impl Default for ThemeMode {
    fn default() -> Self {
        Self::System
    }
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub is_dark: bool,
    pub bg: egui::Color32,
    pub sidebar: egui::Color32,
    pub card: egui::Color32,
    pub border: egui::Color32,
    pub ink: egui::Color32,
    pub muted: egui::Color32,
    pub amber: egui::Color32,
    pub amber_soft: egui::Color32,
    pub amber_text: egui::Color32,
    pub pill_bg: egui::Color32,
    pub pill_fg: egui::Color32,
    pub slot_panel: egui::Color32,
    pub slot_bg: egui::Color32,
    pub slot_border: egui::Color32,
    pub slot_sel: egui::Color32,
    pub slot_mod: egui::Color32,
    pub center_card: egui::Color32,
}

impl Palette {
    pub fn light() -> Self {
        Self {
            is_dark: false,
            bg: egui::Color32::from_rgb(0xFF, 0xF7, 0xF0),
            sidebar: egui::Color32::WHITE,
            card: egui::Color32::WHITE,
            border: egui::Color32::from_rgb(0xF0, 0xE0, 0xD0),
            ink: egui::Color32::from_rgb(0x3D, 0x2C, 0x1E),
            muted: egui::Color32::from_rgb(0x9C, 0x86, 0x73),
            amber: egui::Color32::from_rgb(0xF9, 0x73, 0x16),
            amber_soft: egui::Color32::from_rgb(0xFF, 0xED, 0xD5),
            amber_text: egui::Color32::from_rgb(0x9A, 0x34, 0x12),
            pill_bg: egui::Color32::from_rgb(0xF5, 0xEE, 0xE6),
            pill_fg: egui::Color32::from_rgb(0x4B, 0x3C, 0x30),
            slot_panel: egui::Color32::from_rgb(0x23, 0x27, 0x2F),
            slot_bg: egui::Color32::from_rgb(0x2F, 0x35, 0x40),
            slot_border: egui::Color32::from_rgb(0x4B, 0x52, 0x60),
            slot_sel: egui::Color32::from_rgb(0x3B, 0x4E, 0x6B),
            slot_mod: egui::Color32::from_rgb(0x52, 0x3D, 0x26),
            center_card: egui::Color32::from_rgb(0x2B, 0x31, 0x3B),
        }
    }

    pub fn dark() -> Self {
        Self {
            is_dark: true,
            bg: egui::Color32::from_rgb(0x18, 0x18, 0x1B),
            sidebar: egui::Color32::from_rgb(0x20, 0x20, 0x25),
            card: egui::Color32::from_rgb(0x24, 0x24, 0x2A),
            border: egui::Color32::from_rgb(0x35, 0x35, 0x40),
            ink: egui::Color32::from_rgb(0xF5, 0xF3, 0xF0),
            muted: egui::Color32::from_rgb(0xB5, 0xAE, 0xA6),
            amber: egui::Color32::from_rgb(0xF9, 0x73, 0x16),
            amber_soft: egui::Color32::from_rgb(0x43, 0x2A, 0x18),
            amber_text: egui::Color32::from_rgb(0xFD, 0xBA, 0x74),
            pill_bg: egui::Color32::from_rgb(0x2F, 0x2F, 0x37),
            pill_fg: egui::Color32::from_rgb(0xE5, 0xE1, 0xDC),
            slot_panel: egui::Color32::from_rgb(0x14, 0x16, 0x1B),
            slot_bg: egui::Color32::from_rgb(0x25, 0x29, 0x32),
            slot_border: egui::Color32::from_rgb(0x3D, 0x44, 0x52),
            slot_sel: egui::Color32::from_rgb(0x33, 0x47, 0x66),
            slot_mod: egui::Color32::from_rgb(0x4A, 0x35, 0x1E),
            center_card: egui::Color32::from_rgb(0x1E, 0x22, 0x2A),
        }
    }
}

#[cfg(windows)]
pub fn system_prefers_dark() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let path = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    if let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(path) {
        if let Ok(v) = key.get_value::<u32, _>("AppsUseLightTheme") {
            return v == 0;
        }
    }
    false
}

#[cfg(not(windows))]
pub fn system_prefers_dark() -> bool {
    false
}

pub fn resolve_palette(mode: ThemeMode) -> Palette {
    match mode {
        ThemeMode::Light => Palette::light(),
        ThemeMode::Dark => Palette::dark(),
        ThemeMode::System => {
            if system_prefers_dark() {
                Palette::dark()
            } else {
                Palette::light()
            }
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub theme_mode: ThemeMode,
    #[serde(default)]
    pub lang: i18n::Lang,
    #[serde(default = "default_true")]
    pub auto_check_update: bool,
    #[serde(default)]
    pub mirror_idx: usize,
    #[serde(default)]
    pub known_game_dirs: Vec<String>,
    #[serde(default)]
    pub last_game_dir: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::System,
            lang: i18n::Lang::ZhCn,
            auto_check_update: true,
            mirror_idx: 1, // Cloudflare v4 recommended mirror
            known_game_dirs: Vec::new(),
            last_game_dir: None,
        }
    }
}

fn config_path() -> Option<PathBuf> {
    let appdata = std::env::var("APPDATA").ok()?;
    Some(PathBuf::from(appdata).join("CTW-ZHRust").join("config.json"))
}

pub fn load_config() -> AppConfig {
    if let Some(p) = config_path() {
        if let Ok(txt) = fs::read_to_string(&p) {
            if let Ok(cfg) = serde_json::from_str::<AppConfig>(&txt) {
                return cfg;
            }
        }
    }
    AppConfig::default()
}

pub fn save_config(cfg: &AppConfig) {
    if let Some(p) = config_path() {
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(cfg) {
            let _ = fs::write(&p, json);
        }
    }
}

/// Dynamically load the user's own system-installed Chinese font (zero bundled font bloat!).
fn setup_system_cjk_font(ctx: &egui::Context) {
    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        let win_dir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
        let fonts = PathBuf::from(win_dir).join("Fonts");
        for name in [
            "msyh.ttc",
            "msyh.ttf",
            "Deng.ttf",
            "simhei.ttf",
            "simsun.ttc",
            "NotoSansSC-Regular.ttf",
        ] {
            candidates.push(fonts.join(name));
        }
    }
    #[cfg(target_os = "macos")]
    {
        for p in [
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/STHeiti Light.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
        ] {
            candidates.push(PathBuf::from(p));
        }
    }
    #[cfg(target_os = "linux")]
    {
        for p in [
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
        ] {
            candidates.push(PathBuf::from(p));
        }
    }

    let mut font_defs = egui::FontDefinitions::default();
    for path in candidates {
        if path.is_file() {
            if let Ok(bytes) = fs::read(&path) {
                font_defs
                    .font_data
                    .insert("sys_cjk".to_string(), egui::FontData::from_owned(bytes));
                font_defs
                    .families
                    .entry(egui::FontFamily::Proportional)
                    .or_default()
                    .insert(0, "sys_cjk".to_string());
                font_defs
                    .families
                    .entry(egui::FontFamily::Monospace)
                    .or_default()
                    .push("sys_cjk".to_string());
                break;
            }
        }
    }
    ctx.set_fonts(font_defs);
}

pub fn apply_palette(ctx: &egui::Context, p: Palette) {
    let mut visuals = if p.is_dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let amber_mid = egui::Color32::from_rgb(0xFB, 0x92, 0x3C);

    visuals.dark_mode = p.is_dark;
    visuals.panel_fill = p.bg;
    visuals.window_fill = p.card;
    visuals.extreme_bg_color = if p.is_dark {
        egui::Color32::from_rgb(0x14, 0x14, 0x19)
    } else {
        egui::Color32::from_rgb(0xFF, 0xFC, 0xF8)
    };
    visuals.faint_bg_color = p.card;
    visuals.override_text_color = Some(p.ink);
    visuals.selection.bg_fill = p.amber_soft;
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, p.amber);

    visuals.widgets.noninteractive.bg_fill = p.card;
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, p.border);
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, p.ink);
    visuals.widgets.noninteractive.rounding = egui::Rounding::same(8.0);

    visuals.widgets.inactive.bg_fill = p.pill_bg;
    visuals.widgets.inactive.weak_bg_fill = p.pill_bg;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, p.border);
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, p.ink);
    visuals.widgets.inactive.rounding = egui::Rounding::same(8.0);

    visuals.widgets.hovered.bg_fill = p.amber_soft;
    visuals.widgets.hovered.weak_bg_fill = p.amber_soft;
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, amber_mid);
    visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, p.ink);
    visuals.widgets.hovered.rounding = egui::Rounding::same(8.0);

    visuals.widgets.active.bg_fill = p.amber_soft;
    visuals.widgets.active.weak_bg_fill = p.amber_soft;
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, p.amber);
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, p.ink);
    visuals.widgets.active.rounding = egui::Rounding::same(8.0);

    visuals.widgets.open.bg_fill = p.card;
    visuals.widgets.open.bg_stroke = egui::Stroke::new(1.0_f32, p.amber);
    visuals.widgets.open.fg_stroke = egui::Stroke::new(1.0_f32, p.ink);
    visuals.widgets.open.rounding = egui::Rounding::same(8.0);

    ctx.set_theme(if p.is_dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
    });
}

#[cfg(windows)]
pub fn apply_windows_titlebar(frame: &eframe::Frame, is_dark: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: isize,
            dw_attribute: u32,
            pv_attribute: *const c_void,
            cb_attribute: u32,
        ) -> i32;
    }

    const DWMWA_USE_IMMERSIVE_DARK_MODE_OLD: u32 = 19;
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_CAPTION_COLOR: u32 = 35;
    const DWMWA_TEXT_COLOR: u32 = 36;

    if let Ok(handle) = frame.window_handle() {
        if let RawWindowHandle::Win32(win32) = handle.as_raw() {
            let hwnd = win32.hwnd.get();
            let dark_val: i32 = if is_dark { 1 } else { 0 };
            // COLORREF is 0x00BBGGRR
            let caption_color: u32 = if is_dark {
                0x0025_2020 // matches Palette::dark().sidebar (#202025)
            } else {
                0x00F0_F7FF // matches Palette::light().bg (#FFF7F0)
            };
            let text_color: u32 = if is_dark {
                0x00F0_F3F5 // matches Palette::dark().ink (#F5F3F0)
            } else {
                0x001E_2C3D // matches Palette::light().ink (#3D2C1E)
            };
            unsafe {
                let hr = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    &dark_val as *const i32 as *const c_void,
                    std::mem::size_of::<i32>() as u32,
                );
                if hr != 0 {
                    let _ = DwmSetWindowAttribute(
                        hwnd,
                        DWMWA_USE_IMMERSIVE_DARK_MODE_OLD,
                        &dark_val as *const i32 as *const c_void,
                        std::mem::size_of::<i32>() as u32,
                    );
                }
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_CAPTION_COLOR,
                    &caption_color as *const u32 as *const c_void,
                    std::mem::size_of::<u32>() as u32,
                );
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_TEXT_COLOR,
                    &text_color as *const u32 as *const c_void,
                    std::mem::size_of::<u32>() as u32,
                );
            }
        }
    }
}

#[cfg(not(windows))]
pub fn apply_windows_titlebar(_frame: &eframe::Frame, _is_dark: bool) {}

fn load_app_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../assets/icon.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn main() -> eframe::Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("CTW-ZHRust · v2.5.9")
        .with_inner_size([1200.0, 760.0])
        .with_min_inner_size([960.0, 620.0]);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "CTW-ZHRust",
        options,
        Box::new(|cc| {
            let cfg = load_config();
            setup_system_cjk_font(&cc.egui_ctx);
            apply_palette(&cc.egui_ctx, resolve_palette(cfg.theme_mode));
            Ok(Box::new(ui::CtwApp::new(cfg)))
        }),
    )
}
