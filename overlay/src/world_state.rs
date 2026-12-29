//! 按需只读 WorldState 采集器（严格只读，零内存写入，零新依赖，纯 i686 FFI）。
//! 偏移依据：CraftWorld_steam.pdb (MSF 7.00 TPI+DBI) 与 CraftWorld.exe 字节核实。
//! 仅在用户主动触发 AskAi / AskScreen / VoiceStopAsk 时于渲染线程抓一次紧凑 JSON（<=32KB）；
//! 顶部悬停条通过 capture_hover_summary() 以 100ms 间隔轻量刷新。

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::size_of;

use windows_sys::Win32::System::LibraryLoader::GetModuleHandleA;

use crate::ai_bridge::{json_escape, map_drops_json_rows};
use crate::game_api::read_daytime;

const MAX_WORLD_STATE_BYTES: usize = 32 * 1024;
const MAX_WORLD_DIM: i32 = 4096;
const MAX_BLOCK_TYPES: usize = 8192;
const MAX_ITEM_ENTITIES: usize = 4000;
const MAX_VIEWPORT_ITEMS: usize = 48;
const MAX_WORKERS: usize = 64;
const MAX_CREATURES: usize = 256;
const MAX_RESOURCES: usize = 4096;
const MAX_DROPS: usize = 8192;
const MAX_BLOCK_SCAN_CELLS: usize = 1_000_000;
const MAX_PLACED_DOOR_KINDS: usize = 16;

// Byte-verified RVAs (CraftWorld.exe PE32 x86)
const RVA_WORLD_PTR_GLOBAL: usize = 0x00EB_2650;
const RVA_AI_MANAGER_PTR_GLOBAL: usize = 0x00E9_054C;
const RVA_MONSTERS_PTR_GLOBAL: usize = 0x00E9_0D18;
const RVA_WORLD_GET_RES_COUNT: usize = 0x0089_98E0;
const RVA_CRYPTED_F32_GET: usize = 0x0021_A580;

// MonstersWaves（尸潮/怪物波次管理器，PDB: IInstance<MonstersWaves>::m_SelfInstance）
// 符号 RVA 0xE95980（= CraftWorld.exe 内绝对址 0x1295980，与构造/析构引用一致）存指针。
// 字段（PDB TPI size 0x80 类布局，SaveState 0x5E6750 / LoadState 0x5E5210 / RefreshWaveTimer
// 0x5E6660 / GetTimer 0x5E4660 / ChangeTime 0x5E3320 多处字节核实）：
//   +0x1C u8   m_enabled       本轮尸潮是否启用
//   +0x20 i32  m_state         WaveState 枚举：0=WS_WAIT 1=WS_ACTION 2=WS_FALLBACK 3=WS_PORTALING
//   +0x24 f32  m_waveTime      当前倒计时剩余秒数（RefreshWaveTimer 用 [esi+0x24] 直接当秒显示；
//                              GetTimer 返回下一次 wave 的完整秒数并写入 +0x24/+0x28）
//   +0x28 f32  m_waveTimeMax   本轮/下次倒计时总秒数（Begin 把 GetTimer 结果同时写 +0x24 与 +0x28）
//   +0x2C i32  m_spawnTasks.begin 等（与 m_oldTimer 0x60 / m_lastWaveMonstersCount 0x64 等无关）
// PDB 中该类的 m_timer(0x24 旧名) 就是 m_waveTime，并没有单独的「第 N 波」整数：波次序号
// 在别处（TMP_MonstersWaves 子类 / 任务计数），本采集器不猜。
const RVA_MONSTERS_WAVES_PTR_GLOBAL: usize = 0x00E9_5980;
const OFF_MW_ENABLED: usize = 0x1C;
const OFF_MW_STATE: usize = 0x20;
const OFF_MW_WAVE_TIME: usize = 0x24;
const OFF_MW_WAVE_TIME_MAX: usize = 0x28;
const MW_STATE_WAIT: i32 = 0;
const MW_STATE_ACTION: i32 = 1;
const MW_STATE_FALLBACK: i32 = 2;
const MW_STATE_PORTALING: i32 = 3;

// World offsets
const OFF_WORLD_RES_BEGIN: usize = 0x1C;
const OFF_WORLD_RES_END: usize = 0x20;
const OFF_WORLD_BLOCK_TYPES_BEGIN: usize = 0xE4;
const OFF_WORLD_BLOCK_TYPES_END: usize = 0xE8;
const OFF_WORLD_ITEM_ENTITIES_BEGIN: usize = 0x194;
const OFF_WORLD_ITEM_ENTITIES_END: usize = 0x198;
const OFF_WORLD_DYNAMIC_BEGIN: usize = 0x188;
const OFF_WORLD_DYNAMIC_END: usize = 0x18C;
const OFF_WORLD_MOUSE_X: usize = 0x240;
const OFF_WORLD_MOUSE_Y: usize = 0x244;
const OFF_WORLD_BLOCKS: usize = 0x468;
const OFF_WORLD_VIEW_POS_X: usize = 0x46C;
const OFF_WORLD_VIEW_POS_Y: usize = 0x470;
const OFF_WORLD_VIEW_SIZE_SCALED_X: usize = 0x460;
const OFF_WORLD_VIEW_SIZE_SCALED_Y: usize = 0x464;
const OFF_WORLD_SIZE_X: usize = 0x47C;
const OFF_WORLD_SIZE_Y: usize = 0x480;
const OFF_WORLD_BLOCK_SIZE: usize = 0x488;
const OFF_WORLD_BLOCK_SIZE_SCALED: usize = 0x48C;

// Block (0x20 bytes) & BlockType
const BLOCK_STRIDE: usize = 0x20;
const OFF_BLOCK_FRONT: usize = 0x00;
const OFF_BLOCK_BACK: usize = 0x02;
const OFF_BLOCK_BG: usize = 0x04;
const OFF_BLOCK_TYPE_NAME_STR: usize = 0x84; // iqHashStringBase<32>(+0x80) -> BaseString(+0x04)

// CraftResource
const CRAFT_RES_STRIDE: usize = 0x298;
const OFF_RES_FLAGS: usize = 0x40;
const FLAG_RES_SKIP: u32 = 0x0200_0000;
const OFF_RES_NAME_STR: usize = 0x5C; // PDB: CraftResource.Name(+0x58) -> BaseString(+0x04)
const OFF_RES_NAME_STR_FALLBACK: usize = 0x04; // game_api.rs verified fallback

// ItemEntity / Transform / Item
// Byte-verified (CraftWorld.exe): Transform::SetPositionCell (0x7C9E80) writes the int tile to
// positionCell +0x24/+0x28 and localPosition=(cell+0.5)*blockSize to +0x1C/+0x20, and never
// touches +0x14/+0x18 (the old wrong "cell" offsets). Transform::GetPosition (0x7C9770) only
// maintains world-pixel position +0x0C/+0x10 while parentDep(+0x08)!=0:
// position = parent.position(+0x0C) + parent.scale(+0x2C/+0x30) * local(+0x1C/+0x20).
const OFF_GO_TRANSFORM: usize = 0x28;
const OFF_GO_BBOX_POS_X: usize = 0x38;
const OFF_GO_BBOX_POS_Y: usize = 0x3C;
const OFF_TRANSFORM_PARENT_DEP: usize = 0x08;
const OFF_TRANSFORM_POS_X: usize = 0x0C;
const OFF_TRANSFORM_POS_Y: usize = 0x10;
const OFF_TRANSFORM_CELL_X: usize = 0x24;
const OFF_TRANSFORM_CELL_Y: usize = 0x28;
const OFF_TRANSFORM_LOCAL_POS_X: usize = 0x1C;
const OFF_TRANSFORM_LOCAL_POS_Y: usize = 0x20;
const OFF_ENTITY_PREV_POS_X: usize = 0xCC;
const OFF_ENTITY_PREV_POS_Y: usize = 0xD0;
const OFF_ENTITY_NEED_REMOVE: usize = 0xDC;
const OFF_IE_ITEM_PTR: usize = 0x164;
const OFF_IE_IS_HOVER: usize = 0x18E;
const OFF_IE_IS_SELECTED: usize = 0x18F;
const OFF_ITEM_NAME_STR: usize = 0x64; // iqHashStringBase<32>(+0x60) -> BaseString(+0x04)

// DynamicEntity（地上散落掉落物/动态实体，PDB TPI size 0x228；数组为 iqArray<Ref<DynamicEntity>>，
// 元素 4B 指针）：ResourceId +0x17C（World::CollectResourcesFromBlock 0x8877E0 字节核实），
// 收集条件同该函数：+0xD4 激活标志非零、+0x160 忙标志为零；Transform 在 GameObject 基类 +0x28。
const OFF_DE_RES_ID: usize = 0x17C;
const OFF_DE_ACTIVE: usize = 0xD4;
const OFF_DE_BUSY: usize = 0x160;

// AIManager / MonstersManager / AI / Worker / CharTask / Creature
const OFF_AI_WORKERS_BEGIN: usize = 0x40;
const OFF_AI_WORKERS_END: usize = 0x44;
const OFF_MM_CREATURES_BEGIN: usize = 0x0C;
const OFF_MM_CREATURES_END: usize = 0x10;
const OFF_AI_NAME_HASH_STR: usize = 0x158; // iqHashStringBase<32> -> BaseString(+0x15C)
const OFF_WORKER_HEALT_ENC: usize = 0x190;
const OFF_WORKER_SATIETY_ENC: usize = 0x1A4;
const OFF_WORKER_HEALT_MAX_ENC: usize = 0x1C0;
const OFF_AI_TASK_STATE: usize = 0x3F0;
const OFF_AI_CELL_X: usize = 0x410;
const OFF_AI_CELL_Y: usize = 0x414;
const OFF_AI_POS_X: usize = 0x428;
const OFF_AI_POS_Y: usize = 0x42C;
const OFF_AI_IS_DEATH: usize = 0x454;
const OFF_WORKER_TASK_REF: usize = 0x73C;
const OFF_WORKER_FUTURE_TASK_REF: usize = 0x744;
const OFF_CHARTASK_TYPE: usize = 0x40;

type GetResCountFn = unsafe extern "thiscall" fn(*const c_void, i32) -> i32;
type CryptedGetF32Fn = unsafe extern "thiscall" fn(*const c_void) -> f32;

const MEM_COMMIT: u32 = 0x1000;
const PAGE_NOACCESS: u32 = 0x01;
const PAGE_GUARD: u32 = 0x100;
const PAGE_READABLE_MASK: u32 = 0x02 | 0x04 | 0x08 | 0x20 | 0x40 | 0x80;

#[repr(C)]
struct MemoryBasicInformation {
    base_address: usize,
    allocation_base: usize,
    allocation_protect: u32,
    region_size: usize,
    state: u32,
    protect: u32,
    mtype: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn VirtualQuery(
        lp_address: *const c_void,
        lp_buffer: *mut MemoryBasicInformation,
        dw_length: usize,
    ) -> usize;
}

#[inline]
fn is_readable(addr: usize, len: usize) -> bool {
    if addr < 0x10000 || len == 0 {
        return false;
    }
    let Some(end) = addr.checked_add(len) else {
        return false;
    };
    let mut mbi = MemoryBasicInformation {
        base_address: 0,
        allocation_base: 0,
        allocation_protect: 0,
        region_size: 0,
        state: 0,
        protect: 0,
        mtype: 0,
    };
    let ok = unsafe {
        VirtualQuery(
            addr as *const c_void,
            &mut mbi,
            size_of::<MemoryBasicInformation>(),
        )
    };
    if ok == 0 {
        return false;
    }
    if (mbi.state & MEM_COMMIT) == 0 {
        return false;
    }
    if (mbi.protect & (PAGE_NOACCESS | PAGE_GUARD)) != 0 {
        return false;
    }
    if (mbi.protect & PAGE_READABLE_MASK) == 0 {
        return false;
    }
    let Some(reg_end) = mbi.base_address.checked_add(mbi.region_size) else {
        return false;
    };
    end <= reg_end
}

#[inline]
unsafe fn read_ptr(addr: usize) -> Option<usize> {
    if !is_readable(addr, size_of::<usize>()) {
        return None;
    }
    let v = *(addr as *const usize);
    if v < 0x10000 { None } else { Some(v) }
}

#[inline]
unsafe fn read_u8(addr: usize) -> Option<u8> {
    if !is_readable(addr, 1) {
        return None;
    }
    Some(*(addr as *const u8))
}

#[inline]
unsafe fn read_i16(addr: usize) -> Option<i16> {
    if !is_readable(addr, 2) {
        return None;
    }
    Some(*(addr as *const i16))
}

#[inline]
unsafe fn read_i32(addr: usize) -> Option<i32> {
    if !is_readable(addr, 4) {
        return None;
    }
    Some(*(addr as *const i32))
}

#[inline]
unsafe fn read_u32(addr: usize) -> Option<u32> {
    if !is_readable(addr, 4) {
        return None;
    }
    Some(*(addr as *const u32))
}

#[inline]
unsafe fn read_f32(addr: usize) -> Option<f32> {
    if !is_readable(addr, 4) {
        return None;
    }
    let v = *(addr as *const f32);
    if v.is_finite() { Some(v) } else { None }
}

unsafe fn read_msvc_string(addr: usize) -> Option<String> {
    if !is_readable(addr, 0x18) {
        return None;
    }
    let len = *((addr + 0x10) as *const usize);
    let cap = *((addr + 0x14) as *const usize);
    if len == 0 || len > 96 || cap < len || cap > 4096 {
        return None;
    }
    let ptr = if cap > 0x0F {
        let p = *(addr as *const usize);
        if p < 0x10000 || !is_readable(p, len) {
            return None;
        }
        p as *const u8
    } else {
        addr as *const u8
    };
    let slice = std::slice::from_raw_parts(ptr, len);
    let s = String::from_utf8_lossy(slice);
    let trimmed = s.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b >= 0x20 || b == b'\t') {
        return None;
    }
    Some(trimmed.to_string())
}

unsafe fn read_block_type_name(bt_begin: usize, bt_count: usize, id: i16) -> String {
    if id < 0 {
        return String::new();
    }
    let idx = id as usize;
    if idx >= bt_count {
        return String::new();
    }
    let Some(bt) = read_ptr(bt_begin + idx * 4) else {
        return String::new();
    };
    read_msvc_string(bt + OFF_BLOCK_TYPE_NAME_STR).unwrap_or_default()
}

unsafe fn read_vec_slice(begin_addr: usize, end_addr: usize, stride: usize, max_cnt: usize) -> Option<(usize, usize)> {
    let begin = read_ptr(begin_addr)?;
    let end = read_ptr(end_addr)?;
    if end < begin || stride == 0 {
        return None;
    }
    let count = (end - begin) / stride;
    if count > max_cnt {
        return None;
    }
    if count > 0 && !is_readable(begin, count.checked_mul(stride)?) {
        return None;
    }
    Some((begin, count))
}

unsafe fn read_vec_raw_count(begin_addr: usize, end_addr: usize, stride: usize) -> isize {
    let Some(begin) = read_ptr(begin_addr) else { return -1 };
    let Some(end) = read_ptr(end_addr) else { return -1 };
    if end < begin || stride == 0 {
        return -2;
    }
    ((end - begin) / stride) as isize
}

#[inline]
fn fmt_f1(v: f32) -> f32 {
    if v.is_finite() { (v * 10.0).round() / 10.0 } else { 0.0 }
}

/// 判断掉落条目是否只是「水」：water / Water / 水 / water_dirty 之类。水在游戏里长期
/// 以 DynamicEntity 留在 m_dynamicEntities，不应占 map_drops 槽位，也不应刷屏。
fn is_water_drop_name(name: &str) -> bool {
    let n = name.trim();
    if n.is_empty() {
        return false;
    }
    let lower = n.to_ascii_lowercase();
    lower == "water" || lower.starts_with("water") || n == "水" || n.starts_with("水")
}

unsafe fn read_hover_block(world: usize, w_x: i32, w_y: i32, tx: i32, ty: i32) -> (String, String, String, [i32; 3], usize) {
    let bt_slice = read_vec_slice(
        world + OFF_WORLD_BLOCK_TYPES_BEGIN,
        world + OFF_WORLD_BLOCK_TYPES_END,
        4,
        MAX_BLOCK_TYPES,
    );
    let bt_cnt = bt_slice.map(|(_, c)| c).unwrap_or(0);
    let mut front = String::new();
    let mut back = String::new();
    let mut bg = String::new();
    let mut ids = [-1i32, -1i32, -1i32];
    if tx >= 0 && ty >= 0 && tx < w_x && ty < w_y {
        if let (Some(blocks_ptr), Some((bt_begin, _))) = (read_ptr(world + OFF_WORLD_BLOCKS), bt_slice) {
            let idx = (ty as usize).checked_mul(w_x as usize).and_then(|v| v.checked_add(tx as usize));
            if let Some(cell_off) = idx.and_then(|v| v.checked_mul(BLOCK_STRIDE)) {
                let cell = blocks_ptr.checked_add(cell_off).unwrap_or(0);
                if is_readable(cell, BLOCK_STRIDE) {
                    if let Some(fid) = read_i16(cell + OFF_BLOCK_FRONT) {
                        ids[0] = fid as i32;
                        front = read_block_type_name(bt_begin, bt_cnt, fid);
                    }
                    if let Some(bid) = read_i16(cell + OFF_BLOCK_BACK) {
                        ids[1] = bid as i32;
                        back = read_block_type_name(bt_begin, bt_cnt, bid);
                    }
                    if let Some(gid) = read_i16(cell + OFF_BLOCK_BG) {
                        ids[2] = gid as i32;
                        bg = read_block_type_name(bt_begin, bt_cnt, gid);
                    }
                }
            }
        }
    }
    (front, back, bg, ids, bt_cnt)
}

fn is_door_block_name(name: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    if n.is_empty() {
        return false;
    }
    n.contains("door") || n.contains("hatch")
}

/// 只读扫描整张方块网格，统计已放置的门/舱门方块（front/back/bg 三层，同格同 id 去重）。
/// 返回 (JSON 行数组, 是否完成扫描)。世界过大或网格不可读时返回空并标记 false。
unsafe fn scan_placed_doors(
    world: usize,
    w_x: i32,
    w_y: i32,
    anchor_x: i32,
    anchor_y: i32,
) -> (Vec<String>, bool) {
    let bt_slice = read_vec_slice(
        world + OFF_WORLD_BLOCK_TYPES_BEGIN,
        world + OFF_WORLD_BLOCK_TYPES_END,
        4,
        MAX_BLOCK_TYPES,
    );
    let Some((bt_begin, bt_cnt)) = bt_slice else {
        return (Vec::new(), false);
    };
    let Some(blocks_ptr) = read_ptr(world + OFF_WORLD_BLOCKS) else {
        return (Vec::new(), false);
    };
    let cells = match (w_x as usize).checked_mul(w_y as usize) {
        Some(c) if c > 0 && c <= MAX_BLOCK_SCAN_CELLS => c,
        _ => return (Vec::new(), false),
    };
    let total_bytes = match cells.checked_mul(BLOCK_STRIDE) {
        Some(b) => b,
        None => return (Vec::new(), false),
    };
    if !is_readable(blocks_ptr, total_bytes) {
        return (Vec::new(), false);
    }
    let mut counts: HashMap<i16, (usize, i64, Vec<[i32; 2]>)> = HashMap::new();
    for y in 0..w_y {
        for x in 0..w_x {
            let idx = (y as usize) * (w_x as usize) + (x as usize);
            let cell = blocks_ptr + idx * BLOCK_STRIDE;
            let ids = [
                *((cell + OFF_BLOCK_FRONT) as *const i16),
                *((cell + OFF_BLOCK_BACK) as *const i16),
                *((cell + OFF_BLOCK_BG) as *const i16),
            ];
            let mut seen: [i16; 3] = [-1, -1, -1];
            let mut seen_n = 0usize;
            for id in ids {
                if id < 0 || seen[..seen_n].contains(&id) {
                    continue;
                }
                seen[seen_n] = id;
                seen_n += 1;
                let dx = (x - anchor_x) as i64;
                let dy = (y - anchor_y) as i64;
                let d2 = dx * dx + dy * dy;
                let entry = counts.entry(id).or_insert((0, i64::MAX, Vec::with_capacity(3)));
                entry.0 += 1;
                if d2 < entry.1 {
                    entry.1 = d2;
                }
                if entry.2.len() < 3 {
                    entry.2.push([x, y]);
                }
            }
        }
    }
    let mut doors: Vec<(i64, String, usize, Vec<[i32; 2]>)> = Vec::new();
    for (id, (cnt, d2, coords)) in counts {
        let name = read_block_type_name(bt_begin, bt_cnt, id);
        if is_door_block_name(&name) {
            doors.push((d2, name, cnt, coords));
        }
    }
    doors.sort_by_key(|t| t.0);
    let rows: Vec<String> = doors
        .into_iter()
        .take(MAX_PLACED_DOOR_KINDS)
        .map(|(_d2, nm, cnt, coords)| {
            let cs: Vec<String> = coords.iter().map(|c| format!("[{},{}]", c[0], c[1])).collect();
            format!(
                "{{\"name\":\"{}\",\"count\":{},\"coords\":[{}]}}",
                json_escape(&nm), cnt, cs.join(",")
            )
        })
        .collect();
    (rows, true)
}

/// Byte-verified from World::FromViewToWorld (RVA 0x00896ED0):
/// world_px = screen_pos / f - m_viewPosition(+0x46C/+0x470); the divisor constant is 1.0f and
/// the zoom factor f equals m_blockSizeScaled(+0x48C) / m_blockSize(+0x488) because the writer
/// at RVA 0x0089A4F2 stores +0x48C = (float)m_blockSize * f. Tile = floor(world_px / m_blockSize).
unsafe fn read_mouse_world_tile(world: usize) -> (i32, i32, i32, i32, f32, f32, f32, f32, f32, f32) {
    let mx = read_i32(world + OFF_WORLD_MOUSE_X).unwrap_or(0);
    let my = read_i32(world + OFF_WORLD_MOUSE_Y).unwrap_or(0);
    let view_x = read_f32(world + OFF_WORLD_VIEW_POS_X).unwrap_or(0.0);
    let view_y = read_f32(world + OFF_WORLD_VIEW_POS_Y).unwrap_or(0.0);
    let bs = read_i32(world + OFF_WORLD_BLOCK_SIZE).unwrap_or(60).max(1) as f32;
    let bss = read_f32(world + OFF_WORLD_BLOCK_SIZE_SCALED).unwrap_or(bs);
    let scale = if bss > 1.0 && (bss / bs).is_finite() { bss / bs } else { 1.0 };
    let world_px_x = (mx as f32) / scale - view_x;
    let world_px_y = (my as f32) / scale - view_y;
    let tx = (world_px_x / bs).floor() as i32;
    let ty = (world_px_y / bs).floor() as i32;
    (tx, ty, mx, my, view_x, view_y, bs, bss, world_px_x, world_px_y)
}

/// Byte-verified from Transform::SetPositionCell (0x7C9E80) & GetPosition (0x7C9770):
/// static ItemEntity (placed via SetPositionCell) keeps its exact tile in positionCell (+0x24/+0x28)
/// and world pixels in localPosition (+0x1C/+0x20) = (cell+0.5)*blockSize while position (+0x0C)
/// stays zero; moving / parented entities keep live world pixels in position (+0x0C).
unsafe fn read_item_entity_tile(ie: usize, bs: f32, w_x: i32, w_y: i32) -> Option<(i32, i32)> {
    let in_world = |cx: i32, cy: i32| cx >= 0 && cy >= 0 && cx < w_x && cy < w_y;
    if let Some(tr) = read_ptr(ie + OFF_GO_TRANSFORM) {
        let px = read_f32(tr + OFF_TRANSFORM_POS_X).unwrap_or(0.0);
        let py = read_f32(tr + OFF_TRANSFORM_POS_Y).unwrap_or(0.0);
        if px.abs() > 1.0 || py.abs() > 1.0 {
            let cx = (px / bs).floor() as i32;
            let cy = (py / bs).floor() as i32;
            if in_world(cx, cy) {
                return Some((cx, cy));
            }
        }
        if read_u8(tr + OFF_TRANSFORM_PARENT_DEP).unwrap_or(0) == 0 {
            let ccx = read_i32(tr + OFF_TRANSFORM_CELL_X).unwrap_or(-1);
            let ccy = read_i32(tr + OFF_TRANSFORM_CELL_Y).unwrap_or(-1);
            if (ccx != 0 || ccy != 0) && in_world(ccx, ccy) {
                return Some((ccx, ccy));
            }
            let lpx = read_f32(tr + OFF_TRANSFORM_LOCAL_POS_X).unwrap_or(0.0);
            let lpy = read_f32(tr + OFF_TRANSFORM_LOCAL_POS_Y).unwrap_or(0.0);
            if lpx.abs() > 1.0 || lpy.abs() > 1.0 {
                let cx = (lpx / bs).floor() as i32;
                let cy = (lpy / bs).floor() as i32;
                if in_world(cx, cy) {
                    return Some((cx, cy));
                }
            }
        }
    }
    let prev_x = read_f32(ie + OFF_ENTITY_PREV_POS_X).unwrap_or(0.0);
    let prev_y = read_f32(ie + OFF_ENTITY_PREV_POS_Y).unwrap_or(0.0);
    if prev_x.abs() > 1.0 || prev_y.abs() > 1.0 {
        let cx = (prev_x / bs).floor() as i32;
        let cy = (prev_y / bs).floor() as i32;
        if in_world(cx, cy) {
            return Some((cx, cy));
        }
    }
    let bb_x = read_f32(ie + OFF_GO_BBOX_POS_X).unwrap_or(0.0);
    let bb_y = read_f32(ie + OFF_GO_BBOX_POS_Y).unwrap_or(0.0);
    if bb_x.abs() > 1.0 || bb_y.abs() > 1.0 {
        let cx = (bb_x / bs).floor() as i32;
        let cy = (bb_y / bs).floor() as i32;
        if in_world(cx, cy) {
            return Some((cx, cy));
        }
    }
    None
}

/// 顶部悬停栏单段。`layers` 按层序拼起来：地标 → 方块 → 掉落 → 生物 → 矮人。
#[derive(Clone, Debug, Default)]
pub struct HoverLayers {
    /// 鼠标格方块名（front 优先，空则 back）
    pub block: Option<String>,
    /// 地标名（alien_capsule_broken 之类，来自方块类型名里带 landmark 语义的标识）
    pub landmark: Option<String>,
    /// 同格掉落物（非 water），按数量倒序，最多 4 种：("brains", 2)
    pub drops: Vec<(String, usize)>,
    /// 同格生物（非 worker），最多 3 种：("skeleton", 2)
    pub creatures: Vec<(String, usize)>,
    /// 同格矮人数
    pub workers: usize,
}

/// 把多层悬停信息拼成一行（纯函数，便于单测）。截断到 MAX_HOVER_CHARS 防撑破窗口。
pub fn build_hover_bar(layers: &HoverLayers, tx: i32, ty: i32) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(b) = layers.block.as_ref().filter(|s| !s.is_empty()) {
        parts.push(format!("方块:{}", crate::zh_names::zh_label(b)));
    }
    if let Some(l) = layers.landmark.as_ref().filter(|s| !s.is_empty()) {
        parts.push(format!("地标:{}", crate::zh_names::zh_label(l)));
    }
    if !layers.drops.is_empty() {
        let ds: Vec<String> = layers
            .drops
            .iter()
            .take(4)
            .map(|(n, c)| format!("{}×{}", crate::zh_names::zh_label(n), c))
            .collect();
        parts.push(format!("掉落:{}", ds.join(",")));
    }
    if !layers.creatures.is_empty() {
        let cs: Vec<String> = layers
            .creatures
            .iter()
            .take(3)
            .map(|(n, c)| format!("{}×{}", crate::zh_names::zh_label(n), c))
            .collect();
        parts.push(format!("生物:{}", cs.join(",")));
    }
    if layers.workers > 0 {
        parts.push(format!("矮人:{}", layers.workers));
    }
    if parts.is_empty() {
        parts.push("空".to_string());
    }
    let body = parts.join(" · ");
    let mut line = format!("悬停：{body} | 坐标 ({tx},{ty})");
    if line.chars().count() > MAX_HOVER_CHARS {
        let cut: String = line.chars().take(MAX_HOVER_CHARS - 1).collect();
        line = format!("{cut}…");
    }
    line
}

const MAX_HOVER_CHARS: usize = 160;

/// 轻量只读悬停摘要（供 AI 助手顶部每 100ms 刷新一次或按 V 锁定瞬间抓取）。
/// Phase 5：同格多层叠加（方块/地标/掉落/生物/矮人）而非单层最接近者。
pub fn capture_hover_summary() -> Option<String> {
    let base = unsafe { GetModuleHandleA(std::ptr::null()) as usize };
    if base < 0x10000 {
        return None;
    }
    unsafe {
        let world = read_ptr(base + RVA_WORLD_PTR_GLOBAL)?;
        let w_x = read_i32(world + OFF_WORLD_SIZE_X)?;
        let w_y = read_i32(world + OFF_WORLD_SIZE_Y)?;
        if w_x <= 0 || w_y <= 0 || w_x > MAX_WORLD_DIM || w_y > MAX_WORLD_DIM {
            return None;
        }
        let (tx, ty, _mx, _my, _vx, _vy, bs, _bss, _wpx, _wpy) = read_mouse_world_tile(world);

        let mut layers = HoverLayers::default();

        // 1. 鼠标格方块层：front / back（地标识别：名字里带 landmark/capsule 语义的另记）
        let (front, back, _bg, _ids, _bt_cnt) = read_hover_block(world, w_x, w_y, tx, ty);
        let block_label = if !front.is_empty() {
            front.clone()
        } else if !back.is_empty() {
            back.clone()
        } else {
            String::new()
        };
        if !block_label.is_empty() {
            if looks_like_landmark(&block_label) {
                layers.landmark = Some(block_label);
            } else {
                layers.block = Some(block_label);
            }
        }

        // 2. 同格掉落物（非 water），最多 4 种，按数量倒序
        if let Some((res_begin, res_cnt)) = read_vec_slice(
            world + OFF_WORLD_RES_BEGIN,
            world + OFF_WORLD_RES_END,
            CRAFT_RES_STRIDE,
            MAX_RESOURCES,
        ) {
            if let Some((dp_begin, dp_cnt)) = read_vec_slice(
                world + OFF_WORLD_DYNAMIC_BEGIN,
                world + OFF_WORLD_DYNAMIC_END,
                4,
                MAX_DROPS,
            ) {
                let mut drop_map: HashMap<String, usize> = HashMap::new();
                for i in 0..dp_cnt {
                    let Some(de) = read_ptr(dp_begin + i * 4) else { continue };
                    if read_u8(de + OFF_DE_ACTIVE).unwrap_or(0) == 0 {
                        continue;
                    }
                    if read_i32(de + OFF_DE_BUSY).unwrap_or(1) != 0 {
                        continue;
                    }
                    let Some(res_id) = read_i32(de + OFF_DE_RES_ID) else { continue };
                    if res_id < 0 || res_id as usize >= res_cnt {
                        continue;
                    }
                    let res_row = res_begin + res_id as usize * CRAFT_RES_STRIDE;
                    let Some(name) = read_msvc_string(res_row + OFF_RES_NAME_STR)
                        .or_else(|| read_msvc_string(res_row + OFF_RES_NAME_STR_FALLBACK))
                    else {
                        continue;
                    };
                    if name.is_empty() || is_water_drop_name(&name) {
                        continue;
                    }
                    let Some((cx, cy)) = read_item_entity_tile(de, bs, w_x, w_y) else { continue };
                    if (cx - tx).abs() <= 1 && (cy - ty).abs() <= 1 {
                        *drop_map.entry(name).or_insert(0) += 1;
                    }
                }
                let mut dv: Vec<(String, usize)> = drop_map.into_iter().collect();
                dv.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                dv.truncate(4);
                layers.drops = dv;
            }
        }

        // 3. 同格物品实体（hovered/selected 或 ±1 格内）也算一层
        if let Some((ie_begin, ie_cnt)) = read_vec_slice(
            world + OFF_WORLD_ITEM_ENTITIES_BEGIN,
            world + OFF_WORLD_ITEM_ENTITIES_END,
            4,
            MAX_ITEM_ENTITIES,
        ) {
            let mut item_map: HashMap<String, usize> = HashMap::new();
            for i in 0..ie_cnt {
                let Some(ie) = read_ptr(ie_begin + i * 4) else { continue };
                if read_u8(ie + OFF_ENTITY_NEED_REMOVE).unwrap_or(1) != 0 {
                    continue;
                }
                let is_hover = read_u8(ie + OFF_IE_IS_HOVER).unwrap_or(0) != 0;
                let is_sel = read_u8(ie + OFF_IE_IS_SELECTED).unwrap_or(0) != 0;
                let same_tile = read_item_entity_tile(ie, bs, w_x, w_y)
                    .map(|(cx, cy)| (cx - tx).abs() <= 1 && (cy - ty).abs() <= 1 && (cx != 0 || cy != 0))
                    .unwrap_or(false);
                if is_hover || is_sel || same_tile {
                    if let Some(item_ptr) = read_ptr(ie + OFF_IE_ITEM_PTR) {
                        if let Some(nm) = read_msvc_string(item_ptr + OFF_ITEM_NAME_STR) {
                            if !nm.is_empty() && !is_water_drop_name(&nm) {
                                *item_map.entry(nm).or_insert(0) += 1;
                            }
                        }
                    }
                }
            }
            for (nm, cnt) in item_map {
                // 若掉落层已有同名，合并计数
                if let Some(e) = layers.drops.iter_mut().find(|(n, _)| *n == nm) {
                    e.1 += cnt;
                } else if layers.drops.len() < 4 {
                    layers.drops.push((nm, cnt));
                }
            }
            layers.drops.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            layers.drops.truncate(4);
        }

        // 4. 同格生物（Creature，按 AIManager+0x40 worker_ptrs 指针区分矮人与生物）+ 矮人
        let mut hover_worker_ptrs: HashSet<usize> = HashSet::new();
        if let Some(ai_mgr) = read_ptr(base + RVA_AI_MANAGER_PTR_GLOBAL) {
            if let Some((wp_begin, wp_cnt)) = read_vec_slice(
                ai_mgr + OFF_AI_WORKERS_BEGIN,
                ai_mgr + OFF_AI_WORKERS_END,
                4,
                MAX_WORKERS,
            ) {
                for i in 0..wp_cnt {
                    let Some(w) = read_ptr(wp_begin + i * 4) else { continue };
                    hover_worker_ptrs.insert(w);
                    if read_u8(w + OFF_AI_IS_DEATH).unwrap_or(1) != 0 {
                        continue;
                    }
                    let mut wtx = read_i32(w + OFF_AI_CELL_X).unwrap_or(-1);
                    let mut wty = read_i32(w + OFF_AI_CELL_Y).unwrap_or(-1);
                    if wtx < 0 || wty < 0 || wtx >= w_x || wty >= w_y {
                        let px = read_f32(w + OFF_AI_POS_X).unwrap_or(0.0);
                        let py = read_f32(w + OFF_AI_POS_Y).unwrap_or(0.0);
                        wtx = (px / bs).floor() as i32;
                        wty = (py / bs).floor() as i32;
                    }
                    if (wtx - tx).abs() <= 1 && (wty - ty).abs() <= 1 {
                        layers.workers += 1;
                    }
                }
            }
        }
        if let Some(mm) = read_ptr(base + RVA_MONSTERS_PTR_GLOBAL) {
            if let Some((cp_begin, cp_cnt)) = read_vec_slice(
                mm + OFF_MM_CREATURES_BEGIN,
                mm + OFF_MM_CREATURES_END,
                4,
                MAX_CREATURES,
            ) {
                let mut creat_map: HashMap<String, usize> = HashMap::new();
                for i in 0..cp_cnt {
                    let Some(c) = read_ptr(cp_begin + i * 4) else { continue };
                    if hover_worker_ptrs.contains(&c) {
                        continue;
                    }
                    if read_u8(c + OFF_AI_IS_DEATH).unwrap_or(1) != 0 {
                        continue;
                    }
                    let mut ctx = read_i32(c + OFF_AI_CELL_X).unwrap_or(-1);
                    let mut cty = read_i32(c + OFF_AI_CELL_Y).unwrap_or(-1);
                    if ctx < 0 || cty < 0 || ctx >= w_x || cty >= w_y {
                        let px = read_f32(c + OFF_AI_POS_X).unwrap_or(0.0);
                        let py = read_f32(c + OFF_AI_POS_Y).unwrap_or(0.0);
                        ctx = (px / bs).floor() as i32;
                        cty = (py / bs).floor() as i32;
                    }
                    if (ctx - tx).abs() <= 1 && (cty - ty).abs() <= 1 {
                        let nm = read_msvc_string(c + OFF_AI_NAME_HASH_STR + 4)
                            .or_else(|| read_msvc_string(c + OFF_AI_NAME_HASH_STR))
                            .unwrap_or_default();
                        if !nm.is_empty() {
                            *creat_map.entry(nm).or_insert(0) += 1;
                        }
                    }
                }
                let mut cv: Vec<(String, usize)> = creat_map.into_iter().collect();
                cv.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                cv.truncate(3);
                layers.creatures = cv;
            }
        }

        let mut bar = build_hover_bar(&layers, tx, ty);
        if let Some(wt) = wave_timer_hover_text() {
            bar.push_str(&format!(" | {wt}"));
        }
        Some(bar)
    }
}

/// 名字是否像地标（alien_capsule_broken / capsule / landmark / monument 等）。
fn looks_like_landmark(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.contains("capsule") || l.contains("landmark") || l.contains("monument") || l.contains("portal")
}

/// 下一次尸潮倒计时（只读、严格按字节核实偏移）。`wave_number` 在该类布局里没有对应的
/// 整数字段（PDB 显示只有 m_state/m_waveTime 等），因此保持 None 不猜。
#[derive(Clone, Debug, Default)]
pub struct WaveTimer {
    /// 下轮倒计时剩余秒数（MonstersWaves.m_waveTime, +0x24）；读不到则 None
    pub seconds_left: Option<f32>,
    /// 倒计时总秒数（MonstersWaves.m_waveTimeMax, +0x28）
    pub seconds_total: Option<f32>,
    /// WaveState 枚举值：0=WS_WAIT 1=WS_ACTION 2=WS_FALLBACK 3=WS_PORTALING；读不到则 None
    pub state: Option<i32>,
    /// m_enabled (+0x1C)
    pub enabled: Option<bool>,
    /// 波次序号：PDB 布局中无此字段，诚实留 None
    pub wave_number: Option<i32>,
}

/// 解析已读到的 MonstersWaves 原始字段，纯函数（便于单测，不碰内存）。
/// `raw_state` 为 None 表示没读到/未启用。seconds_left 仅在有限、>=0 且 <= max 时保留。
pub fn wave_timer_from_raw(
    enabled: Option<bool>,
    state: Option<i32>,
    wave_time: Option<f32>,
    wave_time_max: Option<f32>,
) -> WaveTimer {
    let mut out = WaveTimer::default();
    out.enabled = enabled;
    out.state = state;
    let max_ok = wave_time_max.filter(|v| v.is_finite() && *v > 0.0 && *v < 100_000.0);
    let left_ok = wave_time.filter(|v| {
        v.is_finite()
            && *v >= 0.0
            && *v < 100_000.0
            && max_ok.map(|m| *v <= m + 0.05).unwrap_or(true)
    });
    out.seconds_total = max_ok;
    out.seconds_left = left_ok;
    // wave_number: 该类没有对应整数字段，不猜。
    out.wave_number = None;
    out
}

/// 只读读取当前 MonstersWaves 实例；主菜单/无存档/未启用（m_enabled=0）或指针不可读时返回 None。
pub fn read_wave_timer() -> Option<WaveTimer> {
    let base = unsafe { GetModuleHandleA(std::ptr::null()) as usize };
    if base < 0x10000 {
        return None;
    }
    unsafe {
        let inst = read_ptr(base + RVA_MONSTERS_WAVES_PTR_GLOBAL)?;
        if !is_readable(inst + OFF_MW_ENABLED, 0x10) {
            return None;
        }
        let enabled = read_u8(inst + OFF_MW_ENABLED).map(|v| v != 0);
        let state = read_i32(inst + OFF_MW_STATE);
        let wave_time = read_f32(inst + OFF_MW_WAVE_TIME);
        let wave_time_max = read_f32(inst + OFF_MW_WAVE_TIME_MAX);
        // 未启用时不把垃圾数当倒计时
        if enabled == Some(false) {
            return Some(wave_timer_from_raw(enabled, state, None, None));
        }
        Some(wave_timer_from_raw(enabled, state, wave_time, wave_time_max))
    }
}

/// 把 WaveTimer 格式化成 JSON 片段（不含外括号，供世界状态 JSON 内嵌）。
/// 缺失字段写 null，不猜。
pub fn wave_timer_json(w: &WaveTimer) -> String {
    fn opt_f(v: Option<f32>) -> String {
        match v {
            Some(x) => format!("{}", fmt_f1(x)),
            None => "null".to_string(),
        }
    }
    fn opt_i(v: Option<i32>) -> String {
        match v {
            Some(x) => format!("{x}"),
            None => "null".to_string(),
        }
    }
    let en = match w.enabled {
        Some(true) => "true",
        Some(false) => "false",
        None => "null",
    };
    format!(
        "\"wave_seconds_left\":{},\"wave_number\":{},\"wave_state\":{},\"wave_seconds_total\":{},\"wave_enabled\":{}",
        opt_f(w.seconds_left),
        opt_i(w.wave_number),
        opt_i(w.state),
        opt_f(w.seconds_total),
        en
    )
}

/// 顶部悬停栏里的一小段倒计时摘要，读不到或无倒计时返回 None。
pub fn wave_timer_hover_text() -> Option<String> {
    let w = read_wave_timer()?;
    let s = w.seconds_left?;
    let secs = s.max(0.0).round() as i64;
    let t = if secs >= 60 {
        format!("{}m{:02}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    };
    let state_txt = match w.state {
        Some(MW_STATE_ACTION) => "尸潮进行中",
        Some(MW_STATE_FALLBACK) => "尸潮散去中",
        Some(MW_STATE_PORTALING) => "传送门开启中",
        Some(MW_STATE_WAIT) => "下一波",
        _ => "下一波",
    };
    if matches!(w.state, Some(MW_STATE_ACTION) | Some(MW_STATE_FALLBACK) | Some(MW_STATE_PORTALING)) {
        Some(format!("{state_txt} {t}"))
    } else {
        Some(format!("下一波 {t}"))
    }
}

/// 按需抓一份严格只读的实时世界状态 JSON（<=32KB）；主菜单或异常指针安全返回 None。
pub fn capture_snapshot_json() -> Option<String> {
    let base = unsafe { GetModuleHandleA(std::ptr::null()) as usize };
    if base < 0x10000 {
        return None;
    }
    unsafe { capture_inner(base) }
}

unsafe fn capture_inner(base: usize) -> Option<String> {
    let world = read_ptr(base + RVA_WORLD_PTR_GLOBAL)?;
    let w_x = read_i32(world + OFF_WORLD_SIZE_X)?;
    let w_y = read_i32(world + OFF_WORLD_SIZE_Y)?;
    if w_x <= 0 || w_y <= 0 || w_x > MAX_WORLD_DIM || w_y > MAX_WORLD_DIM {
        return None;
    }
    let (tx, ty, mx, my, view_x, view_y, bs, block_sz_scaled, world_px_x, world_px_y) = read_mouse_world_tile(world);
    let view_sz_x = read_f32(world + OFF_WORLD_VIEW_SIZE_SCALED_X).unwrap_or(0.0);
    let view_sz_y = read_f32(world + OFF_WORLD_VIEW_SIZE_SCALED_Y).unwrap_or(0.0);

    let (day_state, day_time, cycle) = match read_daytime() {
        Some(d) => (d.state, fmt_f1(d.current), fmt_f1(d.cycle)),
        None => (-1, 0.0, 0.0),
    };

    // 1. Hover block (front / back / bg) + block debug ids
    let (front, back, bg, hover_block_ids, bt_cnt) = read_hover_block(world, w_x, w_y, tx, ty);

    // 2. Workers (AIManager) — collected before viewport_items so we can sort by dwarf centroid
    let mut worker_ptrs = HashSet::new();
    let mut workers = Vec::new();
    let mut wx_sum = 0i64;
    let mut wy_sum = 0i64;
    let mut w_pos_cnt = 0i64;
    let mut workers_raw_total: isize = -1;
    let get_crypt: CryptedGetF32Fn = std::mem::transmute((base + RVA_CRYPTED_F32_GET) as *const c_void);
    if let Some(ai_mgr) = read_ptr(base + RVA_AI_MANAGER_PTR_GLOBAL) {
        workers_raw_total = read_vec_raw_count(ai_mgr + OFF_AI_WORKERS_BEGIN, ai_mgr + OFF_AI_WORKERS_END, 4);
        if let Some((wp_begin, wp_cnt)) = read_vec_slice(
            ai_mgr + OFF_AI_WORKERS_BEGIN,
            ai_mgr + OFF_AI_WORKERS_END,
            4,
            MAX_WORKERS,
        ) {
            for i in 0..wp_cnt {
                let Some(w) = read_ptr(wp_begin + i * 4) else { continue };
                worker_ptrs.insert(w);
                if workers.len() >= 32 {
                    continue;
                }
                if !is_readable(w + OFF_AI_IS_DEATH, 1) || read_u8(w + OFF_AI_IS_DEATH).unwrap_or(0) != 0 {
                    continue;
                }
                let name = read_msvc_string(w + OFF_AI_NAME_HASH_STR + 4)
                    .or_else(|| read_msvc_string(w + OFF_AI_NAME_HASH_STR))
                    .unwrap_or_default();
                let hp = if is_readable(w + OFF_WORKER_HEALT_ENC, 0x14) {
                    fmt_f1(get_crypt((w + OFF_WORKER_HEALT_ENC) as *const c_void))
                } else { 0.0 };
                let max_hp = if is_readable(w + OFF_WORKER_HEALT_MAX_ENC, 0x14) {
                    fmt_f1(get_crypt((w + OFF_WORKER_HEALT_MAX_ENC) as *const c_void))
                } else { 0.0 };
                let sat = if is_readable(w + OFF_WORKER_SATIETY_ENC, 0x14) {
                    fmt_f1(get_crypt((w + OFF_WORKER_SATIETY_ENC) as *const c_void))
                } else { 0.0 };
                let state = read_i32(w + OFF_AI_TASK_STATE).unwrap_or(-1);
                let cur_task = match read_ptr(w + OFF_WORKER_TASK_REF) {
                    Some(t) => read_i32(t + OFF_CHARTASK_TYPE).unwrap_or(-1),
                    None => -1,
                };
                let next_task = match read_ptr(w + OFF_WORKER_FUTURE_TASK_REF) {
                    Some(t) => read_i32(t + OFF_CHARTASK_TYPE).unwrap_or(-1),
                    None => -1,
                };
                let wtx = read_i32(w + OFF_AI_CELL_X).unwrap_or(0);
                let wty = read_i32(w + OFF_AI_CELL_Y).unwrap_or(0);
                if wtx >= 0 && wty >= 0 && wtx < MAX_WORLD_DIM && wty < MAX_WORLD_DIM {
                    wx_sum += wtx as i64;
                    wy_sum += wty as i64;
                    w_pos_cnt += 1;
                }
                workers.push(format!(
                    "{{\"name\":\"{}\",\"hp\":{},\"max_hp\":{},\"satiety\":{},\"state\":{},\"cur_task_type\":{},\"next_task_type\":{},\"tx\":{},\"ty\":{}}}",
                    json_escape(&name), hp, max_hp, sat, state, cur_task, next_task, wtx, wty
                ));
            }
        }
    }
    let (anchor_x, anchor_y) = if w_pos_cnt > 0 {
        ((wx_sum / w_pos_cnt) as i32, (wy_sum / w_pos_cnt) as i32)
    } else {
        (tx, ty)
    };

    // 2.5 Placed door blocks (front/back/bg layers) — read-only grid scan
    let (placed_doors, placed_doors_scanned) = scan_placed_doors(world, w_x, w_y, anchor_x, anchor_y);

    // 3. Item entities (full map deduped top 48 nearest to anchor + debug sample)
    let mut hover_items = Vec::new();
    let mut items_sample_first5 = Vec::new();
    let mut all_items: Vec<(i64, String, i32, i32)> = Vec::new();
    let items_vec_total = read_vec_raw_count(
        world + OFF_WORLD_ITEM_ENTITIES_BEGIN,
        world + OFF_WORLD_ITEM_ENTITIES_END,
        4,
    );
    let mut items_valid_total = 0usize;
    let mut first_item_debug = String::from("null");
    if let Some((ie_begin, ie_cnt)) = read_vec_slice(
        world + OFF_WORLD_ITEM_ENTITIES_BEGIN,
        world + OFF_WORLD_ITEM_ENTITIES_END,
        4,
        MAX_ITEM_ENTITIES,
    ) {
        for i in 0..ie_cnt {
            let Some(ie) = read_ptr(ie_begin + i * 4) else { continue };
            if read_u8(ie + OFF_ENTITY_NEED_REMOVE).unwrap_or(1) != 0 {
                continue;
            }
            let Some(item_ptr) = read_ptr(ie + OFF_IE_ITEM_PTR) else { continue };
            let Some(name) = read_msvc_string(item_ptr + OFF_ITEM_NAME_STR) else { continue };
            if items_valid_total == 0 {
                let (lcx, lcy, lpx, lpy, px, py) = match read_ptr(ie + OFF_GO_TRANSFORM) {
                    Some(tr) => (
                        read_i32(tr + OFF_TRANSFORM_CELL_X).unwrap_or(-99),
                        read_i32(tr + OFF_TRANSFORM_CELL_Y).unwrap_or(-99),
                        fmt_f1(read_f32(tr + OFF_TRANSFORM_LOCAL_POS_X).unwrap_or(0.0)),
                        fmt_f1(read_f32(tr + OFF_TRANSFORM_LOCAL_POS_Y).unwrap_or(0.0)),
                        fmt_f1(read_f32(tr + OFF_TRANSFORM_POS_X).unwrap_or(0.0)),
                        fmt_f1(read_f32(tr + OFF_TRANSFORM_POS_Y).unwrap_or(0.0)),
                    ),
                    None => (-99, -99, 0.0, 0.0, 0.0, 0.0),
                };
                let pvx = fmt_f1(read_f32(ie + OFF_ENTITY_PREV_POS_X).unwrap_or(0.0));
                let pvy = fmt_f1(read_f32(ie + OFF_ENTITY_PREV_POS_Y).unwrap_or(0.0));
                let bbx = fmt_f1(read_f32(ie + OFF_GO_BBOX_POS_X).unwrap_or(0.0));
                let bby = fmt_f1(read_f32(ie + OFF_GO_BBOX_POS_Y).unwrap_or(0.0));
                first_item_debug = format!(
                    "{{\"cell\":[{},{}],\"local\":[{},{}],\"pos\":[{},{}],\"prev\":[{},{}],\"bb\":[{},{}]}}",
                    lcx, lcy, lpx, lpy, px, py, pvx, pvy, bbx, bby
                );
            }
            let Some((ix, iy)) = read_item_entity_tile(ie, bs, w_x, w_y) else { continue };
            items_valid_total += 1;
            if items_sample_first5.len() < 5 {
                items_sample_first5.push(format!(
                    "{{\"name\":\"{}\",\"tx\":{},\"ty\":{}}}",
                    json_escape(&name), ix, iy
                ));
            }
            let is_hover = read_u8(ie + OFF_IE_IS_HOVER).unwrap_or(0) != 0;
            let is_sel = read_u8(ie + OFF_IE_IS_SELECTED).unwrap_or(0) != 0;
            let dx_m = (ix - tx).abs();
            let dy_m = (iy - ty).abs();
            if (is_hover || is_sel || (dx_m <= 3 && dy_m <= 3)) && hover_items.len() < 16 {
                hover_items.push(format!(
                    "{{\"name\":\"{}\",\"tx\":{},\"ty\":{},\"hover\":{},\"selected\":{}}}",
                    json_escape(&name), ix, iy, is_hover, is_sel
                ));
            }
            let ddx = (ix - anchor_x) as i64;
            let ddy = (iy - anchor_y) as i64;
            all_items.push((ddx * ddx + ddy * ddy, name, ix, iy));
        }
    }
    all_items.sort_by_key(|t| t.0);
    let mut viewport_items = Vec::new();
    let mut seen_vp = HashSet::new();
    let mut map_items_acc: HashMap<String, (usize, i64, Vec<[i32; 2]>)> = HashMap::new();
    for (d2, name, ix, iy) in all_items {
        if viewport_items.len() < MAX_VIEWPORT_ITEMS && seen_vp.insert(name.clone()) {
            viewport_items.push(format!(
                "{{\"name\":\"{}\",\"tx\":{},\"ty\":{}}}",
                json_escape(&name), ix, iy
            ));
        }
        let entry = map_items_acc.entry(name).or_insert((0, d2, Vec::with_capacity(3)));
        entry.0 += 1;
        if d2 < entry.1 {
            entry.1 = d2;
        }
        if entry.2.len() < 3 {
            entry.2.push([ix, iy]);
        }
    }
    let mut map_items_vec: Vec<(i64, String, usize, Vec<[i32; 2]>)> = map_items_acc
        .into_iter()
        .map(|(nm, (cnt, min_d2, coords))| (min_d2, nm, cnt, coords))
        .collect();
    map_items_vec.sort_by_key(|t| t.0);
    let map_items: Vec<String> = map_items_vec
        .into_iter()
        .take(48)
        .map(|(_d2, nm, cnt, coords)| {
            let cs: Vec<String> = coords.iter().map(|c| format!("[{},{}]", c[0], c[1])).collect();
            format!(
                "{{\"name\":\"{}\",\"count\":{},\"coords\":[{}]}}",
                json_escape(&nm), cnt, cs.join(",")
            )
        })
        .collect();

    // 4. Creatures / enemies (MonstersManager)
    let mut hover_creatures = Vec::new();
    let mut enemies = Vec::new();
    let mut map_creatures_acc: HashMap<String, (usize, i64, [i32; 2])> = HashMap::new();
    let mut creatures_raw_total: isize = -1;
    let mut creatures_non_worker = 0usize;
    let mut creatures_skip_death = 0usize;
    let mut creatures_fail_hp = 0usize;
    let mut creatures_fail_ptr = 0usize;
    let mut creatures_alive_valid = 0usize;
    if let Some(mm) = read_ptr(base + RVA_MONSTERS_PTR_GLOBAL) {
        creatures_raw_total = read_vec_raw_count(mm + OFF_MM_CREATURES_BEGIN, mm + OFF_MM_CREATURES_END, 4);
        if let Some((cp_begin, cp_cnt)) = read_vec_slice(
            mm + OFF_MM_CREATURES_BEGIN,
            mm + OFF_MM_CREATURES_END,
            4,
            MAX_CREATURES,
        ) {
            for i in 0..cp_cnt {
                let Some(c) = read_ptr(cp_begin + i * 4) else {
                    creatures_fail_ptr += 1;
                    continue;
                };
                if worker_ptrs.contains(&c) {
                    continue;
                }
                creatures_non_worker += 1;
                if !is_readable(c + OFF_AI_IS_DEATH, 1) || read_u8(c + OFF_AI_IS_DEATH).unwrap_or(1) != 0 {
                    creatures_skip_death += 1;
                    continue;
                }
                // Byte-verified from Battle::GetHealt (0x271DF0) & GetHealtMax (0x271E00): they are
                // `add ecx,-0x3D8/-0x3A8; jmp CryptedVariable<f32>::Get(0x21A580)` thunks, so with the
                // BattleEntity subobject at Creature+0x568 the live HP/MaxHP are the CryptedVariable<f32>
                // at Creature+0x190 / Creature+0x1C0 (AI::m_healt / m_healtMax), NOT plain floats at +0x5D0.
                let hp = if is_readable(c + OFF_WORKER_HEALT_ENC, 0x14) {
                    get_crypt((c + OFF_WORKER_HEALT_ENC) as *const c_void)
                } else { 0.0 };
                let max_hp = if is_readable(c + OFF_WORKER_HEALT_MAX_ENC, 0x14) {
                    get_crypt((c + OFF_WORKER_HEALT_MAX_ENC) as *const c_void)
                } else { 0.0 };
                if !hp.is_finite() || !max_hp.is_finite() || hp <= 0.0 || max_hp <= 0.1 || max_hp >= 100_000.0 {
                    creatures_fail_hp += 1;
                    continue;
                }
                creatures_alive_valid += 1;
                let name = read_msvc_string(c + OFF_AI_NAME_HASH_STR + 4)
                    .or_else(|| read_msvc_string(c + OFF_AI_NAME_HASH_STR))
                    .unwrap_or_default();
                let mut ctx = read_i32(c + OFF_AI_CELL_X).unwrap_or(-1);
                let mut cty = read_i32(c + OFF_AI_CELL_Y).unwrap_or(-1);
                if ctx < 0 || cty < 0 || ctx >= w_x || cty >= w_y {
                    let px = read_f32(c + OFF_AI_POS_X).unwrap_or(0.0);
                    let py = read_f32(c + OFF_AI_POS_Y).unwrap_or(0.0);
                    ctx = (px / bs).floor() as i32;
                    cty = (py / bs).floor() as i32;
                }
                let row = format!(
                    "{{\"name\":\"{}\",\"hp\":{},\"max_hp\":{},\"tx\":{},\"ty\":{}}}",
                    json_escape(&name), fmt_f1(hp), fmt_f1(max_hp), ctx, cty
                );
                if (ctx - tx).abs() <= 4 && (cty - ty).abs() <= 4 && hover_creatures.len() < 12 {
                    hover_creatures.push(row.clone());
                }
                if enemies.len() < 24 {
                    enemies.push(row);
                }
                if !name.is_empty() {
                    let cdx = (ctx - anchor_x) as i64;
                    let cdy = (cty - anchor_y) as i64;
                    let cd2 = cdx * cdx + cdy * cdy;
                    let entry = map_creatures_acc.entry(name).or_insert((0, cd2, [ctx, cty]));
                    entry.0 += 1;
                    if cd2 < entry.1 {
                        entry.1 = cd2;
                        entry.2 = [ctx, cty];
                    }
                }
            }
        }
    }
    let mut map_creatures_vec: Vec<(i64, String, usize, [i32; 2])> = map_creatures_acc
        .into_iter()
        .map(|(nm, (cnt, d2, pos))| (d2, nm, cnt, pos))
        .collect();
    map_creatures_vec.sort_by_key(|t| t.0);
    let map_creatures: Vec<String> = map_creatures_vec
        .into_iter()
        .take(48)
        .map(|(_d2, nm, cnt, pos)| {
            format!(
                "{{\"name\":\"{}\",\"count\":{},\"nearest\":[{},{}]}}",
                json_escape(&nm), cnt, pos[0], pos[1]
            )
        })
        .collect();

    // 5. Non-zero stock items (with string name)
    let mut stock = Vec::new();
    let resources_raw_total = read_vec_raw_count(world + OFF_WORLD_RES_BEGIN, world + OFF_WORLD_RES_END, CRAFT_RES_STRIDE);
    let res_slice = read_vec_slice(
        world + OFF_WORLD_RES_BEGIN,
        world + OFF_WORLD_RES_END,
        CRAFT_RES_STRIDE,
        MAX_RESOURCES,
    );
    if let Some((res_begin, res_cnt)) = res_slice {
        let get_cnt: GetResCountFn = std::mem::transmute((base + RVA_WORLD_GET_RES_COUNT) as *const c_void);
        for id in 0..res_cnt {
            if stock.len() >= 80 {
                break;
            }
            let pa = res_begin + id * CRAFT_RES_STRIDE;
            if read_u32(pa + OFF_RES_FLAGS).unwrap_or(FLAG_RES_SKIP) & FLAG_RES_SKIP != 0 {
                continue;
            }
            let cnt = get_cnt(world as *const c_void, id as i32);
            if cnt > 0 {
                let rname = read_msvc_string(pa + OFF_RES_NAME_STR)
                    .or_else(|| read_msvc_string(pa + OFF_RES_NAME_STR_FALLBACK))
                    .unwrap_or_default();
                stock.push(format!(
                    "{{\"id\":{},\"name\":\"{}\",\"count\":{}}}",
                    id, json_escape(&rname), cnt
                ));
            }
        }
    }

    // 5.5 地上散落掉落物 map_drops：遍历 World+0x188 m_dynamicEntities（iqArray<Ref<DynamicEntity>>，
    // 元素 4B 指针），按 ResourceId 查 CraftResource 表取名，聚合 name + count + 最近 [tx,ty]，
    // 最多 48 种（32KB 裁剪保护照旧）。收集条件与 World::CollectResourcesFromBlock(0x8877E0) 一致。
    let mut drops_acc_map: HashMap<String, (usize, i64, [i32; 2])> = HashMap::new();
    let mut drops_fail_ptr = 0usize;
    let mut drops_skip_inactive = 0usize;
    let mut drops_skip_busy = 0usize;
    let mut drops_fail_res = 0usize;
    let mut drops_fail_name = 0usize;
    let mut drops_fail_pos = 0usize;
    let mut drops_skip_water = 0usize;
    let drops_raw_total = read_vec_raw_count(
        world + OFF_WORLD_DYNAMIC_BEGIN,
        world + OFF_WORLD_DYNAMIC_END,
        4,
    );
    if let Some((res_begin, res_cnt)) = res_slice {
        if let Some((dp_begin, dp_cnt)) = read_vec_slice(
            world + OFF_WORLD_DYNAMIC_BEGIN,
            world + OFF_WORLD_DYNAMIC_END,
            4,
            MAX_DROPS,
        ) {
            for i in 0..dp_cnt {
                let Some(de) = read_ptr(dp_begin + i * 4) else {
                    drops_fail_ptr += 1;
                    continue;
                };
                if read_u8(de + OFF_DE_ACTIVE).unwrap_or(0) == 0 {
                    drops_skip_inactive += 1;
                    continue;
                }
                if read_i32(de + OFF_DE_BUSY).unwrap_or(1) != 0 {
                    drops_skip_busy += 1;
                    continue;
                }
                let Some(res_id) = read_i32(de + OFF_DE_RES_ID) else {
                    drops_fail_res += 1;
                    continue;
                };
                if res_id < 0 || res_id as usize >= res_cnt {
                    drops_fail_res += 1;
                    continue;
                }
                let res_row = res_begin + res_id as usize * CRAFT_RES_STRIDE;
                let name = read_msvc_string(res_row + OFF_RES_NAME_STR)
                    .or_else(|| read_msvc_string(res_row + OFF_RES_NAME_STR_FALLBACK))
                    .unwrap_or_default();
                if name.is_empty() {
                    drops_fail_name += 1;
                    continue;
                }
                // 水（water）不是真正的掉落物：游戏里水面/水流会长期以 DynamicEntity 形式留在
                // m_dynamicEntities 里，若不剔除会占满 48 个 map_drops 槽位并让 AI 每轮都看到
                // 「掉落 water×N」刷屏。这里按资源名过滤掉，不计数也不进槽位。
                if is_water_drop_name(&name) {
                    drops_skip_water += 1;
                    continue;
                }
                let Some((cx, cy)) = read_item_entity_tile(de, bs, w_x, w_y) else {
                    drops_fail_pos += 1;
                    continue;
                };
                let ddx = (cx - anchor_x) as i64;
                let ddy = (cy - anchor_y) as i64;
                let cd2 = ddx * ddx + ddy * ddy;
                let entry = drops_acc_map.entry(name).or_insert((0, i64::MAX, [cx, cy]));
                entry.0 += 1;
                if cd2 < entry.1 {
                    entry.1 = cd2;
                    entry.2 = [cx, cy];
                }
            }
        }
    }
    let mut drops_vec: Vec<(i64, String, usize, [i32; 2])> = drops_acc_map
        .into_iter()
        .map(|(nm, (cnt, d2, pos))| (d2, nm, cnt, pos))
        .collect();
    let drops_kinds = drops_vec.len();
    let drops_valid: usize = drops_vec.iter().map(|t| t.2).sum();
    let map_drops = map_drops_json_rows(&mut drops_vec, 48);

    let debug_counts = format!(
        "{{\"world_size\":[{},{}],\"mouse_raw\":[{},{}],\"world_mouse_px\":[{},{}],\"view_pos\":[{},{}],\"view_size_scaled\":[{},{}],\"block_size\":{},\"block_sz_scaled\":{},\"anchor_tile\":[{},{}],\"block_types_total\":{},\"hover_block_ids\":[{},{},{}],\"items_vec_total\":{},\"items_total\":{},\"first_item_debug\":{},\"creatures_vec_total\":{},\"creatures_non_worker\":{},\"creatures_skip_death\":{},\"creatures_fail_hp\":{},\"creatures_alive_valid\":{},\"creature_filter_fail\":{{\"ptr\":{},\"death\":{},\"hp\":{}}},\"workers_vec_total\":{},\"workers_alive\":{},\"resources_total\":{},\"drops_vec_total\":{},\"drops_kinds\":{},\"drops_valid\":{},\"drops_fail\":{{\"ptr\":{},\"inactive\":{},\"busy\":{},\"res\":{},\"name\":{},\"pos\":{}}},\"drops_skip_water\":{}}}",
        w_x, w_y, mx, my, fmt_f1(world_px_x), fmt_f1(world_px_y), fmt_f1(view_x), fmt_f1(view_y),
        fmt_f1(view_sz_x), fmt_f1(view_sz_y), bs as i32, fmt_f1(block_sz_scaled),
        anchor_x, anchor_y, bt_cnt, hover_block_ids[0], hover_block_ids[1], hover_block_ids[2],
        items_vec_total, items_valid_total, first_item_debug,
        creatures_raw_total, creatures_non_worker, creatures_skip_death, creatures_fail_hp, creatures_alive_valid,
        creatures_fail_ptr, creatures_skip_death, creatures_fail_hp,
        workers_raw_total, workers.len(), resources_raw_total,
        drops_raw_total, drops_kinds, drops_valid,
        drops_fail_ptr, drops_skip_inactive, drops_skip_busy, drops_fail_res, drops_fail_name, drops_fail_pos,
        drops_skip_water
    );

    // 6. 下一波尸潮倒计时（只读 MonstersWaves；读不到字段就 null，不猜）
    let wave_json = match read_wave_timer() {
        Some(w) => wave_timer_json(&w),
        None => "\"wave_seconds_left\":null,\"wave_number\":null,\"wave_state\":null,\"wave_seconds_total\":null,\"wave_enabled\":null".to_string(),
    };

    let build_json = |stock_s: &[String], vp_s: &[String], mi_s: &[String], md_s: &[String], mc_s: &[String], en_s: &[String], wk_s: &[String], pd_s: &[String], pd_scanned: bool| {
        format!(
            "{{\"mouse_tile\":[{},{}],\"day_state\":{},\"day_time\":{},\"cycle\":{},\"hover_block\":{{\"front\":\"{}\",\"back\":\"{}\",\"bg\":\"{}\"}},\"hover_items\":[{}],\"items_total\":{},\"items_sample_first5\":[{}],\"viewport_items\":[{}],\"map_items\":[{}],\"map_drops\":[{}],\"map_creatures\":[{}],\"hover_creatures\":[{}],\"workers\":[{}],\"enemies\":[{}],\"stock_nonzero\":[{}],\"placed_doors\":[{}],\"placed_doors_scanned\":{},{},\"debug_counts\":{}}}",
            tx, ty, day_state, day_time, cycle,
            json_escape(&front), json_escape(&back), json_escape(&bg),
            hover_items.join(","), items_valid_total, items_sample_first5.join(","),
            vp_s.join(","), mi_s.join(","), md_s.join(","), mc_s.join(","), hover_creatures.join(","),
            wk_s.join(","), en_s.join(","), stock_s.join(","),
            pd_s.join(","), pd_scanned,
            wave_json,
            debug_counts,
        )
    };

    let mut out = build_json(&stock, &viewport_items, &map_items, &map_drops, &map_creatures, &enemies, &workers, &placed_doors, placed_doors_scanned);
    if out.len() > MAX_WORLD_STATE_BYTES {
        out = build_json(&[], &viewport_items, &map_items, &map_drops, &map_creatures, &enemies, &workers, &placed_doors, placed_doors_scanned);
    }
    if out.len() > MAX_WORLD_STATE_BYTES {
        out = build_json(&[], &[], &map_items, &map_drops, &map_creatures, &enemies, &workers, &placed_doors, placed_doors_scanned);
    }
    if out.len() > MAX_WORLD_STATE_BYTES {
        let mi_trim = &map_items[..map_items.len().min(24)];
        let md_trim = &map_drops[..map_drops.len().min(24)];
        let mc_trim = &map_creatures[..map_creatures.len().min(24)];
        let wk_trim = &workers[..workers.len().min(8)];
        let en_trim = &enemies[..enemies.len().min(8)];
        let pd_trim = &placed_doors[..placed_doors.len().min(8)];
        out = build_json(&[], &[], mi_trim, md_trim, mc_trim, en_trim, wk_trim, pd_trim, placed_doors_scanned);
    }
    if out.len() > MAX_WORLD_STATE_BYTES {
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn water_drop_names_filtered() {
        assert!(is_water_drop_name("water"));
        assert!(is_water_drop_name("Water"));
        assert!(is_water_drop_name("water_dirty"));
        assert!(is_water_drop_name("水"));
        assert!(!is_water_drop_name("brains"));
        assert!(!is_water_drop_name("stone"));
        assert!(!is_water_drop_name(""));
    }

    #[test]
    fn door_block_names_detected() {
        assert!(is_door_block_name("door_wooden"));
        assert!(is_door_block_name("door_room"));
        assert!(is_door_block_name("door_iron"));
        assert!(is_door_block_name("door_steel"));
        assert!(is_door_block_name("hatch_wooden"));
        assert!(is_door_block_name("hatch_iron"));
        assert!(is_door_block_name("Door_Iron"));
        assert!(!is_door_block_name("stone"));
        assert!(!is_door_block_name(""));
    }

    #[test]
    fn wave_timer_from_raw_keeps_sane_values() {
        let w = wave_timer_from_raw(Some(true), Some(0), Some(12.0), Some(60.0));
        assert_eq!(w.enabled, Some(true));
        assert_eq!(w.state, Some(0));
        assert_eq!(w.seconds_left, Some(12.0));
        assert_eq!(w.seconds_total, Some(60.0));
        assert_eq!(w.wave_number, None, "wave_number must stay None (no such field in layout)");
    }

    #[test]
    fn wave_timer_from_raw_drops_garbage() {
        let w = wave_timer_from_raw(Some(true), Some(1), Some(f32::NAN), Some(60.0));
        assert_eq!(w.seconds_left, None);
        let w2 = wave_timer_from_raw(Some(false), None, Some(9999.0), Some(60.0));
        assert_eq!(w2.enabled, Some(false));
        let w3 = wave_timer_from_raw(Some(true), Some(0), Some(-5.0), Some(60.0));
        assert_eq!(w3.seconds_left, None);
        let w4 = wave_timer_from_raw(Some(true), Some(0), Some(120.0), Some(60.0));
        assert_eq!(w4.seconds_left, None, "left > max is inconsistent");
    }

    #[test]
    fn wave_timer_json_renders_nulls_honestly() {
        let w = wave_timer_json(&WaveTimer::default());
        assert!(w.contains("\"wave_seconds_left\":null"));
        assert!(w.contains("\"wave_number\":null"));
        let w2 = wave_timer_json(&wave_timer_from_raw(Some(true), Some(0), Some(12.0), Some(60.0)));
        assert!(w2.contains("\"wave_seconds_left\":12.0"));
        assert!(w2.contains("\"wave_number\":null"));
        assert!(w2.contains("\"wave_enabled\":true"));
    }

    #[test]
    fn hover_bar_stacks_layers_in_order() {
        let l = HoverLayers {
            block: None,
            landmark: Some("alien_capsule_broken".to_string()),
            drops: vec![("brains".to_string(), 2)],
            creatures: vec![],
            workers: 1,
        };
        let s = build_hover_bar(&l, 50, 40);
        assert_eq!(s, "悬停：地标:alien_capsule_broken · 掉落:brains×2 · 矮人:1 | 坐标 (50,40)");
    }

    #[test]
    fn hover_bar_block_and_creature_layers() {
        let l = HoverLayers {
            block: Some("stone".to_string()),
            landmark: None,
            drops: vec![],
            creatures: vec![("skeleton".to_string(), 2)],
            workers: 0,
        };
        let s = build_hover_bar(&l, 1, 2);
        assert!(s.contains("方块:stone"));
        assert!(s.contains("生物:skeleton×2"));
        assert!(s.ends_with("| 坐标 (1,2)"));
    }

    #[test]
    fn hover_bar_empty_falls_back_to_kong() {
        let s = build_hover_bar(&HoverLayers::default(), 3, 4);
        assert!(s.starts_with("悬停：空"));
        assert!(s.ends_with("| 坐标 (3,4)"));
    }

    #[test]
    fn hover_bar_truncates_long_line() {
        let l = HoverLayers {
            block: Some("x".repeat(400)),
            ..Default::default()
        };
        let s = build_hover_bar(&l, 0, 0);
        assert!(s.chars().count() <= MAX_HOVER_CHARS, "len={}", s.chars().count());
        assert!(s.ends_with('…'));
    }

    #[test]
    fn landmark_name_heuristic() {
        assert!(looks_like_landmark("alien_capsule_broken"));
        assert!(looks_like_landmark("monument_1"));
        assert!(!looks_like_landmark("stone"));
    }
}
