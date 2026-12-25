use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::catalog::LocaleDicts;
use crate::scanner::ensure_backups;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum DropKind {
    Block,
    Creature,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DropItem {
    pub item: String,
    pub count: u32,
    pub prob: u32, // 1..=100
}

impl DropItem {
    pub fn format_token(&self) -> String {
        let c = self.count.max(1);
        let p = self.prob.clamp(1, 100);
        if p == 100 {
            if c == 1 {
                self.item.clone()
            } else {
                format!("{}-{c}", self.item)
            }
        } else {
            format!("{}-{c}-{p}", self.item)
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DropTarget {
    pub file_name: String,
    pub kind: DropKind,
    pub name: String,
    pub display_name: String,
    pub icon_path: Option<PathBuf>,
    pub extract: String,
    pub items: Vec<DropItem>,
    #[serde(default)]
    pub parent_name: String,
    #[serde(default)]
    pub is_subpart: bool,
}

fn read_utf8(path: &Path) -> Result<String, String> {
    let raw = fs::read(path).map_err(|e| format!("读取失败 {}: {e}", path.display()))?;
    let s = if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        &raw[3..]
    } else {
        &raw
    };
    Ok(String::from_utf8_lossy(s).to_string())
}

fn write_utf8_norm(path: &Path, text: &str) -> Result<(), String> {
    let hdr_re = Regex::new(r#"(?i)(<\?xml[^>]*?encoding=["'])windows-1251(["'])"#).unwrap();
    let out = hdr_re.replace(text, "${1}utf-8${2}");
    fs::write(path, out.as_bytes()).map_err(|e| format!("写入失败 {}: {e}", path.display()))
}

/// Returns byte ranges of XML comments `<!-- ... -->`.
fn comment_ranges(s: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        if &bytes[i..i + 4] == b"<!--" {
            let start = i;
            if let Some(rel) = s[i + 4..].find("-->") {
                let end = i + 4 + rel + 3;
                ranges.push((start, end));
                i = end;
            } else {
                ranges.push((start, bytes.len()));
                break;
            }
        } else {
            i += 1;
        }
    }
    ranges
}

fn in_comment(pos: usize, ranges: &[(usize, usize)]) -> bool {
    ranges.iter().any(|&(a, b)| pos >= a && pos < b)
}

pub fn parse_drop_list(raw: &str) -> Vec<DropItem> {
    let mut out = Vec::new();
    for tok in raw.split(',') {
        let t = tok.trim();
        if t.is_empty() {
            continue;
        }
        let parts: Vec<&str> = t.split('-').collect();
        match parts.as_slice() {
            [item] => out.push(DropItem {
                item: item.trim().to_string(),
                count: 1,
                prob: 100,
            }),
            [item, cnt] => {
                let count = cnt.trim().parse::<u32>().unwrap_or(1).max(1);
                out.push(DropItem {
                    item: item.trim().to_string(),
                    count,
                    prob: 100,
                });
            }
            [item, cnt, prb] => {
                let count = cnt.trim().parse::<u32>().unwrap_or(1).max(1);
                let prob = prb.trim().parse::<u32>().unwrap_or(100).clamp(1, 100);
                out.push(DropItem {
                    item: item.trim().to_string(),
                    count,
                    prob,
                });
            }
            _ => {
                let n = parts.len();
                if n >= 3 {
                    if let (Ok(c), Ok(p)) = (
                        parts[n - 2].trim().parse::<u32>(),
                        parts[n - 1].trim().parse::<u32>(),
                    ) {
                        out.push(DropItem {
                            item: parts[..n - 2].join("-").trim().to_string(),
                            count: c.max(1),
                            prob: p.clamp(1, 100),
                        });
                        continue;
                    }
                }
                if n >= 2 {
                    if let Ok(c) = parts[n - 1].trim().parse::<u32>() {
                        out.push(DropItem {
                            item: parts[..n - 1].join("-").trim().to_string(),
                            count: c.max(1),
                            prob: 100,
                        });
                        continue;
                    }
                }
                out.push(DropItem {
                    item: t.to_string(),
                    count: 1,
                    prob: 100,
                });
            }
        }
    }
    out
}

pub fn format_drop_list(items: &[DropItem]) -> String {
    items
        .iter()
        .filter(|x| !x.item.trim().is_empty())
        .map(|x| x.format_token())
        .collect::<Vec<_>>()
        .join(",")
}

fn find_prefix_png(game_dir: &Path, rel: &str) -> Option<PathBuf> {
    let p = game_dir.join(rel);
    if p.is_file() {
        return Some(p);
    }
    if p.is_dir() {
        if let Ok(rd) = fs::read_dir(&p) {
            let mut pngs: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|f| f.is_file() && f.extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("png")).unwrap_or(false))
                .collect();
            pngs.sort();
            if let Some(first) = pngs.into_iter().next() {
                return Some(first);
            }
        }
    }
    let low = rel.to_lowercase();
    if !low.ends_with(".png") {
        for suffix in [".png", "_01.png", "_1.png", "1.png", "01.png", "_00.png", "_0.png"] {
            let cand = game_dir.join(format!("{rel}{suffix}"));
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    // Prefix scan inside parent directory (handles `plants_`, `predator_`, `web_`, etc.)
    if let (Some(parent), Some(stem_os)) = (p.parent(), p.file_name()) {
        let stem = stem_os.to_string_lossy().to_lowercase();
        let stem = stem.strip_suffix(".png").unwrap_or(&stem);
        if parent.is_dir() && !stem.is_empty() {
            if let Ok(rd) = fs::read_dir(parent) {
                let mut hits: Vec<PathBuf> = rd
                    .flatten()
                    .map(|e| e.path())
                    .filter(|f| {
                        f.is_file()
                            && f.extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("png")).unwrap_or(false)
                            && f.file_name()
                                .and_then(|s| s.to_str())
                                .map(|n| n.to_lowercase().starts_with(stem))
                                .unwrap_or(false)
                    })
                    .collect();
                hits.sort();
                if let Some(first) = hits.into_iter().next() {
                    return Some(first);
                }
            }
        }
    }
    None
}

fn resolve_gfx_icon(game_dir: &Path, raw: &str) -> Option<PathBuf> {
    if raw.trim().is_empty() {
        return None;
    }
    // Strip leading `__` typo (e.g. `__gfx\level_tiles\tile\seawater\seawater_up`)
    let cleaned = raw.trim().trim_start_matches('_').replace('\\', "/");
    let decoded = cleaned.replace("&apos;", "'");
    if let Some(p) = find_prefix_png(game_dir, &decoded) {
        return Some(p);
    }
    if decoded != cleaned {
        if let Some(p) = find_prefix_png(game_dir, &cleaned) {
            return Some(p);
        }
    }
    // Handle `New_Years_shelf.png` -> `New_Year's_shelf.png`
    if decoded.contains("Years_") {
        let alt = decoded.replace("Years_", "Year's_");
        if let Some(p) = find_prefix_png(game_dir, &alt) {
            return Some(p);
        }
    }
    None
}

fn part_cn(name: &str) -> Option<&'static str> {
    match name {
        "top" => Some("顶部"),
        "trunk" => Some("树干/柱身"),
        "bottom" => Some("底部"),
        "middle_left" => Some("中左段"),
        "middle_right" => Some("中右段"),
        "pillar" => Some("柱身"),
        "roots" => Some("根部"),
        _ => None,
    }
}

/// Manual verified fallbacks for legacy/Spine-only blocks in Steam CraftTheWorld.
fn manual_block_icon_fallback(
    game_dir: &Path,
    name: &str,
    item_icons: &HashMap<String, PathBuf>,
) -> Option<PathBuf> {
    let low = name.to_lowercase();
    let direct_gfx = match low.as_str() {
        "fern" => Some("gfx/Spine/environment/fern1.png"),
        "new_years_shelf" => Some("gfx/Common2425/blocks/New_Year's_shelf.png"),
        "sea_up" => Some("gfx/level_tiles/tile/seawater/seawater_up.png"),
        _ => None,
    };
    if let Some(rel) = direct_gfx {
        if let Some(p) = find_prefix_png(game_dir, rel) {
            return Some(p);
        }
    }
    let item_key = match low.as_str() {
        "bush_fantasy" | "bush_jungle" | "bush_snow" => Some("berries"),
        "cactus" => Some("wood"),
        "pyramid_treasury" => Some("gold_ingot"),
        "truemp_warehouse" => Some("warehouse"),
        "hand_flare" => Some("hand_flare"),
        _ => None,
    };
    if let Some(k) = item_key {
        if let Some(p) = item_icons.get(k) {
            return Some(p.clone());
        }
    }
    None
}

fn list_target_xmls(game_dir: &Path, prefix: &str) -> Vec<String> {
    let data_dir = game_dir.join("data");
    let Ok(rd) = fs::read_dir(&data_dir) else {
        return Vec::new();
    };
    let mut files: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| {
            let low = name.to_lowercase();
            low == format!("{prefix}.xml")
                || (low.starts_with(&format!("{prefix}_")) && low.ends_with(".xml"))
        })
        .collect();
    files.sort_by(|a, b| {
        let base_a = a.to_lowercase() == format!("{prefix}.xml");
        let base_b = b.to_lowercase() == format!("{prefix}.xml");
        match (base_a, base_b) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.cmp(b),
        }
    });
    files
}

fn attr_val(re: &Regex, text: &str) -> String {
    re.captures(text)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .unwrap_or_default()
}

fn load_beastiary_icons(game_dir: &Path) -> HashMap<String, PathBuf> {
    let mut map = HashMap::new();
    let p = game_dir.join("data").join("beastiary.xml");
    let Ok(txt) = read_utf8(&p) else {
        return map;
    };
    let cmts = comment_ranges(&txt);
    let re_tag = Regex::new(r#"(?s)<beast\s+[^>]*?/>"#).unwrap();
    let re_c = Regex::new(r#"creature="([^"]+)""#).unwrap();
    let re_a = Regex::new(r#"aliases="([^"]+)""#).unwrap();
    let re_f = Regex::new(r#"file="([^"]+)""#).unwrap();
    for m in re_tag.find_iter(&txt) {
        if in_comment(m.start(), &cmts) {
            continue;
        }
        let s = m.as_str();
        let file = attr_val(&re_f, s);
        let Some(icon) = resolve_gfx_icon(game_dir, &file) else {
            continue;
        };
        let cname = attr_val(&re_c, s);
        if !cname.is_empty() {
            map.insert(cname.to_lowercase(), icon.clone());
        }
        let aliases = attr_val(&re_a, s);
        for a in aliases.split(',') {
            let k = a.trim().to_lowercase();
            if !k.is_empty() {
                map.entry(k).or_insert_with(|| icon.clone());
            }
        }
    }
    map
}

#[derive(Clone)]
struct BlockCtx {
    name: String,
    title: String,
    icon: Option<PathBuf>,
    item: String,
    spine: String,
    first_drop: String,
}

fn lookup_icon_key(item_icons: &HashMap<String, PathBuf>, raw: &str) -> Option<PathBuf> {
    let k = raw.trim().replace("&apos;", "'").to_lowercase();
    if k.is_empty() {
        return None;
    }
    item_icons.get(&k).cloned()
}

pub fn scan_drop_targets(
    game_dir: &Path,
    kind: DropKind,
    dicts: &LocaleDicts,
    item_icons: &HashMap<String, PathBuf>,
) -> Vec<DropTarget> {
    let prefix = match kind {
        DropKind::Block => "blocks",
        DropKind::Creature => "creatures",
    };
    let files = list_target_xmls(game_dir, prefix);
    let beast_icons = if kind == DropKind::Creature {
        load_beastiary_icons(game_dir)
    } else {
        HashMap::new()
    };
    let mut out = Vec::new();

    let re_block_tok = Regex::new(r#"(?s)</block\s*>|<block\s+[^>]*?/?>"#).unwrap();
    let re_creature = Regex::new(r#"(?s)<creature\s+[^>]*?name="([^"]+)"[^>]*>.*?</creature>"#).unwrap();
    let re_name = Regex::new(r#"name="([^"]+)""#).unwrap();
    let re_title = Regex::new(r#"title="([^"]+)""#).unwrap();
    let re_file = Regex::new(r#"file="([^"]+)""#).unwrap();
    let re_atlas = Regex::new(r#"atlas="([^"]+)""#).unwrap();
    let re_prev = Regex::new(r#"preview="([^"]+)""#).unwrap();
    let re_item = Regex::new(r#"item="([^"]+)""#).unwrap();
    let re_spine = Regex::new(r#"spine="([^"]+)""#).unwrap();
    let re_res = Regex::new(r#"resource="([^"]*)""#).unwrap();
    let re_ext = Regex::new(r#"extract="([^"]*)""#).unwrap();
    let re_cres = Regex::new(r#"<resources\s+[^>]*?value="([^"]*)""#).unwrap();
    let re_ctitle = Regex::new(r#"<title\s+[^>]*?value="([^"]*)""#).unwrap();

    for fname in files {
        let path = game_dir.join("data").join(&fname);
        let Ok(txt) = read_utf8(&path) else {
            continue;
        };
        let cmts = comment_ranges(&txt);

        match kind {
            DropKind::Block => {
                let mut stack: Vec<BlockCtx> = Vec::new();
                for m in re_block_tok.find_iter(&txt) {
                    if in_comment(m.start(), &cmts) {
                        continue;
                    }
                    let tag = m.as_str();
                    if tag.starts_with("</") {
                        stack.pop();
                        continue;
                    }
                    let is_self_closing = tag.trim_end().ends_with("/>");
                    let name = attr_val(&re_name, tag);
                    let title_attr = attr_val(&re_title, tag);
                    let file_attr = attr_val(&re_file, tag);
                    let atlas_attr = attr_val(&re_atlas, tag);
                    let prev_attr = attr_val(&re_prev, tag);
                    let item_attr = attr_val(&re_item, tag);
                    let spine_attr = attr_val(&re_spine, tag);
                    let res_str = attr_val(&re_res, tag);
                    let ext_str = attr_val(&re_ext, tag);
                    let items = parse_drop_list(&res_str);
                    let first_drop = items.first().map(|d| d.item.clone()).unwrap_or_default();

                    let own_icon = resolve_gfx_icon(game_dir, &file_attr)
                        .or_else(|| resolve_gfx_icon(game_dir, &atlas_attr))
                        .or_else(|| resolve_gfx_icon(game_dir, &prev_attr))
                        .or_else(|| lookup_icon_key(item_icons, &item_attr))
                        .or_else(|| lookup_icon_key(item_icons, &spine_attr))
                        .or_else(|| lookup_icon_key(item_icons, &name))
                        .or_else(|| manual_block_icon_fallback(game_dir, &name, item_icons));

                    let parent = stack.last().cloned();
                    let is_subpart = parent.is_some() || part_cn(&name).is_some();

                    let final_icon = own_icon
                        .clone()
                        .or_else(|| parent.as_ref().and_then(|p| p.icon.clone()))
                        .or_else(|| parent.as_ref().and_then(|p| lookup_icon_key(item_icons, &p.item)))
                        .or_else(|| parent.as_ref().and_then(|p| lookup_icon_key(item_icons, &p.spine)))
                        .or_else(|| parent.as_ref().and_then(|p| lookup_icon_key(item_icons, &p.name)))
                        .or_else(|| lookup_icon_key(item_icons, &first_drop))
                        .or_else(|| parent.as_ref().and_then(|p| lookup_icon_key(item_icons, &p.first_drop)));

                    if !name.is_empty() && (!res_str.is_empty() || !ext_str.is_empty()) {
                        let p_name = parent.as_ref().map(|p| p.name.clone()).unwrap_or_default();
                        let display_name = if let Some(pcn) = part_cn(&name) {
                            if let Some(ref p) = parent {
                                let pd = dicts.lookup_name(&p.name, &p.title);
                                let pd_clean = if !pd.trim().is_empty() && pd != p.name && p.name != "trunk" {
                                    pd
                                } else {
                                    p.name.clone()
                                };
                                format!("{pd_clean}·{pcn}")
                            } else {
                                pcn.to_string()
                            }
                        } else {
                            let mut dn = dicts.lookup_name(&name, &title_attr);
                            if dn.trim().is_empty() || dn == name {
                                if let Some(first) = items.first() {
                                    let f_dn = dicts.lookup_name(&first.item, "");
                                    if !f_dn.trim().is_empty() && f_dn != first.item {
                                        dn = if name.contains("spawn") {
                                            format!("{f_dn}矿点")
                                        } else {
                                            f_dn
                                        };
                                    }
                                }
                            }
                            if dn.trim().is_empty() {
                                name.clone()
                            } else {
                                dn
                            }
                        };

                        out.push(DropTarget {
                            file_name: fname.clone(),
                            kind,
                            name: name.clone(),
                            display_name,
                            icon_path: final_icon.clone(),
                            extract: ext_str,
                            items,
                            parent_name: p_name,
                            is_subpart,
                        });
                    }

                    if !is_self_closing {
                        stack.push(BlockCtx {
                            name,
                            title: title_attr,
                            icon: own_icon.or(final_icon),
                            item: item_attr,
                            spine: spine_attr,
                            first_drop,
                        });
                    }
                }
            }
            DropKind::Creature => {
                for cap in re_creature.captures_iter(&txt) {
                    let whole = cap.get(0).unwrap();
                    if in_comment(whole.start(), &cmts) {
                        continue;
                    }
                    let name = cap[1].to_string();
                    let body = whole.as_str();
                    let inner_cmts = comment_ranges(body);
                    let mut res_val = String::new();
                    for rc in re_cres.captures_iter(body) {
                        let m0 = rc.get(0).unwrap();
                        if !in_comment(m0.start(), &inner_cmts) {
                            res_val = rc[1].to_string();
                            break;
                        }
                    }
                    let title_val = attr_val(&re_ctitle, body);
                    let mut display_name = dicts.lookup_name(&name, &title_val);
                    if display_name.trim().is_empty() || display_name == name {
                        let key = name.to_lowercase();
                        if let Some(bn) = dicts.beast.get(&key) {
                            display_name = bn.clone();
                        }
                    }
                    if display_name.trim().is_empty() {
                        display_name = name.clone();
                    }
                    let items = parse_drop_list(&res_val);
                    let icon_path = if name.eq_ignore_ascii_case("worker") {
                        find_prefix_png(game_dir, "gfx/level_tiles/map_obj/mini/dwarf_NPC_male.png")
                    } else if name.eq_ignore_ascii_case("worker_female") {
                        find_prefix_png(game_dir, "gfx/level_tiles/map_obj/mini/dwarf_NPC_female.png")
                    } else {
                        None
                    }
                    .or_else(|| beast_icons.get(&name.to_lowercase()).cloned())
                    .or_else(|| {
                        let base = name.split('_').next().unwrap_or("").to_lowercase();
                        beast_icons.get(&base).cloned()
                    })
                    .or_else(|| lookup_icon_key(item_icons, &name))
                    .or_else(|| items.first().and_then(|d| lookup_icon_key(item_icons, &d.item)));
                    out.push(DropTarget {
                        file_name: fname.clone(),
                        kind,
                        name,
                        display_name,
                        icon_path,
                        extract: String::new(),
                        items,
                        parent_name: String::new(),
                        is_subpart: false,
                    });
                }
            }
        }
    }
    out
}

pub fn save_drop_target(game_dir: &Path, target: &DropTarget) -> Result<(), String> {
    let mut logs = Vec::new();
    ensure_backups(game_dir, &mut logs)?;
    let path = game_dir.join("data").join(&target.file_name);
    let txt = read_utf8(&path)?;
    let cmts = comment_ranges(&txt);
    let new_drop_str = format_drop_list(&target.items);

    match target.kind {
        DropKind::Block => {
            // Find matching <block ...> opening/self-closing tag respecting parent_name if subpart.
            let re_tok = Regex::new(r#"(?s)</block\s*>|<block\s+[^>]*?/?>"#).unwrap();
            let re_name = Regex::new(r#"name="([^"]+)""#).unwrap();
            let mut stack: Vec<String> = Vec::new();
            let mut found: Option<(usize, usize, bool)> = None;
            for m in re_tok.find_iter(&txt) {
                if in_comment(m.start(), &cmts) {
                    continue;
                }
                let tag = m.as_str();
                if tag.starts_with("</") {
                    stack.pop();
                    continue;
                }
                let is_self = tag.trim_end().ends_with("/>");
                let nm = attr_val(&re_name, tag);
                let cur_parent = stack.last().map(|s| s.as_str()).unwrap_or("");
                let name_ok = nm == target.name;
                let parent_ok = if target.parent_name.is_empty() {
                    true
                } else {
                    cur_parent == target.parent_name
                };
                if name_ok && parent_ok {
                    found = Some((m.start(), m.end(), is_self));
                    break;
                }
                if !is_self {
                    stack.push(nm);
                }
            }
            let Some((start, end, is_self)) = found else {
                return Err(format!("未在 {} 中找到方块 {}", target.file_name, target.name));
            };
            let mut tag = txt[start..end].to_string();
            let close_tok = if is_self { "/>" } else { ">" };
            let re_res = Regex::new(r#"resource="[^"]*""#).unwrap();
            if re_res.is_match(&tag) {
                tag = re_res
                    .replace(&tag, format!(r#"resource="{new_drop_str}""#))
                    .to_string();
            } else if !new_drop_str.is_empty() {
                let base = tag.trim_end().trim_end_matches(close_tok).trim_end().to_string();
                tag = format!(r#"{base} resource="{new_drop_str}"{}"#, if is_self { " />" } else { ">" });
            }
            if !target.extract.trim().is_empty() {
                let ext = target.extract.trim();
                let re_ext = Regex::new(r#"extract="[^"]*""#).unwrap();
                if re_ext.is_match(&tag) {
                    tag = re_ext
                        .replace(&tag, format!(r#"extract="{ext}""#))
                        .to_string();
                } else {
                    let base = tag.trim_end().trim_end_matches(close_tok).trim_end().to_string();
                    tag = format!(r#"{base} extract="{ext}"{}"#, if is_self { " />" } else { ">" });
                }
            }
            let mut out = String::with_capacity(txt.len() + 64);
            out.push_str(&txt[..start]);
            out.push_str(&tag);
            out.push_str(&txt[end..]);
            write_utf8_norm(&path, &out)
        }
        DropKind::Creature => {
            let pat = format!(
                r#"(?s)<creature\s+[^>]*?name="{}"[^>]*>.*?</creature>"#,
                regex::escape(&target.name)
            );
            let re = Regex::new(&pat).unwrap();
            let Some(m) = re.find_iter(&txt).find(|m| !in_comment(m.start(), &cmts)) else {
                return Err(format!("未在 {} 中找到生物 {}", target.file_name, target.name));
            };
            let body = m.as_str();
            let inner_cmts = comment_ranges(body);
            let re_cres = Regex::new(r#"(<resources\s+[^>]*?value=")([^"]*)(")"#).unwrap();
            let new_body = if let Some(rc) = re_cres
                .captures_iter(body)
                .find(|c| !in_comment(c.get(0).unwrap().start(), &inner_cmts))
            {
                let g = rc.get(0).unwrap();
                let mut nb = String::with_capacity(body.len() + 64);
                nb.push_str(&body[..g.start()]);
                nb.push_str(&rc[1]);
                nb.push_str(&new_drop_str);
                nb.push_str(&rc[3]);
                nb.push_str(&body[g.end()..]);
                nb
            } else if let Some(pos) = body.rfind("</creature>") {
                let mut nb = String::with_capacity(body.len() + 64);
                nb.push_str(&body[..pos]);
                nb.push_str(&format!("      <resources value=\"{new_drop_str}\"/>\r\n"));
                nb.push_str(&body[pos..]);
                nb
            } else {
                return Err("生物标签结构异常，缺少 </creature>".to_string());
            };
            let mut out = String::with_capacity(txt.len() + 64);
            out.push_str(&txt[..m.start()]);
            out.push_str(&new_body);
            out.push_str(&txt[m.end()..]);
            write_utf8_norm(&path, &out)
        }
    }
}
