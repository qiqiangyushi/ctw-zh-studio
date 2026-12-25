use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::tweaker::{
    apply_craft_speed, apply_multipliers, save_mportal_decrease_time, save_skills, save_worker,
    save_world,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WorkshopPreset {
    Current,
    Lite,
    Turbo,
}

impl WorkshopPreset {
    pub fn label_cn(self) -> &'static str {
        match self {
            Self::Current => "当前游戏改动",
            Self::Lite => "轻度增强版",
            Self::Turbo => "爽玩增强版",
        }
    }

    pub fn default_mod_name(self) -> &'static str {
        match self {
            Self::Current => "ctw_zh_tweaks",
            Self::Lite => "ctw_zh_lite",
            Self::Turbo => "ctw_zh_turbo",
        }
    }

    pub fn default_title_cn(self) -> &'static str {
        match self {
            Self::Current => "打造世界·中文注释与自定义增强包",
            Self::Lite => "打造世界·轻度平衡优化包",
            Self::Turbo => "打造世界·爽玩增强与中文注释包",
        }
    }

    pub fn default_title_en(self) -> &'static str {
        match self {
            Self::Current => "CTW-ZH QoL & Custom Tweaks Pack",
            Self::Lite => "CTW-ZH Lite QoL Pack",
            Self::Turbo => "CTW-ZH Turbo & Fast Progress Pack",
        }
    }
}

#[derive(Clone, Debug)]
pub struct WorkshopExportOptions {
    pub preset: WorkshopPreset,
    pub mod_name: String,
    pub title_cn: String,
    pub title_en: String,
    pub author: String,
    pub version: String,
}

#[derive(Clone, Debug)]
pub struct WorkshopExportResult {
    pub out_dir: PathBuf,
    pub file_count: usize,
    pub total_kb: u64,
}

pub fn sanitize_mod_name(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_').to_string();
    if trimmed.is_empty() {
        "ctw_zh_tweaks".to_string()
    } else {
        trimmed
    }
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\n' => out.push_str("&#x0A;"),
            '\r' => {}
            _ => out.push(c),
        }
    }
    out
}

fn preset_descriptions(preset: WorkshopPreset) -> (&'static str, &'static str) {
    match preset {
        WorkshopPreset::Current => (
            "《打造世界》纯数据增强与中文注释包（由 CTW-ZHRust 自动导出当前游戏改动）。\n\
             覆盖本体及已修改的 DLC 数据文件，启用前建议先确认原版文件干净。\n\n\
             开源可视化修改工具 CTW-ZHRust：https://github.com/qiqiangyushi/ctw-zh-studio",
            "Craft The World pure-data QoL & Chinese-commented tweak pack (exported from local edits via CTW-ZHRust).\n\
             Open-source companion editor CTW-ZHRust: https://github.com/qiqiangyushi/ctw-zh-studio",
        ),
        WorkshopPreset::Lite => (
            "《打造世界》轻度平衡优化包（适合保留原版挑战感）：\n\
             1. 挖矿速度 1.5 倍、方块/怪物掉落 1.5 倍、合成产出 1.5 倍。\n\
             2. 打造加速：材料 craft_time=x1，工作台效率 efficiency=4，合成基准计时 5/3。\n\
             3. 魔法与传送门：回蓝 60 秒（原版 180 秒），传送门时长 600 秒，穿过传送门不扣时间（decrease_time=0）。\n\
             4. 男/女矮人同步轻度增强：生命 20 / 饱食 20 / 容量 6 / 移速 140 / 摔落 10 / 空手攻击 1.5。\n\
             5. 技能倍率温和提升（skills.xml）。\n\
             开源自定义工具 CTW-ZHRust：https://github.com/qiqiangyushi/ctw-zh-studio",
            "Craft The World Lite QoL Pack:\n\
             1. 1.5x mining speed, block drops, creature drops, and recipe output.\n\
             2. Faster crafting: craft_time=x1, workstation efficiency=4, freetoplay timers 5/3.\n\
             3. Magic & portal QoL: ManaRestoreTime=60s, DefaultMagicPortalTime=600s, portal decrease_time=0.\n\
             4. Synced male & female dwarf (worker/worker_female) gentle boost: HP 20, satiety 20, capacity 6, speed 140, fall 10, attack 1.5.\n\
             5. Gentle skill boost (skills.xml).\n\
             Open-source editor CTW-ZHRust: https://github.com/qiqiangyushi/ctw-zh-studio",
        ),
        WorkshopPreset::Turbo => (
            "《打造世界》爽玩增强与中文注释包：\n\
             1. 挖矿速度 2 倍、方块/怪物掉落 2 倍、合成产出 2 倍（覆盖本体及全部 DLC）。\n\
             2. 工作台大幅加速：材料 craft_time=x1，工作台效率 efficiency=10，合成基准计时 1/1。\n\
             3. 魔法与传送门：回蓝 18 秒（原版 180 秒），传送门时长 900 秒，穿过传送门不扣时间（decrease_time=0）。\n\
             4. 男/女矮人同步增强：生命 50 / 饱食 50 / 容量 20 / 移速 200 / 摔落 30 / 空手攻击 30。\n\
             5. 技能倍率提升（skills.xml）及完整 XML 中文注释。\n\
             开源自定义工具 CTW-ZHRust：https://github.com/qiqiangyushi/ctw-zh-studio",
            "Craft The World Turbo & Fast Progress Pack:\n\
             1. 2x mining speed, block drops, creature drops, and recipe output across main game & DLCs.\n\
             2. Fast crafting: craft_time=x1, workstation efficiency=10, freetoplay timers 1/1.\n\
             3. Magic & portal QoL: ManaRestoreTime=18s, DefaultMagicPortalTime=900s, portal decrease_time=0.\n\
             4. Synced male & female dwarf (worker/worker_female) boost: HP 50, satiety 50, capacity 20, speed 200, fall 30, attack 30.\n\
             5. Skill multiplier boost (skills.xml) + Chinese inline XML comments.\n\
             Open-source editor CTW-ZHRust: https://github.com/qiqiangyushi/ctw-zh-studio",
        ),
    }
}

fn build_info_xml(mod_name: &str, opts: &WorkshopExportOptions) -> String {
    let (desc_cn, desc_en) = preset_descriptions(opts.preset);
    let t_cn = xml_escape(if opts.title_cn.trim().is_empty() {
        opts.preset.default_title_cn()
    } else {
        opts.title_cn.trim()
    });
    let t_en = xml_escape(if opts.title_en.trim().is_empty() {
        opts.preset.default_title_en()
    } else {
        opts.title_en.trim()
    });
    let author = xml_escape(if opts.author.trim().is_empty() {
        "YourName"
    } else {
        opts.author.trim()
    });
    let ver = xml_escape(if opts.version.trim().is_empty() {
        "1.000"
    } else {
        opts.version.trim()
    });
    let d_cn = xml_escape(desc_cn);
    let d_en = xml_escape(desc_en);
    let m_esc = xml_escape(mod_name);

    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\" ?>\n\
<root>\n\
    <mod name=\"{m_esc}\">\n\
        <id></id>\n\
        <title>\n\
            <russian></russian>\n\
            <english>{t_en}</english>\n\
            <polish></polish>\n\
            <german></german>\n\
            <french></french>\n\
            <italian></italian>\n\
            <spanish></spanish>\n\
            <japanese></japanese>\n\
            <korean></korean>\n\
            <chinese>{t_cn}</chinese>\n\
            <chinese_t></chinese_t>\n\
            <portuguese></portuguese>\n\
            <turkish></turkish>\n\
            <dutch></dutch>\n\
            <czech></czech>\n\
            <hungarian></hungarian>\n\
            <greek></greek>\n\
            <romanian></romanian>\n\
            <danish></danish>\n\
            <finnish></finnish>\n\
            <norwegian></norwegian>\n\
            <swedish></swedish>\n\
            <bulgarian></bulgarian>\n\
        </title>\n\
        <description>\n\
            <russian></russian>\n\
            <english>{d_en}</english>\n\
            <polish></polish>\n\
            <german></german>\n\
            <french></french>\n\
            <italian></italian>\n\
            <spanish></spanish>\n\
            <japanese></japanese>\n\
            <korean></korean>\n\
            <chinese>{d_cn}</chinese>\n\
            <chinese_t></chinese_t>\n\
            <portuguese></portuguese>\n\
            <turkish></turkish>\n\
            <dutch></dutch>\n\
            <czech></czech>\n\
            <hungarian></hungarian>\n\
            <greek></greek>\n\
            <romanian></romanian>\n\
            <danish></danish>\n\
            <finnish></finnish>\n\
            <norwegian></norwegian>\n\
            <swedish></swedish>\n\
            <bulgarian></bulgarian>\n\
        </description>\n\
        <author>\n\
            <russian>{author}</russian>\n\
            <english>{author}</english>\n\
            <polish></polish>\n\
            <german></german>\n\
            <french></french>\n\
            <italian></italian>\n\
            <spanish></spanish>\n\
            <japanese></japanese>\n\
            <korean></korean>\n\
            <chinese>{author}</chinese>\n\
            <chinese_t></chinese_t>\n\
            <portuguese></portuguese>\n\
            <turkish></turkish>\n\
            <dutch></dutch>\n\
            <czech></czech>\n\
            <hungarian></hungarian>\n\
            <greek></greek>\n\
            <romanian></romanian>\n\
            <danish></danish>\n\
            <finnish></finnish>\n\
            <norwegian></norwegian>\n\
            <swedish></swedish>\n\
            <bulgarian></bulgarian>\n\
        </author>\n\
        <version>{ver}</version>\n\
    </mod>\n\
</root>\n"
    )
}

fn files_differ(a: &Path, b: &Path) -> bool {
    match (fs::read(a), fs::read(b)) {
        (Ok(ba), Ok(bb)) => ba != bb,
        _ => false,
    }
}

fn copy_diff_files(src_root: &Path, out_mod_dir: &Path) -> Result<usize, String> {
    let bak_data = src_root.join("data_backup_orig");
    let cur_data = src_root.join("data");
    if !bak_data.is_dir() || !cur_data.is_dir() {
        return Err("缺少 data_backup_orig 备份目录，请先在总览页执行一次备份/注释或修改。".to_string());
    }

    let out_data = out_mod_dir.join("data");
    fs::create_dir_all(&out_data).map_err(|e| format!("创建 data 目录失败: {e}"))?;
    let mut count = 0usize;

    let rd = fs::read_dir(&bak_data).map_err(|e| format!("读取备份目录失败: {e}"))?;
    for entry in rd.flatten() {
        let fname = entry.file_name().to_string_lossy().to_string();
        let bp = entry.path();
        if !bp.is_file() {
            continue;
        }
        let is_target = fname.to_ascii_lowercase().ends_with(".xml") || fname == "char_levels.txt" || fname == "difficulty.csv";
        if !is_target {
            continue;
        }
        let cp = cur_data.join(&fname);
        if cp.is_file() && files_differ(&bp, &cp) {
            fs::copy(&cp, out_data.join(&fname))
                .map_err(|e| format!("复制 {fname} 失败: {e}"))?;
            count += 1;
        }
    }

    // Include lang/Chinese/data/skills.xml if modified
    let sk_bak = src_root
        .join("extras_backup_orig")
        .join("lang_Chinese_data")
        .join("skills.xml");
    let sk_cur = src_root
        .join("lang")
        .join("Chinese")
        .join("data")
        .join("skills.xml");
    if sk_bak.is_file() && sk_cur.is_file() && files_differ(&sk_bak, &sk_cur) {
        let out_sk_dir = out_mod_dir.join("lang").join("Chinese").join("data");
        fs::create_dir_all(&out_sk_dir).map_err(|e| format!("创建 lang 目录失败: {e}"))?;
        fs::copy(&sk_cur, out_sk_dir.join("skills.xml"))
            .map_err(|e| format!("复制 skills.xml 失败: {e}"))?;
        count += 1;
    }

    Ok(count)
}

fn dir_size_bytes(dir: &Path) -> u64 {
    let mut sum = 0u64;
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() {
                sum += e.metadata().map(|m| m.len()).unwrap_or(0);
            } else if p.is_dir() {
                sum += dir_size_bytes(&p);
            }
        }
    }
    sum
}

fn stage_preset_dir(game_dir: &Path, preset: WorkshopPreset) -> Result<PathBuf, String> {
    let bak_data = game_dir.join("data_backup_orig");
    if !bak_data.is_dir() {
        return Err("未找到 data_backup_orig 备份目录，请先在总览页执行一次「一键添加中文注释」以建立原版备份。".to_string());
    }
    let stage = std::env::temp_dir().join(format!("ctw_ws_stage_{}", std::process::id()));
    if stage.exists() {
        let _ = fs::remove_dir_all(&stage);
    }
    let st_bak = stage.join("data_backup_orig");
    let st_cur = stage.join("data");
    fs::create_dir_all(&st_bak).map_err(|e| e.to_string())?;
    fs::create_dir_all(&st_cur).map_err(|e| e.to_string())?;

    for e in fs::read_dir(&bak_data).map_err(|e| e.to_string())?.flatten() {
        let p = e.path();
        if p.is_file() {
            let name = e.file_name();
            let _ = fs::copy(&p, st_bak.join(&name));
            let _ = fs::copy(&p, st_cur.join(&name));
        }
    }

    // Copy skills.xml backup if available
    let sk_src = {
        let b = game_dir
            .join("extras_backup_orig")
            .join("lang_Chinese_data")
            .join("skills.xml");
        if b.is_file() {
            Some(b)
        } else {
            let c = game_dir
                .join("lang")
                .join("Chinese")
                .join("data")
                .join("skills.xml");
            if c.is_file() {
                Some(c)
            } else {
                None
            }
        }
    };
    if let Some(sk_p) = sk_src {
        let eb = stage.join("extras_backup_orig").join("lang_Chinese_data");
        let lc = stage.join("lang").join("Chinese").join("data");
        let _ = fs::create_dir_all(&eb);
        let _ = fs::create_dir_all(&lc);
        let _ = fs::copy(&sk_p, eb.join("skills.xml"));
        let _ = fs::copy(&sk_p, lc.join("skills.xml"));
    }

    let mut logs = Vec::new();
    match preset {
        WorkshopPreset::Current => unreachable!(),
        WorkshopPreset::Lite => {
            apply_multipliers(&stage, 1.5, 1.5, 1.5, 1.5, &mut logs)?;
            let mut w = HashMap::new();
            for (k, v) in [
                ("healt", "20"),
                ("satiety", "20"),
                ("walk_speed", "140"),
                ("climbs_speed", "80"),
                ("climbs_ladder_speed", "110"),
                ("capacity", "6"),
                ("attack", "1.5"),
                ("fall_height", "10"),
            ] {
                w.insert(k.to_string(), v.to_string());
            }
            let _ = save_worker(&stage, &w);
            let _ = apply_craft_speed(&stage, "1", "4", "5", "3");
            let _ = save_mportal_decrease_time(&stage, "0");
            let mut wd = HashMap::new();
            wd.insert("ManaRestoreTime".to_string(), "60".to_string());
            wd.insert("DefaultMagicPortalTime".to_string(), "600".to_string());
            let _ = save_world(&stage, &wd);
            if stage.join("lang/Chinese/data/skills.xml").is_file() {
                let mut sk = HashMap::new();
                for (k, v) in [
                    ("logger", "2"),
                    ("miner", "2"),
                    ("fisher", "2"),
                    ("swordsman", "2"),
                    ("archer", "2"),
                    ("cook", "3"),
                    ("smith", "3"),
                    ("carpenter", "3"),
                    ("mage", "2"),
                    ("miller", "3"),
                    ("hunter", "3"),
                    ("climber", "1"),
                    ("swimmer", "5"),
                    ("stonecutter", "2"),
                ] {
                    sk.insert(k.to_string(), v.to_string());
                }
                let _ = save_skills(&stage, &sk);
            }
        }
        WorkshopPreset::Turbo => {
            apply_multipliers(&stage, 2.0, 2.0, 2.0, 2.0, &mut logs)?;
            let mut w = HashMap::new();
            for (k, v) in [
                ("healt", "50"),
                ("satiety", "50"),
                ("walk_speed", "200"),
                ("climbs_speed", "100"),
                ("climbs_ladder_speed", "150"),
                ("capacity", "20"),
                ("attack", "30"),
                ("fall_height", "30"),
            ] {
                w.insert(k.to_string(), v.to_string());
            }
            let _ = save_worker(&stage, &w);
            let _ = apply_craft_speed(&stage, "1", "10", "1", "1");
            let _ = save_mportal_decrease_time(&stage, "0");
            let mut wd = HashMap::new();
            wd.insert("ManaRestoreTime".to_string(), "18".to_string());
            wd.insert("DefaultMagicPortalTime".to_string(), "900".to_string());
            let _ = save_world(&stage, &wd);
            if stage.join("lang/Chinese/data/skills.xml").is_file() {
                let mut sk = HashMap::new();
                for (k, v) in [
                    ("logger", "5"),
                    ("miner", "5"),
                    ("fisher", "5"),
                    ("swordsman", "5"),
                    ("archer", "5"),
                    ("cook", "5"),
                    ("smith", "5"),
                    ("carpenter", "5"),
                    ("mage", "5"),
                    ("miller", "5"),
                    ("hunter", "5"),
                    ("climber", "3"),
                    ("swimmer", "5"),
                    ("stonecutter", "5"),
                ] {
                    sk.insert(k.to_string(), v.to_string());
                }
                let _ = save_skills(&stage, &sk);
            }
        }
    }

    Ok(stage)
}

pub fn export_workshop_mod(
    game_dir: &Path,
    target_parent: &Path,
    opts: &WorkshopExportOptions,
    icon_png_bytes: Option<&[u8]>,
) -> Result<WorkshopExportResult, String> {
    let mod_name = sanitize_mod_name(&opts.mod_name);
    let out_dir = target_parent.join(&mod_name);
    if out_dir.exists() {
        fs::remove_dir_all(&out_dir).map_err(|e| format!("清理旧导出目录失败: {e}"))?;
    }
    fs::create_dir_all(&out_dir).map_err(|e| format!("创建导出目录失败: {e}"))?;

    let (file_count, cleanup_stage) = if opts.preset == WorkshopPreset::Current {
        (copy_diff_files(game_dir, &out_dir)?, None)
    } else {
        let stage = stage_preset_dir(game_dir, opts.preset)?;
        let res = copy_diff_files(&stage, &out_dir);
        match res {
            Ok(n) => (n, Some(stage)),
            Err(e) => {
                let _ = fs::remove_dir_all(&stage);
                return Err(e);
            }
        }
    };
    if let Some(st) = cleanup_stage {
        let _ = fs::remove_dir_all(st);
    }

    let info_xml = build_info_xml(&mod_name, opts);
    fs::write(out_dir.join("info.xml"), info_xml)
        .map_err(|e| format!("写入 info.xml 失败: {e}"))?;

    let (desc_cn, desc_en) = preset_descriptions(opts.preset);
    let readme = format!(
        "{}\n{}\n{}\n\n---\n{}\n{}\n\n【上传 Steam 创意工坊步骤】\n\
         1. 确保本文件夹位于 <Steam>/steamapps/common/CraftTheWorld/mods/{mod_name}/\n\
         2. 启动游戏主菜单 -> Mods -> 勾选启用测试\n\
         3. 回到 Mods 菜单选中本 Mod -> 点 Upload（上传）即可发布（<id></id> 留空自动分配）\n\
         4. 创意工坊仅发布纯数据 Mod，不含任何 .exe 或个人敏感路径。\n",
        opts.title_cn.trim(),
        "=".repeat(48),
        desc_cn,
        opts.title_en.trim(),
        desc_en
    );
    fs::write(out_dir.join("readme.txt"), readme)
        .map_err(|e| format!("写入 readme.txt 失败: {e}"))?;

    let mut total_files = file_count + 2;
    if let Some(bytes) = icon_png_bytes {
        fs::write(out_dir.join("icon.png"), bytes)
            .map_err(|e| format!("写入 icon.png 失败: {e}"))?;
        total_files += 1;
    }

    let total_kb = dir_size_bytes(&out_dir) / 1024;
    Ok(WorkshopExportResult {
        out_dir,
        file_count: total_files,
        total_kb,
    })
}
