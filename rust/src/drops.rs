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
                // Handle item names containing hyphens: last 1 or 2 numeric parts are count/prob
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

fn resolve_gfx_icon(game_dir: &Path, raw: &str) -> Option<PathBuf> {
    if raw.is_empty() {
        return None;
    }
    let rel = raw.replace('\\', "/");
    let p = game_dir.join(&rel);
    if p.is_file() {
        return Some(p);
    }
    if !rel.to_lowercase().ends_with(".png") {
        let p2 = game_dir.join(format!("{rel}.png"));
        if p2.is_file() {
            return Some(p2);
        }
        let p3 = game_dir.join(format!("{rel}_01.png"));
        if p3.is_file() {
            return Some(p3);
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

pub fn scan_drop_targets(
    game_dir: &Path,
    kind: DropKind,
    dicts: &LocaleDicts,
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

    let re_block = Regex::new(r"(?s)<block\s+[^>]*?/>").unwrap();
    let re_creature = Regex::new(r#"(?s)<creature\s+[^>]*?name="([^"]+)"[^>]*>.*?</creature>"#).unwrap();
    let re_name = Regex::new(r#"name="([^"]+)""#).unwrap();
    let re_title = Regex::new(r#"title="([^"]+)""#).unwrap();
    let re_file = Regex::new(r#"file="([^"]+)""#).unwrap();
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
                for m in re_block.find_iter(&txt) {
                    if in_comment(m.start(), &cmts) {
                        continue;
                    }
                    let tag = m.as_str();
                    let name = attr_val(&re_name, tag);
                    if name.is_empty() {
                        continue;
                    }
                    let res_str = attr_val(&re_res, tag);
                    let ext_str = attr_val(&re_ext, tag);
                    if res_str.is_empty() && ext_str.is_empty() {
                        continue;
                    }
                    let title_attr = attr_val(&re_title, tag);
                    let mut display_name = dicts.lookup_name(&name, &title_attr);
                    let items = parse_drop_list(&res_str);
                    if display_name.trim().is_empty() || display_name == name {
                        if let Some(first) = items.first() {
                            let dn = dicts.lookup_name(&first.item, "");
                            if !dn.trim().is_empty() && dn != first.item {
                                display_name = if name.contains("spawn") {
                                    format!("{dn}矿点")
                                } else {
                                    dn
                                };
                            }
                        }
                    }
                    if display_name.trim().is_empty() {
                        display_name = name.clone();
                    }
                    let icon_raw = attr_val(&re_file, tag);
                    out.push(DropTarget {
                        file_name: fname.clone(),
                        kind,
                        name,
                        display_name,
                        icon_path: resolve_gfx_icon(game_dir, &icon_raw),
                        extract: ext_str,
                        items,
                    });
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
                    // Strip comments inside creature body before grabbing <resources>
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
                    let icon_path = beast_icons.get(&name.to_lowercase()).cloned().or_else(|| {
                        let base = name.split('_').next().unwrap_or("").to_lowercase();
                        beast_icons.get(&base).cloned()
                    });
                    out.push(DropTarget {
                        file_name: fname.clone(),
                        kind,
                        name,
                        display_name,
                        icon_path,
                        extract: String::new(),
                        items: parse_drop_list(&res_val),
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
            let pat = format!(r#"(?s)<block\s+[^>]*?name="{}"[^>]*?/>"#, regex::escape(&target.name));
            let re = Regex::new(&pat).unwrap();
            let Some(m) = re.find_iter(&txt).find(|m| !in_comment(m.start(), &cmts)) else {
                return Err(format!("未在 {} 中找到方块 {}", target.file_name, target.name));
            };
            let mut tag = m.as_str().to_string();
            let re_res = Regex::new(r#"resource="[^"]*""#).unwrap();
            if re_res.is_match(&tag) {
                tag = re_res
                    .replace(&tag, format!(r#"resource="{new_drop_str}""#))
                    .to_string();
            } else if !new_drop_str.is_empty() {
                tag = tag.trim_end_matches("/>").trim_end().to_string();
                tag.push_str(&format!(r#" resource="{new_drop_str}" />"#));
            }
            if !target.extract.trim().is_empty() {
                let ext = target.extract.trim();
                let re_ext = Regex::new(r#"extract="[^"]*""#).unwrap();
                if re_ext.is_match(&tag) {
                    tag = re_ext
                        .replace(&tag, format!(r#"extract="{ext}""#))
                        .to_string();
                } else {
                    tag = tag.trim_end_matches("/>").trim_end().to_string();
                    tag.push_str(&format!(r#" extract="{ext}" />"#));
                }
            }
            let mut out = String::with_capacity(txt.len() + 64);
            out.push_str(&txt[..m.start()]);
            out.push_str(&tag);
            out.push_str(&txt[m.end()..]);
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
            } else {
                if let Some(pos) = body.rfind("</creature>") {
                    let mut nb = String::with_capacity(body.len() + 64);
                    nb.push_str(&body[..pos]);
                    nb.push_str(&format!("      <resources value=\"{new_drop_str}\"/>\r\n"));
                    nb.push_str(&body[pos..]);
                    nb
                } else {
                    return Err("生物标签结构异常，缺少 </creature>".to_string());
                }
            };
            let mut out = String::with_capacity(txt.len() + 64);
            out.push_str(&txt[..m.start()]);
            out.push_str(&new_body);
            out.push_str(&txt[m.end()..]);
            write_utf8_norm(&path, &out)
        }
    }
}
