//! 按需只读 WorldState 采集器（严格只读，零内存写入，零新依赖，纯 i686 FFI）。
//! 偏移依据：CraftWorld_steam.pdb (MSF 7.00 TPI+DBI) 与 CraftWorld.exe 字节核实。
//! 仅在用户主动触发 AskAi / AskScreen / VoiceStopAsk 时于渲染线程抓一次紧凑 JSON（<=32KB）。

use std::collections::HashSet;
use std::ffi::c_void;
use std::mem::size_of;

use windows_sys::Win32::System::LibraryLoader::GetModuleHandleA;

use crate::ai_bridge::json_escape;
use crate::game_api::read_daytime;

const MAX_WORLD_STATE_BYTES: usize = 32 * 1024;
const MAX_WORLD_DIM: i32 = 4096;
const MAX_BLOCK_TYPES: usize = 8192;
const MAX_ITEM_ENTITIES: usize = 4000;
const MAX_WORKERS: usize = 64;
const MAX_CREATURES: usize = 256;
const MAX_RESOURCES: usize = 4096;
const PX_PER_TILE: f32 = 60.0;

// Byte-verified RVAs (CraftWorld.exe PE32 x86)
const RVA_WORLD_PTR_GLOBAL: usize = 0x00EB_2650;
const RVA_AI_MANAGER_PTR_GLOBAL: usize = 0x00E9_054C;
const RVA_MONSTERS_PTR_GLOBAL: usize = 0x00E9_0D18;
const RVA_WORLD_GET_RES_COUNT: usize = 0x0089_98E0;
const RVA_CRYPTED_F32_GET: usize = 0x0021_A580;

// World offsets
const OFF_WORLD_RES_BEGIN: usize = 0x1C;
const OFF_WORLD_RES_END: usize = 0x20;
const OFF_WORLD_BLOCK_TYPES_BEGIN: usize = 0xE4;
const OFF_WORLD_BLOCK_TYPES_END: usize = 0xE8;
const OFF_WORLD_ITEM_ENTITIES_BEGIN: usize = 0x194;
const OFF_WORLD_ITEM_ENTITIES_END: usize = 0x198;
const OFF_WORLD_MOUSE_X: usize = 0x240;
const OFF_WORLD_MOUSE_Y: usize = 0x244;
const OFF_WORLD_BLOCKS: usize = 0x468;
const OFF_WORLD_SIZE_X: usize = 0x47C;
const OFF_WORLD_SIZE_Y: usize = 0x480;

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

// ItemEntity / Transform / Item
const OFF_GO_TRANSFORM: usize = 0x28;
const OFF_TRANSFORM_POS_X: usize = 0x0C;
const OFF_TRANSFORM_POS_Y: usize = 0x10;
const OFF_TRANSFORM_CELL_X: usize = 0x14;
const OFF_TRANSFORM_CELL_Y: usize = 0x18;
const OFF_ENTITY_NEED_REMOVE: usize = 0xDC;
const OFF_IE_ITEM_PTR: usize = 0x164;
const OFF_IE_IS_HOVER: usize = 0x18E;
const OFF_IE_IS_SELECTED: usize = 0x18F;
const OFF_ITEM_NAME_STR: usize = 0x64; // iqHashStringBase<32>(+0x60) -> BaseString(+0x04)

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
const OFF_CREATURE_TRANSFORM: usize = 0x74;
const OFF_CREATURE_BATTLE_ENTITY: usize = 0x568;
const OFF_BE_HEALT: usize = 0x68;
const OFF_BE_HEALT_MAX: usize = 0x6C;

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

#[inline]
fn fmt_f1(v: f32) -> f32 {
    if v.is_finite() { (v * 10.0).round() / 10.0 } else { 0.0 }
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
    let mx = read_i32(world + OFF_WORLD_MOUSE_X).unwrap_or(0);
    let my = read_i32(world + OFF_WORLD_MOUSE_Y).unwrap_or(0);
    let tx = (mx as f32 / PX_PER_TILE).floor() as i32;
    let ty = (my as f32 / PX_PER_TILE).floor() as i32;

    let (day_state, day_time, cycle) = match read_daytime() {
        Some(d) => (d.state, fmt_f1(d.current), fmt_f1(d.cycle)),
        None => (-1, 0.0, 0.0),
    };

    // 1. Hover block (front / back / bg)
    let mut front = String::new();
    let mut back = String::new();
    let mut bg = String::new();
    if tx >= 0 && ty >= 0 && tx < w_x && ty < w_y {
        if let (Some(blocks_ptr), Some((bt_begin, bt_cnt))) = (
            read_ptr(world + OFF_WORLD_BLOCKS),
            read_vec_slice(world + OFF_WORLD_BLOCK_TYPES_BEGIN, world + OFF_WORLD_BLOCK_TYPES_END, 4, MAX_BLOCK_TYPES),
        ) {
            let idx = (ty as usize).checked_mul(w_x as usize).and_then(|v| v.checked_add(tx as usize));
            if let Some(cell_off) = idx.and_then(|v| v.checked_mul(BLOCK_STRIDE)) {
                let cell = blocks_ptr.checked_add(cell_off).unwrap_or(0);
                if is_readable(cell, BLOCK_STRIDE) {
                    if let Some(fid) = read_i16(cell + OFF_BLOCK_FRONT) {
                        front = read_block_type_name(bt_begin, bt_cnt, fid);
                    }
                    if let Some(bid) = read_i16(cell + OFF_BLOCK_BACK) {
                        back = read_block_type_name(bt_begin, bt_cnt, bid);
                    }
                    if let Some(gid) = read_i16(cell + OFF_BLOCK_BG) {
                        bg = read_block_type_name(bt_begin, bt_cnt, gid);
                    }
                }
            }
        }
    }

    // 2. Hover items & viewport items (m_itemEntities)
    let mut hover_items = Vec::new();
    let mut viewport_items = Vec::new();
    let mut seen_vp = HashSet::new();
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
            let (ix, iy) = match read_ptr(ie + OFF_GO_TRANSFORM) {
                Some(tr) => {
                    let cx = read_i32(tr + OFF_TRANSFORM_CELL_X).unwrap_or(-9999);
                    let cy = read_i32(tr + OFF_TRANSFORM_CELL_Y).unwrap_or(-9999);
                    if cx >= 0 && cy >= 0 && cx < MAX_WORLD_DIM && cy < MAX_WORLD_DIM {
                        (cx, cy)
                    } else {
                        let px = read_f32(tr + OFF_TRANSFORM_POS_X).unwrap_or(0.0);
                        let py = read_f32(tr + OFF_TRANSFORM_POS_Y).unwrap_or(0.0);
                        ((px / PX_PER_TILE).floor() as i32, (py / PX_PER_TILE).floor() as i32)
                    }
                }
                None => continue,
            };
            let dx = (ix - tx).abs();
            let dy = (iy - ty).abs();
            let is_hover = read_u8(ie + OFF_IE_IS_HOVER).unwrap_or(0) != 0;
            let is_sel = read_u8(ie + OFF_IE_IS_SELECTED).unwrap_or(0) != 0;
            if (is_hover || is_sel || (dx <= 3 && dy <= 3)) && hover_items.len() < 16 {
                hover_items.push(format!(
                    "{{\"name\":\"{}\",\"tx\":{},\"ty\":{},\"hover\":{},\"selected\":{}}}",
                    json_escape(&name), ix, iy, is_hover, is_sel
                ));
            }
            if dx <= 18 && dy <= 18 && viewport_items.len() < 24 && seen_vp.insert(name.clone()) {
                viewport_items.push(format!(
                    "{{\"name\":\"{}\",\"tx\":{},\"ty\":{}}}",
                    json_escape(&name), ix, iy
                ));
            }
        }
    }

    // 3. Workers (AIManager)
    let mut worker_ptrs = HashSet::new();
    let mut workers = Vec::new();
    let get_crypt: CryptedGetF32Fn = std::mem::transmute((base + RVA_CRYPTED_F32_GET) as *const c_void);
    if let Some(ai_mgr) = read_ptr(base + RVA_AI_MANAGER_PTR_GLOBAL) {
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
                workers.push(format!(
                    "{{\"name\":\"{}\",\"hp\":{},\"max_hp\":{},\"satiety\":{},\"state\":{},\"cur_task_type\":{},\"next_task_type\":{},\"tx\":{},\"ty\":{}}}",
                    json_escape(&name), hp, max_hp, sat, state, cur_task, next_task, wtx, wty
                ));
            }
        }
    }

    // 4. Creatures / enemies (MonstersManager)
    let mut hover_creatures = Vec::new();
    let mut enemies = Vec::new();
    if let Some(mm) = read_ptr(base + RVA_MONSTERS_PTR_GLOBAL) {
        if let Some((cp_begin, cp_cnt)) = read_vec_slice(
            mm + OFF_MM_CREATURES_BEGIN,
            mm + OFF_MM_CREATURES_END,
            4,
            MAX_CREATURES,
        ) {
            for i in 0..cp_cnt {
                let Some(c) = read_ptr(cp_begin + i * 4) else { continue };
                if worker_ptrs.contains(&c) {
                    continue;
                }
                if !is_readable(c + OFF_AI_IS_DEATH, 1) || read_u8(c + OFF_AI_IS_DEATH).unwrap_or(1) != 0 {
                    continue;
                }
                let be = c + OFF_CREATURE_BATTLE_ENTITY;
                let hp = read_f32(be + OFF_BE_HEALT).unwrap_or(0.0);
                let max_hp = read_f32(be + OFF_BE_HEALT_MAX).unwrap_or(0.0);
                if hp <= 0.0 || max_hp <= 0.1 || max_hp >= 100_000.0 {
                    continue;
                }
                let name = read_msvc_string(c + OFF_AI_NAME_HASH_STR + 4)
                    .or_else(|| read_msvc_string(c + OFF_AI_NAME_HASH_STR))
                    .unwrap_or_default();
                let (ctx, cty) = match read_ptr(c + OFF_CREATURE_TRANSFORM) {
                    Some(tr) => {
                        let px = read_f32(tr + OFF_TRANSFORM_POS_X).unwrap_or(0.0);
                        let py = read_f32(tr + OFF_TRANSFORM_POS_Y).unwrap_or(0.0);
                        ((px / PX_PER_TILE).floor() as i32, (py / PX_PER_TILE).floor() as i32)
                    }
                    None => {
                        let px = read_f32(c + OFF_AI_POS_X).unwrap_or(0.0);
                        let py = read_f32(c + OFF_AI_POS_Y).unwrap_or(0.0);
                        ((px / PX_PER_TILE).floor() as i32, (py / PX_PER_TILE).floor() as i32)
                    }
                };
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
            }
        }
    }

    // 5. Non-zero stock items
    let mut stock = Vec::new();
    if let Some((res_begin, res_cnt)) = read_vec_slice(
        world + OFF_WORLD_RES_BEGIN,
        world + OFF_WORLD_RES_END,
        CRAFT_RES_STRIDE,
        MAX_RESOURCES,
    ) {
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
                stock.push(format!("{{\"id\":{},\"count\":{}}}", id, cnt));
            }
        }
    }

    let build_json = |stock_s: &[String], vp_s: &[String], en_s: &[String], wk_s: &[String]| {
        format!(
            "{{\"mouse_tile\":[{},{}],\"day_state\":{},\"day_time\":{},\"cycle\":{},\"hover_block\":{{\"front\":\"{}\",\"back\":\"{}\",\"bg\":\"{}\"}},\"hover_items\":[{}],\"viewport_items\":[{}],\"hover_creatures\":[{}],\"workers\":[{}],\"enemies\":[{}],\"stock_nonzero\":[{}]}}",
            tx, ty, day_state, day_time, cycle,
            json_escape(&front), json_escape(&back), json_escape(&bg),
            hover_items.join(","), vp_s.join(","), hover_creatures.join(","),
            wk_s.join(","), en_s.join(","), stock_s.join(","),
        )
    };

    let mut out = build_json(&stock, &viewport_items, &enemies, &workers);
    if out.len() > MAX_WORLD_STATE_BYTES {
        out = build_json(&[], &viewport_items, &enemies, &workers);
    }
    if out.len() > MAX_WORLD_STATE_BYTES {
        out = build_json(&[], &[], &enemies, &workers);
    }
    if out.len() > MAX_WORLD_STATE_BYTES {
        let wk_trim = &workers[..workers.len().min(8)];
        let en_trim = &enemies[..enemies.len().min(8)];
        out = build_json(&[], &[], en_trim, wk_trim);
    }
    if out.len() > MAX_WORLD_STATE_BYTES {
        return None;
    }
    Some(out)
}
