use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::extras::{read_tech_params, save_tech_params, TechParams};
use crate::tweaker::{
    read_difficulty, read_exp, read_levels, read_skills, read_worker, read_world,
    save_difficulty, save_exp, save_levels, save_skills, save_worker, save_world,
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ModProfile {
    pub worker: HashMap<String, String>,
    pub skills: HashMap<String, String>,
    pub exp: HashMap<String, (String, String)>,
    pub levels: Vec<(u32, String, String)>,
    pub world: HashMap<String, String>,
    pub difficulty: Vec<(String, String)>,
    pub tech_params: Option<TechParams>,
    #[serde(default)]
    pub multipliers: Option<[String; 4]>,
}

impl ModProfile {
    pub fn is_empty(&self) -> bool {
        self.worker.is_empty()
            && self.skills.is_empty()
            && self.exp.is_empty()
            && self.levels.is_empty()
            && self.world.is_empty()
            && self.difficulty.is_empty()
            && self.tech_params.is_none()
            && self.multipliers.is_none()
    }

    pub fn summary(&self) -> String {
        if self.is_empty() {
            return "尚未保存自定义方案".to_string();
        }
        let mul_txt = match self.multipliers {
            Some(ref m) => format!(" · 倍率({}/{}/{}/{})", m[0], m[1], m[2], m[3]),
            None => String::new(),
        };
        format!(
            "矮人 {} 项 · 技能 {} 项 · 行为经验 {} 项 · 等级 {} 级 · 世界 {} 项 · 难度 {} 项{}{}",
            self.worker.len(),
            self.skills.len(),
            self.exp.len(),
            self.levels.len(),
            self.world.len(),
            self.difficulty.len(),
            if self.tech_params.is_some() { " · 科技参数" } else { "" },
            mul_txt
        )
    }
}

pub fn profile_path() -> Option<PathBuf> {
    let appdata = std::env::var("APPDATA").ok()?;
    Some(PathBuf::from(appdata).join("CTW-ZHRust").join("profile.json"))
}

pub fn load_profile() -> ModProfile {
    let Some(p) = profile_path() else {
        return ModProfile::default();
    };
    let Ok(txt) = fs::read_to_string(p) else {
        return ModProfile::default();
    };
    serde_json::from_str(&txt).unwrap_or_default()
}

pub fn save_profile(profile: &ModProfile) -> Result<(), String> {
    let Some(p) = profile_path() else {
        return Err("无法定位 APPDATA 目录".to_string());
    };
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
    }
    let json = serde_json::to_string_pretty(profile).map_err(|e| format!("序列化失败: {e}"))?;
    fs::write(&p, json).map_err(|e| format!("写入方案失败: {e}"))
}

pub fn capture_profile_from_game(game_dir: &Path) -> ModProfile {
    let prev = load_profile();
    ModProfile {
        worker: read_worker(game_dir),
        skills: read_skills(game_dir),
        exp: read_exp(game_dir),
        levels: read_levels(game_dir),
        world: read_world(game_dir),
        difficulty: read_difficulty(game_dir),
        tech_params: Some(read_tech_params(game_dir)),
        multipliers: prev.multipliers,
    }
}

/// Applies all non-empty sections of `profile` to `game_dir`.
/// Returns a list of applied section labels (or errors).
pub fn apply_profile_to_game(game_dir: &Path, profile: &ModProfile) -> Result<Vec<String>, String> {
    let mut done = Vec::new();
    if !profile.worker.is_empty() {
        save_worker(game_dir, &profile.worker)?;
        done.push(format!("矮人属性({}项)", profile.worker.len()));
    }
    if !profile.skills.is_empty() {
        save_skills(game_dir, &profile.skills)?;
        done.push(format!("技能倍率({}项)", profile.skills.len()));
    }
    if !profile.exp.is_empty() {
        save_exp(game_dir, &profile.exp)?;
        done.push(format!("行为经验({}项)", profile.exp.len()));
    }
    if !profile.levels.is_empty() {
        save_levels(game_dir, &profile.levels)?;
        done.push(format!("等级曲线({}级)", profile.levels.len()));
    }
    if !profile.world.is_empty() {
        save_world(game_dir, &profile.world)?;
        done.push(format!("世界参数({}项)", profile.world.len()));
    }
    if !profile.difficulty.is_empty() {
        save_difficulty(game_dir, &profile.difficulty)?;
        done.push(format!("难度表({}项)", profile.difficulty.len()));
    }
    if let Some(ref tp) = profile.tech_params {
        save_tech_params(game_dir, tp)?;
        done.push("科技加速参数".to_string());
    }
    Ok(done)
}
