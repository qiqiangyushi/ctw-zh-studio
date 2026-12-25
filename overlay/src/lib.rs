mod pdb;

use std::ffi::{c_int, c_void};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;

use hudhook::hooks::dx11::ImguiDx11Hooks;
use hudhook::imgui::{
    self, Condition, Context, FontConfig, FontGlyphRanges, FontSource, Io, Ui,
};
use hudhook::windows::Win32::Foundation::HINSTANCE;
use hudhook::windows::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use hudhook::{Hudhook, ImguiRenderLoop, MessageFilter, RenderContext};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_F8};

use crate::pdb::{check_pdb_files, scan_game_symbols, PdbScanReport};

static MODULE_RAW: AtomicIsize = AtomicIsize::new(0);
static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
static LOG_LOCK: Mutex<()> = Mutex::new(());

fn log_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("ctw_zh_overlay.log")))
        .unwrap_or_else(|| PathBuf::from("ctw_zh_overlay.log"))
}

fn log_line(msg: &str) {
    let _g = LOG_LOCK.lock();
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path())
    {
        let _ = writeln!(f, "[ctw_zh_overlay] {msg}");
    }
}

struct OverlayApp {
    visible: bool,
    f8_was_down: bool,
    frame_count: u64,
    pdb_report: PdbScanReport,
    status_line: String,
}

impl OverlayApp {
    fn new() -> Self {
        let (main_pdb, eng_pdb) = check_pdb_files();
        Self {
            visible: true, // Show once on initial attach so user confirms it's alive
            f8_was_down: false,
            frame_count: 0,
            pdb_report: PdbScanReport {
                scanned: false,
                main_pdb_exists: main_pdb,
                engine_pdb_exists: eng_pdb,
                total_matched: 0,
                sample_symbols: Vec::new(),
                status: "尚未扫描（点击下方按钮用 dbghelp 探测符号）".to_string(),
            },
            status_line: "M1 叠层就绪 · 按 F8 显示/隐藏".to_string(),
        }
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
                    size_pixels: 16.0,
                    config: Some(FontConfig {
                        glyph_ranges: FontGlyphRanges::chinese_simplified_common(),
                        ..FontConfig::default()
                    }),
                }]);
                log_line(&format!("Loaded system Chinese font: {path}"));
                return;
            }
        }
        log_line("Warning: no Chinese system font found, falling back to default ImGui font.");
    }

    fn apply_warm_dark_style(ctx: &mut Context) {
        let style = ctx.style_mut();
        style.window_rounding = 8.0;
        style.frame_rounding = 5.0;
        style.grab_rounding = 4.0;
        style.window_padding = [12.0, 10.0];
        style.item_spacing = [8.0, 6.0];
        style[imgui::StyleColor::WindowBg] = [0.10, 0.10, 0.12, 0.94];
        style[imgui::StyleColor::TitleBg] = [0.16, 0.12, 0.08, 1.0];
        style[imgui::StyleColor::TitleBgActive] = [0.72, 0.34, 0.06, 1.0];
        style[imgui::StyleColor::Button] = [0.24, 0.18, 0.12, 1.0];
        style[imgui::StyleColor::ButtonHovered] = [0.82, 0.40, 0.08, 1.0];
        style[imgui::StyleColor::ButtonActive] = [0.92, 0.48, 0.10, 1.0];
        style[imgui::StyleColor::FrameBg] = [0.16, 0.16, 0.19, 1.0];
        style[imgui::StyleColor::Border] = [0.42, 0.28, 0.14, 0.85];
    }

    fn poll_hotkey(&mut self) {
        let down = unsafe { (GetAsyncKeyState(VK_F8 as i32) as u16 & 0x8000) != 0 };
        if down && !self.f8_was_down {
            self.visible = !self.visible;
        }
        self.f8_was_down = down;
    }
}

impl ImguiRenderLoop for OverlayApp {
    fn initialize<'a>(
        &'a mut self,
        ctx: &mut Context,
        _render_context: &'a mut dyn RenderContext,
    ) {
        Self::load_chinese_font(ctx);
        Self::apply_warm_dark_style(ctx);
        log_line("D3D11 ImGui overlay initialized.");
    }

    fn render(&mut self, ui: &mut Ui) {
        self.frame_count = self.frame_count.saturating_add(1);
        self.poll_hotkey();

        if !self.visible {
            return;
        }

        let mut open = self.visible;
        ui.window("CTW-ZH 游戏内实时控制台 v0.1.0 (M1)")
            .opened(&mut open)
            .position([40.0, 40.0], Condition::FirstUseEver)
            .size([460.0, 380.0], Condition::FirstUseEver)
            .build(|| {
                ui.text_colored([0.98, 0.72, 0.30, 1.0], &self.status_line);
                ui.separator();

                ui.text(format!(
                    "架构：x86 32位  |  D3D11 渲染帧数：{}",
                    self.frame_count
                ));
                ui.text(format!(
                    "PDB 检测：CraftWorld_steam.pdb={}  Engine2.pdb={}",
                    if self.pdb_report.main_pdb_exists { "有" } else { "无" },
                    if self.pdb_report.engine_pdb_exists { "有" } else { "无" }
                ));
                ui.text("热键：按 F8 随时显示 / 隐藏此面板");
                ui.separator();

                if ui.button("扫描游戏 PDB 符号 (dbghelp)") {
                    self.pdb_report = scan_game_symbols();
                    self.status_line = format!("PDB 命中 {} 条候选符号", self.pdb_report.total_matched);
                    log_line(&self.pdb_report.status);
                }
                ui.same_line();
                if ui.button("隐藏面板 (F8)") {
                    self.visible = false;
                }

                ui.separator();
                ui.text_wrapped(&self.pdb_report.status);
                if !self.pdb_report.sample_symbols.is_empty() {
                    ui.text(format!(
                        "预览前 {} 条（完整清单已存至 ctw_zh_overlay_symbols.txt）：",
                        self.pdb_report.sample_symbols.len().min(20)
                    ));
                    ui.child_window("sym_list")
                        .size([0.0, 150.0])
                        .border(true)
                        .build(|| {
                            for s in self.pdb_report.sample_symbols.iter().take(20) {
                                ui.text(s);
                            }
                        });
                }

                ui.separator();
                ui.text_colored(
                    [0.65, 0.75, 0.85, 1.0],
                    "下一步 (M2)：基于以上符号地址接入实时修改矮人 / 蛙仙人等英雄血量与属性。",
                );
            });
        self.visible = open;
    }

    fn message_filter(&self, _io: &Io) -> MessageFilter {
        MessageFilter::empty()
    }
}

fn install_hook_once() {
    if HOOK_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let hraw = MODULE_RAW.load(Ordering::SeqCst);
    log_line("Installing standalone Rust D3D11 Present hook (M1)...");
    std::thread::spawn(move || {
        // Brief delay so game swapchain finishes creating before hooking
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

/// Official Craft The World Lua entry point loaded via `package.loadlib(...)`.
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
        log_line("DllMain(DLL_PROCESS_ATTACH) loaded.");
    }
    1
}
