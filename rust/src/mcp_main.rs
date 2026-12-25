#![recursion_limit = "512"]

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use ctw_core::drops::{save_drop_target, DropItem, DropKind};
use ctw_core::extras::{read_tech_params, save_tech_params};
use ctw_core::help::PAGES;
use ctw_core::index::{load_or_build_core_index, load_or_build_drop_index};
use ctw_core::items_mod::{
    force_unlock_all_binds, load_bind_entries, load_item_mods, restore_resource_bind,
    restore_single_item_from_backup, safe_unlock_binds, save_bind_entries, save_item_mod,
    unlock_binds_for_map,
};
use ctw_core::profile::{
    apply_profile_to_game, capture_profile_from_game, load_profile, profile_path, save_profile,
};
use ctw_core::save_ed::{
    parse_save_dwarves, parse_save_inventory, restore_save_backup, save_inventory_changes,
    scan_save_files,
};
use ctw_core::scanner::{restore_all_backups, scan_game_installs};
use ctw_core::tweaker::{
    append_levels_strict, read_exp, read_levels, read_magic_spells, read_magic_spells_backup,
    read_skills, read_skills_backup, read_worker, read_worker_backup, read_world,
    restore_magic_from_backup, save_exp, save_levels, save_magic_spells, save_skills,
    save_worker, save_world, SKILL_KEYS, WORKER_PARAMS, WORLD_PARAMS,
};
use ctw_core::{load_config, read_bridge_info_for};
use serde_json::{json, Value};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Framing {
    Line,
    ContentLength,
}

fn read_message(reader: &mut BufReader<io::Stdin>) -> io::Result<Option<(Framing, Value)>> {
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.to_ascii_lowercase().starts_with("content-length:") {
            let len_str = trimmed.split_once(':').map(|x| x.1.trim()).unwrap_or("0");
            let content_len = len_str.parse::<usize>().map_err(|e| {
                io::Error::new(io::ErrorKind::InvalidData, format!("bad Content-Length: {e}"))
            })?;
            loop {
                let mut hdr = String::new();
                let hn = reader.read_line(&mut hdr)?;
                if hn == 0 || hdr == "\r\n" || hdr == "\n" {
                    break;
                }
            }
            let mut buf = vec![0u8; content_len];
            reader.read_exact(&mut buf)?;
            let v: Value = serde_json::from_slice(&buf).map_err(|e| {
                io::Error::new(io::ErrorKind::InvalidData, format!("bad JSON payload: {e}"))
            })?;
            return Ok(Some((Framing::ContentLength, v)));
        } else {
            let v: Value = serde_json::from_str(trimmed).map_err(|e| {
                io::Error::new(io::ErrorKind::InvalidData, format!("bad JSON line: {e}"))
            })?;
            return Ok(Some((Framing::Line, v)));
        }
    }
}

fn write_message(stdout: &mut io::Stdout, framing: Framing, msg: &Value) -> io::Result<()> {
    let s = serde_json::to_string(msg)?;
    match framing {
        Framing::Line => {
            stdout.write_all(s.as_bytes())?;
            stdout.write_all(b"\n")?;
        }
        Framing::ContentLength => {
            let hdr = format!("Content-Length: {}\r\n\r\n", s.len());
            stdout.write_all(hdr.as_bytes())?;
            stdout.write_all(s.as_bytes())?;
        }
    }
    stdout.flush()
}

fn http_bridge_request_space(
    space: &str,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Result<Value, String> {
    let info = read_bridge_info_for(space).ok_or_else(|| {
        if space == "qa" {
            "AI 后台检测空间未启动（请先调 action=\"start_qa\"）".to_string()
        } else {
            "CTW-ZHRust 界面未运行或桥接未开启".to_string()
        }
    })?;
    let addr: SocketAddr = format!("127.0.0.1:{}", info.port)
        .parse()
        .map_err(|e| format!("无效桥接地址: {e}"))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(450))
        .map_err(|e| format!("无法连接 CTW-ZHRust [{space}] 桥接 (127.0.0.1:{}): {e}", info.port))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    let payload = body
        .map(|v| serde_json::to_string(v).unwrap_or_else(|_| "{}".to_string()))
        .unwrap_or_default();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-CTW-Token: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        info.port,
        info.token,
        payload.len()
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("发送桥接请求失败: {e}"))?;
    let _ = stream.flush();

    let mut raw = String::new();
    stream
        .read_to_string(&mut raw)
        .map_err(|e| format!("读取桥接响应失败: {e}"))?;
    let (_, body_txt) = raw
        .split_once("\r\n\r\n")
        .or_else(|| raw.split_once("\n\n"))
        .ok_or_else(|| "桥接响应格式无效".to_string())?;
    serde_json::from_str::<Value>(body_txt.trim())
        .map_err(|e| format!("解析桥接 JSON 失败: {e}"))
}

fn http_bridge_request(method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
    http_bridge_request_space("user", method, path, body)
}

fn start_qa_instance(offscreen: bool) -> Result<Value, String> {
    if let Ok(h) = http_bridge_request_space("qa", "GET", "/health", None) {
        return Ok(json!({ "ok": true, "already_running": true, "bridge": h }));
    }
    let cur = std::env::current_exe().map_err(|e| format!("无法获取 ctw-mcp 路径: {e}"))?;
    let dir = cur.parent().ok_or_else(|| "无效程序目录".to_string())?;
    let gui_exe = dir.join(if cfg!(windows) { "CTW-ZHRust.exe" } else { "CTW-ZHRust" });
    if !gui_exe.is_file() {
        return Err(format!("未在同目录找到 CTW-ZHRust.exe: {}", gui_exe.display()));
    }
    let mut cmd = std::process::Command::new(&gui_exe);
    cmd.current_dir(dir)
        .arg("--qa")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if offscreen {
        cmd.arg("--offscreen");
    }
    let child = cmd
        .spawn()
        .map_err(|e| format!("启动 AI 后台检测空间失败: {e}"))?;
    let target_pid = child.id();
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(150));
        if let Some(info) = read_bridge_info_for("qa") {
            if info.pid == target_pid {
                if let Ok(h) = http_bridge_request_space("qa", "GET", "/health", None) {
                    return Ok(json!({ "ok": true, "started": true, "pid": target_pid, "bridge": h }));
                }
            }
        }
    }
    Err("等待 AI 后台检测空间就绪超时".to_string())
}

fn notify_gui_reload(scope: &str, msg: &str) {
    let _ = http_bridge_request(
        "POST",
        "/rpc",
        Some(&json!({ "action": "reload", "scope": scope, "message": msg })),
    );
}

fn resolve_game_dir(args: &Value) -> Result<PathBuf, String> {
    if let Some(s) = args.get("game_dir").and_then(|v| v.as_str()) {
        let p = PathBuf::from(s);
        if p.join("data").is_dir() {
            return Ok(p);
        }
        return Err(format!("指定目录缺少 data/: {s}"));
    }
    if let Ok(st) = http_bridge_request("GET", "/state", None) {
        if let Some(s) = st.get("game_dir").and_then(|v| v.as_str()) {
            let p = PathBuf::from(s);
            if !s.is_empty() && p.join("data").is_dir() {
                return Ok(p);
            }
        }
    }
    let cfg = load_config();
    if let Some(s) = cfg.last_game_dir {
        let p = PathBuf::from(&s);
        if p.join("data").is_dir() {
            return Ok(p);
        }
    }
    for s in cfg.known_game_dirs {
        let p = PathBuf::from(&s);
        if p.join("data").is_dir() {
            return Ok(p);
        }
    }
    let installs = scan_game_installs(false);
    if let Some(first) = installs.into_iter().next() {
        return Ok(first.path);
    }
    Err("未找到《打造世界》游戏目录，请传入 game_dir 或先打开 CTW-ZHRust 选择目录".to_string())
}

fn lang_col() -> &'static str {
    load_config().lang.csv_column()
}

fn parse_drop_kind(s: Option<&str>) -> DropKind {
    match s.unwrap_or("block").to_ascii_lowercase().as_str() {
        "creature" | "monster" | "mob" | "animal" => DropKind::Creature,
        _ => DropKind::Block,
    }
}

fn resolve_save_path(args: &Value) -> Result<PathBuf, String> {
    if let Some(s) = args.get("save_path").and_then(|v| v.as_str()) {
        let p = PathBuf::from(s);
        if p.is_file() {
            return Ok(p);
        }
        let saves = scan_save_files();
        if let Some(hit) = saves.into_iter().find(|sf| {
            sf.path
                .file_name()
                .and_then(|x| x.to_str())
                .map(|n| n.eq_ignore_ascii_case(s))
                .unwrap_or(false)
                || sf.path.to_string_lossy().eq_ignore_ascii_case(s)
        }) {
            return Ok(hit.path);
        }
        return Err(format!("未找到存档文件: {s}"));
    }
    let saves = scan_save_files();
    saves
        .into_iter()
        .next()
        .map(|s| s.path)
        .ok_or_else(|| "未扫描到任何存档文件".to_string())
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "ctw_status",
            "description": "获取《打造世界》当前游戏目录、备份状态、缓存索引统计、我的方案摘要及 CTW-ZHRust 界面桥接是否在线。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "game_dir": { "type": "string", "description": "可选：手动指定游戏目录" }
                }
            }
        },
        {
            "name": "ctw_search",
            "description": "通过磁盘索引毫秒级检索物品、方块或怪物（支持中文名 / ID / 类别 / DLC / 地图筛选）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "关键词（中文名或英文 ID）" },
                    "scope": { "type": "string", "enum": ["item", "block", "creature"], "default": "item" },
                    "dlc": { "type": "string", "description": "可选：仅 scope=item，如 base/temples/highland_dlc" },
                    "limit": { "type": "integer", "default": 20 }
                }
            }
        },
        {
            "name": "ctw_ui_map",
            "description": "返回 CTW-ZHRust 全部页面 @p1..@p12 定位索引（代码入口、业务模块、关联游戏文件），方便 AI 快速定位。",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "ctw_get_worker_skills",
            "description": "读取矮人基础属性（creatures.xml）与 14 项技能倍率（skills.xml），含原版默认值对比。",
            "inputSchema": {
                "type": "object",
                "properties": { "game_dir": { "type": "string" } }
            }
        },
        {
            "name": "ctw_set_worker_skills",
            "description": "修改矮人基础属性与/或 14 项技能倍率（自动备份并同步保存到 profile.json，若 GUI 在线则热刷新）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "game_dir": { "type": "string" },
                    "worker": { "type": "object", "description": "键值对，如 healt/satiety/walk_speed/climbs_speed/climbs_ladder_speed/capacity/attack/fall_height" },
                    "skills": { "type": "object", "description": "键值对，如 logger/miner/fisher/swordsman/archer/cook/smith/carpenter/mage/miller/hunter/climber/swimmer/stonecutter" }
                }
            }
        },
        {
            "name": "ctw_get_item_props",
            "description": "读取指定物品（craft_resources*.xml）的攻击/速度/挖矿/吸血(get_healt)/回血(regen_healt)/护甲/商店数量/商店价格/no_shop 等属性。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "item_id": { "type": "string", "description": "物品英文 ID 或中文名" },
                    "game_dir": { "type": "string" }
                },
                "required": ["item_id"]
            }
        },
        {
            "name": "ctw_set_item_props",
            "description": "修改指定物品属性（支持局部更新）或恢复单件物品原版。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "item_id": { "type": "string" },
                    "attack": { "type": "string", "description": "如 x3 / x99" },
                    "speed": { "type": "string", "description": "如 x1.5 / x99" },
                    "build": { "type": "string", "description": "如 x2 / x99" },
                    "get_healt": { "type": "string", "description": "攻击吸血百分比，如 20%" },
                    "regen_healt": { "type": "string", "description": "饰品回血百分比，如 15%" },
                    "generate_mana": { "type": "string", "description": "穿戴自动回蓝速率，如 0.004 / 0.05" },
                    "mana": { "type": "string", "description": "法力药水回蓝量，如 5 / 30 / 99" },
                    "armor": { "type": "string", "description": "护甲加成" },
                    "shop_count": { "type": "string", "description": "商店单次购买数量" },
                    "shop_cost": { "type": "string", "description": "商店价格" },
                    "no_shop": { "type": "boolean", "description": "true 隐藏，false 允许商店出售" },
                    "restore_orig": { "type": "boolean", "description": "true 则从备份恢复此单件物品" },
                    "game_dir": { "type": "string" }
                },
                "required": ["item_id"]
            }
        },
        {
            "name": "ctw_get_drops",
            "description": "查询方块或怪物的掉落列表与挖掘耗时 extract。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["block", "creature"], "default": "block" },
                    "name": { "type": "string", "description": "方块/怪物 ID 或中文名" },
                    "game_dir": { "type": "string" }
                },
                "required": ["name"]
            }
        },
        {
            "name": "ctw_set_drops",
            "description": "修改方块或怪物的掉落列表与挖掘耗时 extract（自动备份并热刷新界面）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["block", "creature"], "default": "block" },
                    "name": { "type": "string" },
                    "extract": { "type": "string", "description": "可选：挖掘耗时（1 为秒挖）" },
                    "items": {
                        "type": "array",
                        "description": "完整掉落列表，每项 {item, count, prob}",
                        "items": {
                            "type": "object",
                            "properties": {
                                "item": { "type": "string" },
                                "count": { "type": "integer", "default": 1 },
                                "prob": { "type": "integer", "default": 100 }
                            },
                            "required": ["item"]
                        }
                    },
                    "game_dir": { "type": "string" }
                },
                "required": ["name"]
            }
        },
        {
            "name": "ctw_resource_bind",
            "description": "查询或修改 resource_bind.xml 跨图解锁（list / set / safe_unlock / force_unlock_all / unlock_map / restore）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["list", "set", "safe_unlock", "force_unlock_all", "unlock_map", "restore"], "default": "list" },
                    "res": { "type": "string", "description": "list 过滤词，或 set 时的资源名" },
                    "map_key": { "type": "string", "description": "地图键名，如 all/usual_desert/dlc_temples/primalcraft" },
                    "value": { "type": "boolean", "description": "action=set 时目标布尔值" },
                    "only_conflicts": { "type": "boolean", "default": false },
                    "game_dir": { "type": "string" }
                }
            }
        },
        {
            "name": "ctw_tech_params",
            "description": "读取或修改科技树进度加速参数（TechTreeV2BaseProcent、tech_cost、科技书 tech_ratio=xN）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["read", "set"], "default": "read" },
                    "v2_base_procent": { "type": "string" },
                    "diamond_tech_cost": { "type": "string" },
                    "book_ratio_all": { "type": "string", "description": "可选：一键设置所有科技书倍率（如 10）" },
                    "game_dir": { "type": "string" }
                }
            }
        },
        {
            "name": "ctw_levels_and_world",
            "description": "读取或修改 exp.xml 行为经验、char_levels.txt 等级表（支持严格递增追加等级以增加第 51+ 个矮人）及 world.xml 参数。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["read", "set_exp", "append_levels", "set_world"], "default": "read" },
                    "exp": { "type": "object", "description": "set_exp: { crash_block: \"5\", ... } 或 { key: { value, coef } }" },
                    "world": { "type": "object", "description": "set_world: { DayTime: \"1800\", ... }" },
                    "count": { "type": "integer", "description": "append_levels: 追加级数" },
                    "coef": { "type": "string", "default": "2" },
                    "mode": { "type": "integer", "default": 1, "description": "0=线性递增, 1=等比, 2=平滑加速" },
                    "param": { "type": "number", "default": 1.15 },
                    "game_dir": { "type": "string" }
                }
            }
        },
        {
            "name": "ctw_save_inventory",
            "description": "管理《打造世界》存档背包：list 扫描所有存档、read 读取库存、set 批量改数量、restore 从 .ctwzh_orig 还原。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["list", "read", "set", "restore"], "default": "list" },
                    "save_path": { "type": "string", "description": "存档文件名（如 game5.sav）或完整路径" },
                    "only_owned": { "type": "boolean", "default": true },
                    "search": { "type": "string" },
                    "updates": { "type": "object", "description": "action=set: { item_id: count, ... }" },
                    "limit": { "type": "integer", "default": 80 }
                }
            }
        },
        {
            "name": "ctw_save_dwarves",
            "description": "只读查看指定存档里的矮人列表、属性与身上装备槽位。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "save_path": { "type": "string" }
                }
            }
        },
        {
            "name": "ctw_profile",
            "description": "管理持久化「我的方案」(profile.json) 或还原整个游戏备份：get / capture / apply / restore_all。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["get", "capture", "apply", "restore_all"], "default": "get" },
                    "game_dir": { "type": "string" }
                }
            }
        },
        {
            "name": "ctw_magic",
            "description": "读取或修改《打造世界》魔法与回蓝：ManaRestoreTime（回1点蓝耗时秒）、DefaultMagicPortalTime（传送门时长）以及 items*.xml 中全部 16 个法术的蓝耗/范围/时长/威力（自动备份）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["read", "set", "restore_orig"], "default": "read" },
                    "mana_restore_time": { "type": "string", "description": "可选：world.xml ManaRestoreTime（默认180，改1几乎秒回）" },
                    "portal_time": { "type": "string", "description": "可选：world.xml DefaultMagicPortalTime（默认300）" },
                    "all_cost": { "type": "string", "description": "可选：一键将全部法术 use_mana 设为该值（如 0 或 1）" },
                    "spells": {
                        "type": "array",
                        "description": "可选：逐个更新法术 {name, use_mana, radius, time, count, power_val}",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": { "type": "string" },
                                "use_mana": { "type": "string" },
                                "radius": { "type": "string" },
                                "time": { "type": "string" },
                                "count": { "type": "string" },
                                "power_val": { "type": "string" }
                            },
                            "required": ["name"]
                        }
                    },
                    "game_dir": { "type": "string" }
                }
            }
        },
        {
            "name": "ctw_ui_control",
            "description": "联动 CTW-ZHRust 窗口或隐形穿透的 AI 后台检测空间（space=\"qa\"，无任务栏、不抢焦点、鼠标穿透、不动真实鼠标键盘）。推荐先 action=\"snapshot\" 拿到语义 @ref，再用 click/hover/scroll(ref=\"@...\") 精准操作，无需猜 x/y 坐标。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "space": { "type": "string", "enum": ["user", "qa"], "default": "user" },
                    "action": { "type": "string", "enum": ["start_qa", "close_qa", "state", "snapshot", "navigate", "focus_item", "click", "hover", "scroll", "drag", "type", "resize", "screenshot", "reload", "notify"], "default": "state" },
                    "ref": { "type": "string", "description": "推荐：语义控件 ref（来自 snapshot，如 @n3 / @s_tech / @s_xml_attrs / @b_save_xml）" },
                    "page": { "type": "string", "description": "navigate: @p1..@p12 或页面名" },
                    "item_id": { "type": "string", "description": "focus_item: 物品/方块/怪物 ID" },
                    "kind": { "type": "string", "enum": ["item", "block", "creature", "bind"], "default": "item" },
                    "dx": { "type": "number", "description": "scroll 横向像素（负向右翻，正向左）" },
                    "dy": { "type": "number", "description": "scroll 纵向像素（负向下滚，正向上滚）" },
                    "double": { "type": "boolean", "default": false },
                    "text": { "type": "string", "description": "type: 输入文字" },
                    "width": { "type": "number", "description": "resize: 窗口宽" },
                    "height": { "type": "number", "description": "resize: 窗口高" },
                    "x": { "type": "number", "description": "可选兜底：逻辑 X 坐标" },
                    "y": { "type": "number", "description": "可选兜底：逻辑 Y 坐标" },
                    "x1": { "type": "number", "description": "drag 起点 X（可选兜底）" },
                    "y1": { "type": "number", "description": "drag 起点 Y（可选兜底）" },
                    "x2": { "type": "number", "description": "drag 终点 X（可选兜底）" },
                    "y2": { "type": "number", "description": "drag 终点 Y（可选兜底）" },
                    "steps": { "type": "integer", "default": 8 },
                    "offscreen": { "type": "boolean", "default": false },
                    "scope": { "type": "string", "enum": ["all", "items", "drops", "tweaker", "saves", "profile"], "default": "all" },
                    "message": { "type": "string" },
                    "path": { "type": "string", "description": "screenshot: 可选 PNG 保存路径" }
                }
            }
        }
    ])
}

fn call_tool(name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "ctw_status" => {
            let gdir = resolve_game_dir(args).ok();
            let bridge = http_bridge_request("GET", "/health", None).ok();
            let cfg = load_config();
            let prof = load_profile();
            let (catalog_n, comp_n, lua_n, has_bak) = if let Some(ref d) = gdir {
                let (cat, comps, luas, _, _) = load_or_build_core_index(d, lang_col(), false);
                let bak = d.join("data_backup_orig").is_dir();
                (cat.len(), comps.len(), luas.len(), bak)
            } else {
                (0, 0, 0, false)
            };
            Ok(json!({
                "ok": true,
                "mcp_version": env!("CARGO_PKG_VERSION"),
                "game_dir": gdir.as_ref().map(|p| p.to_string_lossy().to_string()),
                "has_backup": has_bak,
                "known_game_dirs": cfg.known_game_dirs,
                "index": { "catalog": catalog_n, "components": comp_n, "lua_scripts": lua_n },
                "profile_path": profile_path().map(|p| p.to_string_lossy().to_string()),
                "profile_summary": prof.summary(),
                "gui_bridge_online": bridge.is_some(),
                "gui_bridge": bridge
            }))
        }
        "ctw_ui_map" => {
            let pages: Vec<Value> = PAGES
                .iter()
                .map(|m| {
                    json!({
                        "ref": m.ref_id,
                        "page_key": m.page_key,
                        "title": m.title,
                        "ui_loc": m.ui_loc,
                        "logic_loc": m.logic_loc,
                        "data_files": m.data_files
                    })
                })
                .collect();
            Ok(json!({ "ok": true, "pages": pages }))
        }
        "ctw_search" => {
            let gdir = resolve_game_dir(args)?;
            let query = args
                .get("query")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase();
            let scope = args.get("scope").and_then(|v| v.as_str()).unwrap_or("item");
            let dlc_filter = args.get("dlc").and_then(|v| v.as_str()).unwrap_or("");
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20).clamp(1, 200) as usize;
            let lc = lang_col();
            match scope {
                "block" | "creature" => {
                    let kind = if scope == "creature" { DropKind::Creature } else { DropKind::Block };
                    let (targets, _, _) = load_or_build_drop_index(&gdir, lc, kind, false);
                    let hits: Vec<Value> = targets
                        .into_iter()
                        .filter(|t| {
                            query.is_empty()
                                || t.name.to_lowercase().contains(&query)
                                || t.display_name.to_lowercase().contains(&query)
                        })
                        .take(limit)
                        .map(|t| {
                            json!({
                                "name": t.name,
                                "display_name": t.display_name,
                                "file": t.file_name,
                                "extract": t.extract,
                                "is_subpart": t.is_subpart,
                                "drops": t.items
                            })
                        })
                        .collect();
                    Ok(json!({ "ok": true, "scope": scope, "count": hits.len(), "results": hits }))
                }
                _ => {
                    let (cat, _, _, _, _) = load_or_build_core_index(&gdir, lc, false);
                    if !dlc_filter.is_empty() {
                        let mods = load_item_mods(&gdir, &cat);
                        let hits: Vec<Value> = mods
                            .into_iter()
                            .filter(|m| {
                                m.matches_dlc(dlc_filter)
                                    && (query.is_empty()
                                        || m.name.to_lowercase().contains(&query)
                                        || m.cn_name.to_lowercase().contains(&query))
                            })
                            .take(limit)
                            .map(|m| {
                                json!({
                                    "item_id": m.name,
                                    "cn_name": m.cn_name,
                                    "dlc": m.dlc,
                                    "file": m.file_name,
                                    "shop_count": m.shop_count,
                                    "shop_cost": m.shop_cost,
                                    "no_shop": m.is_no_shop()
                                })
                            })
                            .collect();
                        Ok(json!({ "ok": true, "scope": "item", "count": hits.len(), "results": hits }))
                    } else {
                        let hits: Vec<Value> = cat
                            .into_iter()
                            .filter(|e| {
                                query.is_empty()
                                    || e.item_id.to_lowercase().contains(&query)
                                    || e.cn_name.to_lowercase().contains(&query)
                            })
                            .take(limit)
                            .map(|e| {
                                json!({
                                    "item_id": e.item_id,
                                    "cn_name": e.cn_name,
                                    "category": e.category,
                                    "has_icon": e.icon_path.is_some()
                                })
                            })
                            .collect();
                        Ok(json!({ "ok": true, "scope": "item", "count": hits.len(), "results": hits }))
                    }
                }
            }
        }
        "ctw_get_worker_skills" => {
            let gdir = resolve_game_dir(args)?;
            let worker = read_worker(&gdir);
            let worker_orig = read_worker_backup(&gdir);
            let skills = read_skills(&gdir);
            let skills_orig = read_skills_backup(&gdir);
            Ok(json!({
                "ok": true,
                "worker": worker,
                "worker_orig": worker_orig,
                "worker_labels": WORKER_PARAMS.iter().map(|(k, l)| json!({"key": k, "label": l})).collect::<Vec<_>>(),
                "skills": skills,
                "skills_orig": skills_orig,
                "skill_labels": SKILL_KEYS.iter().map(|(k, l)| json!({"key": k, "label": l})).collect::<Vec<_>>(),
            }))
        }
        "ctw_set_worker_skills" => {
            let gdir = resolve_game_dir(args)?;
            let mut changed = Vec::new();
            if let Some(wobj) = args.get("worker").and_then(|v| v.as_object()) {
                let mut cur = read_worker(&gdir);
                for (k, v) in wobj {
                    let s = json_val_to_string(v);
                    if !s.is_empty() {
                        cur.insert(k.clone(), s);
                    }
                }
                save_worker(&gdir, &cur)?;
                changed.push(format!("worker ({} 项)", wobj.len()));
            }
            if let Some(sobj) = args.get("skills").and_then(|v| v.as_object()) {
                let mut cur = read_skills(&gdir);
                for (k, v) in sobj {
                    let s = json_val_to_string(v);
                    if !s.is_empty() {
                        cur.insert(k.clone(), s);
                    }
                }
                save_skills(&gdir, &cur)?;
                changed.push(format!("skills ({} 项)", sobj.len()));
            }
            if changed.is_empty() {
                return Err("请至少提供 worker 或 skills 参数".to_string());
            }
            let prof = capture_profile_from_game(&gdir);
            let _ = save_profile(&prof);
            notify_gui_reload("tweaker", &format!("MCP 已修改 {} 并同步方案", changed.join(" + ")));
            Ok(json!({
                "ok": true,
                "changed": changed,
                "worker": read_worker(&gdir),
                "skills": read_skills(&gdir),
                "profile_synced": true
            }))
        }
        "ctw_get_item_props" => {
            let gdir = resolve_game_dir(args)?;
            let id_q = args.get("item_id").and_then(|v| v.as_str()).unwrap_or("").trim();
            let (cat, _, _, _, _) = load_or_build_core_index(&gdir, lang_col(), false);
            let mods = load_item_mods(&gdir, &cat);
            let m = find_item_mod(&mods, id_q)
                .ok_or_else(|| format!("未找到物品: {id_q}"))?;
            Ok(json!({
                "ok": true,
                "item_id": m.name,
                "cn_name": m.cn_name,
                "file": m.file_name,
                "dlc": m.dlc,
                "map_tags": m.map_tags,
                "attack": m.prop_get("attack"),
                "speed": m.prop_get("speed"),
                "build": m.prop_get("build"),
                "get_healt": m.prop_get("get_healt"),
                "regen_healt": m.prop_get("regen_healt"),
                "generate_mana": m.prop_get("generate_mana"),
                "mana": m.prop_get("mana"),
                "armor": m.prop_get("armor"),
                "shop_count": m.shop_count,
                "shop_cost": m.shop_cost,
                "no_shop": m.is_no_shop(),
                "properties": m.properties
            }))
        }
        "ctw_set_item_props" => {
            let gdir = resolve_game_dir(args)?;
            let id_q = args.get("item_id").and_then(|v| v.as_str()).unwrap_or("").trim();
            let (cat, _, _, _, _) = load_or_build_core_index(&gdir, lang_col(), false);
            let mods = load_item_mods(&gdir, &cat);
            let mut m = find_item_mod(&mods, id_q)
                .ok_or_else(|| format!("未找到物品: {id_q}"))?
                .clone();

            if args.get("restore_orig").and_then(|v| v.as_bool()).unwrap_or(false) {
                let restored = restore_single_item_from_backup(&gdir, &m)?;
                notify_gui_reload("items", &format!("MCP 已恢复物品原版: {}", restored.cn_name));
                return Ok(json!({
                    "ok": true,
                    "restored": true,
                    "item_id": restored.name,
                    "cn_name": restored.cn_name,
                    "properties": restored.properties
                }));
            }

            for key in ["attack", "speed", "build", "get_healt", "regen_healt", "generate_mana", "mana", "armor"] {
                if let Some(v) = args.get(key) {
                    m.set_prop_kv(key, &json_val_to_string(v));
                }
            }
            if let Some(v) = args.get("shop_count") {
                m.shop_count = json_val_to_string(v);
            }
            if let Some(v) = args.get("shop_cost") {
                m.shop_cost = json_val_to_string(v);
            }
            if let Some(ns) = args.get("no_shop").and_then(|v| v.as_bool()) {
                m.set_no_shop(ns);
            }
            save_item_mod(&gdir, &m)?;
            notify_gui_reload("items", &format!("MCP 已修改物品属性: {} ({})", m.cn_name, m.name));
            Ok(json!({
                "ok": true,
                "item_id": m.name,
                "cn_name": m.cn_name,
                "file": m.file_name,
                "attack": m.prop_get("attack"),
                "speed": m.prop_get("speed"),
                "build": m.prop_get("build"),
                "get_healt": m.prop_get("get_healt"),
                "regen_healt": m.prop_get("regen_healt"),
                "generate_mana": m.prop_get("generate_mana"),
                "mana": m.prop_get("mana"),
                "armor": m.prop_get("armor"),
                "shop_count": m.shop_count,
                "shop_cost": m.shop_cost,
                "no_shop": m.is_no_shop(),
                "properties": m.properties
            }))
        }
        "ctw_get_drops" => {
            let gdir = resolve_game_dir(args)?;
            let kind = parse_drop_kind(args.get("kind").and_then(|v| v.as_str()));
            let q = args.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
            let (targets, _, _) = load_or_build_drop_index(&gdir, lang_col(), kind, false);
            let t = find_drop_target(&targets, q)
                .ok_or_else(|| format!("未找到掉落目标: {q}"))?;
            Ok(json!({
                "ok": true,
                "name": t.name,
                "display_name": t.display_name,
                "file": t.file_name,
                "extract": t.extract,
                "items": t.items
            }))
        }
        "ctw_set_drops" => {
            let gdir = resolve_game_dir(args)?;
            let kind = parse_drop_kind(args.get("kind").and_then(|v| v.as_str()));
            let q = args.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
            let (targets, _, _) = load_or_build_drop_index(&gdir, lang_col(), kind, false);
            let mut t = find_drop_target(&targets, q)
                .ok_or_else(|| format!("未找到掉落目标: {q}"))?
                .clone();

            if let Some(ext) = args.get("extract") {
                t.extract = json_val_to_string(ext);
            }
            if let Some(arr) = args.get("items").and_then(|v| v.as_array()) {
                let mut new_items = Vec::new();
                for obj in arr {
                    let Some(item_id) = obj.get("item").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let count = obj.get("count").and_then(|v| v.as_u64()).unwrap_or(1).max(1) as u32;
                    let prob = obj.get("prob").and_then(|v| v.as_u64()).unwrap_or(100).clamp(1, 100) as u32;
                    new_items.push(DropItem {
                        item: item_id.trim().to_string(),
                        count,
                        prob,
                    });
                }
                t.items = new_items;
            }
            save_drop_target(&gdir, &t)?;
            notify_gui_reload("drops", &format!("MCP 已修改掉落: {} ({})", t.display_name, t.name));
            Ok(json!({
                "ok": true,
                "name": t.name,
                "display_name": t.display_name,
                "file": t.file_name,
                "extract": t.extract,
                "items": t.items
            }))
        }
        "ctw_resource_bind" => {
            let gdir = resolve_game_dir(args)?;
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("list");
            if action == "restore" {
                restore_resource_bind(&gdir)?;
                notify_gui_reload("items", "MCP 已还原 resource_bind.xml");
                return Ok(json!({ "ok": true, "action": "restore" }));
            }
            let (cat, _, _, _, _) = load_or_build_core_index(&gdir, lang_col(), false);
            let mut entries = load_bind_entries(&gdir, &cat);
            match action {
                "safe_unlock" => {
                    let (unlocked, skipped) = safe_unlock_binds(&mut entries);
                    save_bind_entries(&gdir, &entries)?;
                    notify_gui_reload("items", &format!("MCP 安全全图解锁 {unlocked} 条（跳过冲突 {skipped} 条）"));
                    Ok(json!({ "ok": true, "unlocked": unlocked, "skipped_conflicts": skipped }))
                }
                "force_unlock_all" => {
                    let unlocked = force_unlock_all_binds(&mut entries);
                    save_bind_entries(&gdir, &entries)?;
                    notify_gui_reload("items", &format!("MCP 一键全开 resource_bind ({unlocked} 条)"));
                    Ok(json!({ "ok": true, "unlocked": unlocked }))
                }
                "unlock_map" => {
                    let mk = args.get("map_key").and_then(|v| v.as_str()).unwrap_or("").trim();
                    if mk.is_empty() {
                        return Err("unlock_map 需要 map_key 参数".to_string());
                    }
                    let (unlocked, skipped) = unlock_binds_for_map(&mut entries, mk);
                    save_bind_entries(&gdir, &entries)?;
                    notify_gui_reload("items", &format!("MCP 已解锁地图 {mk}: {unlocked} 条"));
                    Ok(json!({ "ok": true, "map_key": mk, "unlocked": unlocked, "skipped_conflicts": skipped }))
                }
                "set" => {
                    let res = args.get("res").and_then(|v| v.as_str()).unwrap_or("").trim();
                    let mk = args.get("map_key").and_then(|v| v.as_str()).unwrap_or("all").trim();
                    let val = args.get("value").and_then(|v| v.as_bool()).unwrap_or(true);
                    let mut hit = false;
                    for e in &mut entries {
                        if e.res.eq_ignore_ascii_case(res) {
                            hit = true;
                            if let Some((_, bv)) = e.attrs.iter_mut().find(|(k, _)| k == mk) {
                                *bv = val;
                            } else {
                                e.attrs.push((mk.to_string(), val));
                            }
                        }
                    }
                    if !hit {
                        return Err(format!("未在 resource_bind.xml 找到资源: {res}"));
                    }
                    save_bind_entries(&gdir, &entries)?;
                    notify_gui_reload("items", &format!("MCP 已设置绑定 {res}.{mk}={val}"));
                    Ok(json!({ "ok": true, "res": res, "map_key": mk, "value": val }))
                }
                _ => {
                    let filter = args.get("res").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                    let only_conf = args.get("only_conflicts").and_then(|v| v.as_bool()).unwrap_or(false);
                    let list: Vec<Value> = entries
                        .into_iter()
                        .filter(|e| {
                            (!only_conf || !e.conflict_note.is_empty())
                                && (filter.is_empty()
                                    || e.res.to_lowercase().contains(&filter)
                                    || e.cn_name.to_lowercase().contains(&filter))
                        })
                        .take(80)
                        .map(|e| {
                            json!({
                                "res": e.res,
                                "cn_name": e.cn_name,
                                "conflict_note": e.conflict_note,
                                "attrs": e.attrs.into_iter().collect::<HashMap<_, _>>()
                            })
                        })
                        .collect();
                    Ok(json!({ "ok": true, "count": list.len(), "entries": list }))
                }
            }
        }
        "ctw_tech_params" => {
            let gdir = resolve_game_dir(args)?;
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("read");
            let mut tp = read_tech_params(&gdir);
            if action == "set" {
                if let Some(v) = args.get("v2_base_procent") {
                    tp.v2_base_procent = json_val_to_string(v);
                }
                if let Some(v) = args.get("diamond_tech_cost") {
                    tp.diamond_tech_cost = json_val_to_string(v);
                }
                if let Some(v) = args.get("book_ratio_all") {
                    let r = json_val_to_string(v);
                    for (_, _, ratio) in &mut tp.book_ratios {
                        *ratio = r.clone();
                    }
                }
                save_tech_params(&gdir, &tp)?;
                let prof = capture_profile_from_game(&gdir);
                let _ = save_profile(&prof);
                notify_gui_reload("tweaker", "MCP 已修改科技树参数");
            }
            Ok(json!({ "ok": true, "tech_params": tp }))
        }
        "ctw_levels_and_world" => {
            let gdir = resolve_game_dir(args)?;
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("read");
            match action {
                "set_exp" => {
                    let mut cur = read_exp(&gdir);
                    if let Some(obj) = args.get("exp").and_then(|v| v.as_object()) {
                        for (k, v) in obj {
                            if let Some(sub) = v.as_object() {
                                let val = sub.get("value").map(json_val_to_string).unwrap_or_else(|| {
                                    cur.get(k).map(|x| x.0.clone()).unwrap_or_default()
                                });
                                let coef = sub.get("coef").map(json_val_to_string).unwrap_or_else(|| {
                                    cur.get(k).map(|x| x.1.clone()).unwrap_or_else(|| "1".to_string())
                                });
                                cur.insert(k.clone(), (val, coef));
                            } else {
                                let coef = cur.get(k).map(|x| x.1.clone()).unwrap_or_else(|| "1".to_string());
                                cur.insert(k.clone(), (json_val_to_string(v), coef));
                            }
                        }
                    }
                    save_exp(&gdir, &cur)?;
                    notify_gui_reload("tweaker", "MCP 已修改行为经验 exp.xml");
                    Ok(json!({ "ok": true, "exp": cur }))
                }
                "append_levels" => {
                    let mut rows = read_levels(&gdir);
                    let count = args.get("count").and_then(|v| v.as_u64()).unwrap_or(5).clamp(1, 100) as u32;
                    let coef = args.get("coef").and_then(|v| v.as_str()).unwrap_or("2");
                    let mode = args.get("mode").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
                    let param = args.get("param").and_then(|v| v.as_f64()).unwrap_or(1.15);
                    let before = rows.len();
                    append_levels_strict(&mut rows, count, coef, mode, param);
                    save_levels(&gdir, &rows)?;
                    notify_gui_reload("tweaker", &format!("MCP 已追加 {count} 级等级表（当前 {} 级）", rows.len()));
                    Ok(json!({
                        "ok": true,
                        "before_count": before,
                        "after_count": rows.len(),
                        "appended": &rows[before..]
                    }))
                }
                "set_world" => {
                    let mut cur = read_world(&gdir);
                    if let Some(obj) = args.get("world").and_then(|v| v.as_object()) {
                        for (k, v) in obj {
                            cur.insert(k.clone(), json_val_to_string(v));
                        }
                    }
                    save_world(&gdir, &cur)?;
                    notify_gui_reload("tweaker", "MCP 已修改世界参数 world.xml");
                    Ok(json!({ "ok": true, "world": cur }))
                }
                _ => {
                    let lv = read_levels(&gdir);
                    Ok(json!({
                        "ok": true,
                        "exp": read_exp(&gdir),
                        "level_count": lv.len(),
                        "last_10_levels": lv.iter().rev().take(10).rev().collect::<Vec<_>>(),
                        "world": read_world(&gdir),
                        "world_labels": WORLD_PARAMS.iter().map(|(k, l)| json!({"key": k, "label": l})).collect::<Vec<_>>()
                    }))
                }
            }
        }
        "ctw_save_inventory" => {
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("list");
            match action {
                "list" => {
                    let saves: Vec<Value> = scan_save_files()
                        .into_iter()
                        .map(|s| {
                            json!({
                                "path": s.path.to_string_lossy().to_string(),
                                "slot": s.slot_name,
                                "level": s.level_cn,
                                "nonzero_count": s.nonzero_count,
                                "has_orig_backup": s.has_orig_backup,
                                "display": s.display_text()
                            })
                        })
                        .collect();
                    Ok(json!({ "ok": true, "saves": saves }))
                }
                "restore" => {
                    let sp = resolve_save_path(args)?;
                    let ok = restore_save_backup(&sp)?;
                    notify_gui_reload("saves", "MCP 已从备份还原存档");
                    Ok(json!({ "ok": true, "restored": ok, "save_path": sp.to_string_lossy().to_string() }))
                }
                "set" => {
                    let sp = resolve_save_path(args)?;
                    let obj = args
                        .get("updates")
                        .and_then(|v| v.as_object())
                        .ok_or_else(|| "action=set 需要 updates 对象 {item_id: count}".to_string())?;
                    let mut map = HashMap::new();
                    for (k, v) in obj {
                        let cnt = v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0) as u32;
                        map.insert(k.clone(), cnt);
                    }
                    let changed = save_inventory_changes(&sp, &map)?;
                    notify_gui_reload("saves", &format!("MCP 已修改存档库存 {changed} 项"));
                    Ok(json!({ "ok": true, "save_path": sp.to_string_lossy().to_string(), "changed": changed }))
                }
                _ => {
                    let sp = resolve_save_path(args)?;
                    let (info, recs) = parse_save_inventory(&sp)?;
                    let only_owned = args.get("only_owned").and_then(|v| v.as_bool()).unwrap_or(true);
                    let search = args.get("search").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(80).clamp(1, 500) as usize;
                    let name_map = resolve_item_cn_map(args);
                    let items: Vec<Value> = recs
                        .into_iter()
                        .filter(|r| (!only_owned || r.count > 0))
                        .filter(|r| {
                            if search.is_empty() {
                                return true;
                            }
                            let cn = name_map.get(&r.item_id).map(|s| s.to_lowercase()).unwrap_or_default();
                            r.item_id.to_lowercase().contains(&search) || cn.contains(&search)
                        })
                        .take(limit)
                        .map(|r| {
                            json!({
                                "item_id": r.item_id,
                                "cn_name": name_map.get(&r.item_id).cloned().unwrap_or_default(),
                                "count": r.count
                            })
                        })
                        .collect();
                    Ok(json!({
                        "ok": true,
                        "save": info.display_text(),
                        "path": sp.to_string_lossy().to_string(),
                        "returned": items.len(),
                        "items": items
                    }))
                }
            }
        }
        "ctw_save_dwarves" => {
            let sp = resolve_save_path(args)?;
            let dwarves = parse_save_dwarves(&sp)?;
            let list: Vec<Value> = dwarves
                .into_iter()
                .map(|d| {
                    json!({
                        "index": d.index,
                        "type": d.creature_type,
                        "gender": d.gender_cn,
                        "hp": d.hp,
                        "satiety": d.satiety,
                        "slots_primary": d.slots_primary,
                        "slots_secondary": d.slots_secondary,
                        "skills": d.skills
                    })
                })
                .collect();
            Ok(json!({ "ok": true, "save_path": sp.to_string_lossy().to_string(), "count": list.len(), "dwarves": list }))
        }
        "ctw_profile" => {
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("get");
            match action {
                "capture" => {
                    let gdir = resolve_game_dir(args)?;
                    let p = capture_profile_from_game(&gdir);
                    save_profile(&p)?;
                    notify_gui_reload("profile", "MCP 已保存当前游戏配置为我的方案");
                    Ok(json!({ "ok": true, "summary": p.summary(), "profile_path": profile_path().map(|x| x.to_string_lossy().to_string()) }))
                }
                "apply" => {
                    let gdir = resolve_game_dir(args)?;
                    let p = load_profile();
                    let logs = apply_profile_to_game(&gdir, &p)?;
                    notify_gui_reload("tweaker", "MCP 已一键套用我的方案");
                    Ok(json!({ "ok": true, "logs": logs }))
                }
                "restore_all" => {
                    let gdir = resolve_game_dir(args)?;
                    let mut logs = Vec::new();
                    let ok = restore_all_backups(&gdir, &mut logs)?;
                    notify_gui_reload("all", "MCP 已从备份还原原版游戏文件");
                    Ok(json!({ "ok": true, "restored": ok, "logs": logs }))
                }
                _ => {
                    let p = load_profile();
                    Ok(json!({
                        "ok": true,
                        "profile_path": profile_path().map(|x| x.to_string_lossy().to_string()),
                        "summary": p.summary(),
                        "is_empty": p.is_empty(),
                        "profile": p
                    }))
                }
            }
        }
        "ctw_magic" => {
            let gdir = resolve_game_dir(args)?;
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("read");
            if action == "restore_orig" {
                let (n, wvals) = restore_magic_from_backup(&gdir)?;
                notify_gui_reload("tweaker", &format!("MCP 已恢复魔法原版（{n} 项法术）"));
                return Ok(json!({ "ok": true, "restored_spells": n, "world": wvals }));
            }
            if action == "set" {
                let mut w_sub = HashMap::new();
                if let Some(v) = args.get("mana_restore_time") {
                    w_sub.insert("ManaRestoreTime".to_string(), json_val_to_string(v));
                }
                if let Some(v) = args.get("portal_time") {
                    w_sub.insert("DefaultMagicPortalTime".to_string(), json_val_to_string(v));
                }
                if !w_sub.is_empty() {
                    save_world(&gdir, &w_sub)?;
                }
                let mut spells = read_magic_spells(&gdir);
                let mut touch = false;
                if let Some(ac) = args.get("all_cost") {
                    let cost = json_val_to_string(ac);
                    for s in &mut spells {
                        s.use_mana = cost.clone();
                    }
                    touch = true;
                }
                if let Some(arr) = args.get("spells").and_then(|v| v.as_array()) {
                    for obj in arr {
                        let Some(nm) = obj.get("name").and_then(|v| v.as_str()) else { continue };
                        if let Some(sp) = spells.iter_mut().find(|s| s.name.eq_ignore_ascii_case(nm) || s.cn_name == nm) {
                            if let Some(v) = obj.get("use_mana") { sp.use_mana = json_val_to_string(v); }
                            if let Some(v) = obj.get("radius") { sp.radius = json_val_to_string(v); }
                            if let Some(v) = obj.get("time") { sp.time = json_val_to_string(v); }
                            if let Some(v) = obj.get("count") { sp.count = json_val_to_string(v); }
                            if let Some(v) = obj.get("power_val") { sp.power_val = json_val_to_string(v); }
                            touch = true;
                        }
                    }
                }
                let updated = if touch { save_magic_spells(&gdir, &spells)? } else { 0 };
                notify_gui_reload("tweaker", &format!("MCP 已更新魔法与回蓝（{updated} 项法术）"));
            }
            let w = read_world(&gdir);
            Ok(json!({
                "ok": true,
                "mana_restore_time": w.get("ManaRestoreTime"),
                "portal_time": w.get("DefaultMagicPortalTime"),
                "spells": read_magic_spells(&gdir),
                "spells_orig": read_magic_spells_backup(&gdir)
            }))
        }
        "ctw_ui_control" => {
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("state");
            let space = args.get("space").and_then(|v| v.as_str()).unwrap_or("user");
            match action {
                "start_qa" => {
                    let off = args.get("offscreen").and_then(|v| v.as_bool()).unwrap_or(false);
                    start_qa_instance(off)
                }
                "close_qa" => http_bridge_request_space("qa", "POST", "/rpc", Some(&json!({ "action": "close" }))),
                "state" => http_bridge_request_space(space, "GET", "/state", None),
                _ => http_bridge_request_space(space, "POST", "/rpc", Some(args)),
            }
        }
        _ => Err(format!("未知工具: {name}")),
    }
}

fn json_val_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

fn find_item_mod<'a>(mods: &'a [ctw_core::items_mod::ItemModEntry], q: &str) -> Option<&'a ctw_core::items_mod::ItemModEntry> {
    let ql = q.to_lowercase();
    mods.iter()
        .find(|m| m.name.eq_ignore_ascii_case(q))
        .or_else(|| mods.iter().find(|m| m.cn_name == q))
        .or_else(|| mods.iter().find(|m| m.name.to_lowercase().contains(&ql) || m.cn_name.to_lowercase().contains(&ql)))
}

fn find_drop_target<'a>(targets: &'a [ctw_core::drops::DropTarget], q: &str) -> Option<&'a ctw_core::drops::DropTarget> {
    let ql = q.to_lowercase();
    targets
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case(q) && !t.is_subpart)
        .or_else(|| targets.iter().find(|t| t.name.eq_ignore_ascii_case(q)))
        .or_else(|| targets.iter().find(|t| t.display_name == q))
        .or_else(|| targets.iter().find(|t| t.name.to_lowercase().contains(&ql) || t.display_name.to_lowercase().contains(&ql)))
}

fn resolve_item_cn_map(args: &Value) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Ok(gdir) = resolve_game_dir(args) {
        let (cat, _, _, _, _) = load_or_build_core_index(&gdir, lang_col(), false);
        for e in cat {
            map.insert(e.item_id, e.cn_name);
        }
    }
    map
}

fn handle_request(req: &Value) -> Option<Value> {
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let id = req.get("id").cloned();

    // Notifications have no id or start with notifications/
    if method.starts_with("notifications/") || id.is_none() {
        return None;
    }
    let id_val = id.unwrap();

    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {
                "tools": { "listChanged": false }
            },
            "serverInfo": {
                "name": "ctw-mcp",
                "version": env!("CARGO_PKG_VERSION")
            },
            "instructions": "CTW-ZHRust 通用 MCP 服务：支持直接安全修改《打造世界》XML/存档（自动备份）及联动正在运行的 CTW-ZHRust 窗口（ctw_ui_control）。建议先调用 ctw_status 确认游戏目录与桥接状态。"
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "resources/list" => Ok(json!({ "resources": [] })),
        "prompts/list" => Ok(json!({ "prompts": [] })),
        "tools/call" => {
            let params = req.get("params").cloned().unwrap_or(json!({}));
            let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            match call_tool(tool_name, &args) {
                Ok(data) => Ok(json!({
                    "content": [{
                        "type": "text",
                        "text": serde_json::to_string_pretty(&data).unwrap_or_else(|_| data.to_string())
                    }],
                    "isError": false
                })),
                Err(err) => Ok(json!({
                    "content": [{
                        "type": "text",
                        "text": err
                    }],
                    "isError": true
                })),
            }
        }
        _ => Err((-32601, format!("Method not found: {method}"))),
    };

    Some(match result {
        Ok(res) => json!({ "jsonrpc": "2.0", "id": id_val, "result": res }),
        Err((code, msg)) => json!({ "jsonrpc": "2.0", "id": id_val, "error": { "code": code, "message": msg } }),
    })
}

fn main() {
    let stdin = io::stdin();
    let mut reader = BufReader::new(stdin);
    let mut stdout = io::stdout();

    loop {
        match read_message(&mut reader) {
            Ok(Some((framing, req))) => {
                if let Some(resp) = handle_request(&req) {
                    if let Err(e) = write_message(&mut stdout, framing, &resp) {
                        eprintln!("ctw-mcp write error: {e}");
                        break;
                    }
                }
            }
            Ok(None) => break,
            Err(e) => {
                eprintln!("ctw-mcp read error: {e}");
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                });
                let _ = write_message(&mut stdout, Framing::Line, &err_resp);
            }
        }
    }
}
