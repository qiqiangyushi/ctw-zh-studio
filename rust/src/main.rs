#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod annotator;
mod catalog;
mod save_ed;
mod scanner;
mod tweaker;
mod ui;

use std::fs;
use std::path::PathBuf;

use eframe::egui;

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

/// Apply our original warm-cream + amber-pill modern desktop palette.
fn setup_warm_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::light();
    let cream_bg = egui::Color32::from_rgb(0xFF, 0xF7, 0xF0);
    let card_bg = egui::Color32::from_rgb(0xFF, 0xFF, 0xFF);
    let border = egui::Color32::from_rgb(0xF0, 0xE0, 0xD0);
    let amber_soft = egui::Color32::from_rgb(0xFF, 0xED, 0xD5);
    let amber_mid = egui::Color32::from_rgb(0xFB, 0x92, 0x3C);
    let amber_deep = egui::Color32::from_rgb(0xEA, 0x58, 0x0C);
    let ink = egui::Color32::from_rgb(0x3D, 0x2C, 0x1E);

    visuals.panel_fill = cream_bg;
    visuals.window_fill = card_bg;
    visuals.override_text_color = Some(ink);
    visuals.selection.bg_fill = amber_soft;
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, amber_deep);

    visuals.widgets.noninteractive.bg_fill = card_bg;
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, border);
    visuals.widgets.noninteractive.rounding = egui::Rounding::same(8.0);

    visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(0xFF, 0xFC, 0xF8);
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, border);
    visuals.widgets.inactive.rounding = egui::Rounding::same(8.0);

    visuals.widgets.hovered.bg_fill = amber_soft;
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, amber_mid);
    visuals.widgets.hovered.rounding = egui::Rounding::same(8.0);

    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(0xFD, 0xBA, 0x74);
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, amber_deep);
    visuals.widgets.active.rounding = egui::Rounding::same(8.0);

    let mut style = (*ctx.style()).clone();
    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    ctx.set_style(style);
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("CTW-ZHRust · 《打造世界》中文注释与可视化修改器 v2.0.0")
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([960.0, 620.0]),
        ..Default::default()
    };

    eframe::run_native(
        "CTW-ZHRust",
        options,
        Box::new(|cc| {
            setup_system_cjk_font(&cc.egui_ctx);
            setup_warm_theme(&cc.egui_ctx);
            Ok(Box::new(ui::CtwApp::new()))
        }),
    )
}
