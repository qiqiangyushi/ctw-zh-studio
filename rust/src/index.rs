use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::catalog::{load_item_catalog, ItemEntry, LocaleDicts};
use crate::drops::{scan_drop_targets, DropKind, DropTarget};
use crate::extras::{list_component_files, list_lua_scripts};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CachedItem {
    pub item_id: String,
    pub cn_name: String,
    pub desc: String,
    pub category: String,
    pub icon_path: Option<PathBuf>,
    pub order: i32,
}

impl CachedItem {
    fn from_entry(e: &ItemEntry) -> Self {
        Self {
            item_id: e.item_id.clone(),
            cn_name: e.cn_name.clone(),
            desc: e.desc.clone(),
            category: e.category.to_string(),
            icon_path: e.icon_path.clone(),
            order: e.order,
        }
    }

    fn into_entry(self) -> ItemEntry {
        let cat: &'static str = match self.category.as_str() {
            "res" => "res",
            "equip" => "equip",
            "food" => "food",
            "block" => "block",
            "furniture" => "furniture",
            _ => "res",
        };
        ItemEntry {
            item_id: self.item_id,
            cn_name: self.cn_name,
            desc: self.desc,
            category: cat,
            icon_path: self.icon_path,
            order: self.order,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GameIndex {
    pub version: u32,
    pub game_dir: String,
    pub lang_col: String,
    pub fingerprint: (u64, u64, u64), // (file_count, total_bytes, max_mtime_secs)
    pub catalog: Vec<CachedItem>,
    pub blocks_drops: Option<Vec<DropTarget>>,
    pub creatures_drops: Option<Vec<DropTarget>>,
    pub comp_files: Vec<String>,
    pub lua_files: Vec<String>,
}

const INDEX_VERSION: u32 = 2;

fn build_item_icon_map(catalog: &[ItemEntry]) -> HashMap<String, PathBuf> {
    let mut map = HashMap::with_capacity(catalog.len());
    for it in catalog {
        if let Some(ref p) = it.icon_path {
            map.insert(it.item_id.to_lowercase(), p.clone());
        }
    }
    map
}

fn fnv1a_64(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub fn index_file_path(game_dir: &Path, lang_col: &str) -> Option<PathBuf> {
    let appdata = std::env::var("APPDATA").ok()?;
    let key = format!("{}|{}", game_dir.to_string_lossy().to_lowercase(), lang_col);
    let h = fnv1a_64(&key);
    Some(
        PathBuf::from(appdata)
            .join("CTW-ZHRust")
            .join(format!("index_{h:016x}.json")),
    )
}

fn scan_dir_meta(dir: &Path, recurse: bool, acc: &mut (u64, u64, u64)) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        let Ok(meta) = ent.metadata() else {
            continue;
        };
        if meta.is_dir() {
            if recurse {
                scan_dir_meta(&p, true, acc);
            }
        } else if meta.is_file() {
            acc.0 = acc.0.wrapping_add(1);
            acc.1 = acc.1.wrapping_add(meta.len());
            if let Ok(m) = meta.modified() {
                if let Ok(d) = m.duration_since(UNIX_EPOCH) {
                    let secs = d.as_secs();
                    if secs > acc.2 {
                        acc.2 = secs;
                    }
                }
            }
        }
    }
}

/// Fast metadata-only fingerprint (~2-5ms, zero file content reads).
pub fn compute_fingerprint(game_dir: &Path) -> (u64, u64, u64) {
    let mut acc = (0u64, 0u64, 0u64);
    scan_dir_meta(&game_dir.join("data"), false, &mut acc);
    scan_dir_meta(&game_dir.join("data").join("Components"), true, &mut acc);
    scan_dir_meta(&game_dir.join("scripts"), false, &mut acc);
    scan_dir_meta(&game_dir.join("lang"), true, &mut acc);
    acc
}

pub fn load_cached_index(game_dir: &Path, lang_col: &str) -> Option<GameIndex> {
    let p = index_file_path(game_dir, lang_col)?;
    let txt = fs::read_to_string(&p).ok()?;
    let idx: GameIndex = serde_json::from_str(&txt).ok()?;
    if idx.version != INDEX_VERSION {
        return None;
    }
    let fp = compute_fingerprint(game_dir);
    if idx.fingerprint != fp {
        return None;
    }
    Some(idx)
}

pub fn save_cached_index(idx: &GameIndex) {
    let Some(p) = index_file_path(Path::new(&idx.game_dir), &idx.lang_col) else {
        return;
    };
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string(idx) {
        let _ = fs::write(&p, json);
    }
}

/// Loads catalog + file lists from disk index if valid; otherwise rebuilds and persists.
/// Returns (catalog, comp_files, lua_files, from_cache, elapsed_ms).
pub fn load_or_build_core_index(
    game_dir: &Path,
    lang_col: &str,
    force_rebuild: bool,
) -> (Vec<ItemEntry>, Vec<String>, Vec<String>, bool, u128) {
    let t0 = Instant::now();
    if !force_rebuild {
        if let Some(idx) = load_cached_index(game_dir, lang_col) {
            let catalog: Vec<ItemEntry> = idx.catalog.into_iter().map(|c| c.into_entry()).collect();
            return (catalog, idx.comp_files, idx.lua_files, true, t0.elapsed().as_millis());
        }
    }
    let fp = compute_fingerprint(game_dir);
    let dicts = LocaleDicts::load_with_col(&game_dir.join("lang"), lang_col);
    let catalog = load_item_catalog(game_dir, &dicts);
    let comp_files = list_component_files(game_dir);
    let lua_files = list_lua_scripts(game_dir);
    let idx = GameIndex {
        version: INDEX_VERSION,
        game_dir: game_dir.to_string_lossy().to_string(),
        lang_col: lang_col.to_string(),
        fingerprint: fp,
        catalog: catalog.iter().map(CachedItem::from_entry).collect(),
        blocks_drops: None,
        creatures_drops: None,
        comp_files: comp_files.clone(),
        lua_files: lua_files.clone(),
    };
    save_cached_index(&idx);
    (catalog, comp_files, lua_files, false, t0.elapsed().as_millis())
}

/// Loads drop targets from disk index if cached & valid; otherwise scans and saves into index.
/// Returns (targets, from_cache, elapsed_ms).
pub fn load_or_build_drop_index(
    game_dir: &Path,
    lang_col: &str,
    kind: DropKind,
    force_rebuild: bool,
) -> (Vec<DropTarget>, bool, u128) {
    let t0 = Instant::now();
    let mut cached = if !force_rebuild {
        load_cached_index(game_dir, lang_col)
    } else {
        None
    };

    if let Some(ref idx) = cached {
        let hit = match kind {
            DropKind::Block => idx.blocks_drops.clone(),
            DropKind::Creature => idx.creatures_drops.clone(),
        };
        if let Some(targets) = hit {
            return (targets, true, t0.elapsed().as_millis());
        }
    }

    let dicts = LocaleDicts::load_with_col(&game_dir.join("lang"), lang_col);
    let catalog_for_icons = if let Some(ref idx) = cached {
        idx.catalog
            .iter()
            .filter_map(|c| c.icon_path.clone().map(|p| (c.item_id.to_lowercase(), p)))
            .collect::<HashMap<String, PathBuf>>()
    } else {
        let cat = load_item_catalog(game_dir, &dicts);
        build_item_icon_map(&cat)
    };
    let targets = scan_drop_targets(game_dir, kind, &dicts, &catalog_for_icons);

    // Merge into existing valid index or create fresh one
    let fp = compute_fingerprint(game_dir);
    let mut idx = cached.take().unwrap_or_else(|| {
        let catalog = load_item_catalog(game_dir, &dicts);
        GameIndex {
            version: INDEX_VERSION,
            game_dir: game_dir.to_string_lossy().to_string(),
            lang_col: lang_col.to_string(),
            fingerprint: fp,
            catalog: catalog.iter().map(CachedItem::from_entry).collect(),
            blocks_drops: None,
            creatures_drops: None,
            comp_files: list_component_files(game_dir),
            lua_files: list_lua_scripts(game_dir),
        }
    });
    idx.fingerprint = fp;
    match kind {
        DropKind::Block => idx.blocks_drops = Some(targets.clone()),
        DropKind::Creature => idx.creatures_drops = Some(targets.clone()),
    }
    save_cached_index(&idx);

    (targets, false, t0.elapsed().as_millis())
}

/// Full rebuild of catalog + components + lua + both drop tables in one pass.
pub fn rebuild_full_index(
    game_dir: &Path,
    lang_col: &str,
) -> (Vec<ItemEntry>, Vec<String>, Vec<String>, Vec<DropTarget>, Vec<DropTarget>, u128) {
    let t0 = Instant::now();
    let fp = compute_fingerprint(game_dir);
    let dicts = LocaleDicts::load_with_col(&game_dir.join("lang"), lang_col);
    let catalog = load_item_catalog(game_dir, &dicts);
    let item_icons = build_item_icon_map(&catalog);
    let comp_files = list_component_files(game_dir);
    let lua_files = list_lua_scripts(game_dir);
    let blocks = scan_drop_targets(game_dir, DropKind::Block, &dicts, &item_icons);
    let creatures = scan_drop_targets(game_dir, DropKind::Creature, &dicts, &item_icons);
    let idx = GameIndex {
        version: INDEX_VERSION,
        game_dir: game_dir.to_string_lossy().to_string(),
        lang_col: lang_col.to_string(),
        fingerprint: fp,
        catalog: catalog.iter().map(CachedItem::from_entry).collect(),
        blocks_drops: Some(blocks.clone()),
        creatures_drops: Some(creatures.clone()),
        comp_files: comp_files.clone(),
        lua_files: lua_files.clone(),
    };
    save_cached_index(&idx);
    (catalog, comp_files, lua_files, blocks, creatures, t0.elapsed().as_millis())
}
