//! Pure, Win32-free policy helpers and offline simulation tests for Flight Tech v0.650.
//!
//! Kept free of `unsafe` and engine pointers so `cargo test --lib` verifies dispatch
//! hysteresis, portal route planning, portal cooldown stability, LOS attack range,
//! immortal-target blacklisting, config hot-reload parsing, and hit-log rate limiting.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};

pub const PX_PER_TILE: f32 = 60.0;
pub const STALL_HIT_LIMIT: u8 = 5;
pub const STALL_BLACKLIST_SEC: f32 = 10.0;
pub const PORTAL_HOP_COST_TILES: f32 = 2.0;
pub const WALL_PENALTY_TILES: f32 = 16.0;
pub const MIN_PORTAL_SAVING_TILES: f32 = 3.0;
pub const PORTAL_MIN_PAIR_SEP_TILES: f32 = 2.0;
pub const PORTAL_MAX_SRC_DIST_TILES: f32 = 45.0;
pub const PORTAL_MAX_DST_DIST_TILES: f32 = 24.0;
pub const STUCK_DIST_TILES: f32 = 0.5;
pub const STUCK_PORTAL_SEC: f32 = 1.0;
pub const STUCK_PIT_SEC: f32 = 3.5;
/// Tight inner pad around the green shelter box to count *actual* home-breach threats.
/// (Using the full +10t targeting pad caused passing mobs outside the wall to pin all drones at home.)
pub const HOME_THREAT_PAD_TILES: f32 = 2.0;
pub const AIR_PATH_PAD_TILES: i32 = 16;
pub const AIR_PATH_MAX_EXPANSIONS: usize = 900;
pub const AIR_PATH_REPLAN_SEC: f32 = 0.45;
pub const AIR_PATH_ARRIVE_TILES: f32 = 0.65;

#[derive(Clone, Debug, PartialEq)]
pub struct FlightConfig {
    /// Extra padding (tiles) around the detected shelter bbox for home targeting.
    pub outer_pad_tiles: f32,
    /// Maximum distance (tiles) for line-of-sight laser/lightning attack.
    pub attack_range_tiles: f32,
    /// Maximum distance (tiles) for silent through-wall direct damage. `0.0` (default) disables it
    /// so drones scan through walls, fly into line-of-sight range, and fire with native Spark VFX.
    pub through_wall_radius_tiles: f32,
    /// Search radius (tiles) around the active rally point.
    pub rally_engage_radius_tiles: f32,
    /// Per-drone cooldown (sec) after crossing a portal or switching zones.
    pub portal_cooldown_sec: f32,
    /// Global hold window (sec) before reducing dispatched squad size (prevents oscillation).
    pub dispatch_hold_sec: f32,
    /// Interval (sec) between attack/Spark pulses.
    pub attack_cooldown_sec: f32,
    /// Damage dealt per pulse by `flying_turret_drone`.
    pub dmg_turret: f32,
    /// Damage dealt per pulse by `flying_tesla_drone`.
    pub dmg_tesla: f32,
    /// Enable/disable `Attack hit:` log emission.
    pub hit_log_enabled: bool,
    /// Minimum seconds between emitted `Attack hit:` log lines.
    pub hit_log_interval_sec: f32,
    /// Enable/disable drone loot rescue & direct warehouse deposit.
    pub loot_enabled: bool,
    /// Search radius (tiles) around drone anchor (home/rally) for dropped loot.
    pub loot_scan_radius_tiles: f32,
    /// Distance (tiles) at which a drone scoops a drop directly into the warehouse.
    pub loot_pickup_radius_tiles: f32,
    /// Chain-aggro radius (tiles) around the drone itself so after killing a wild mob it
    /// keeps sweeping nearby monster clusters instead of stopping short (bounded by a 40t leash).
    pub chain_aggro_radius_tiles: f32,
}

impl Default for FlightConfig {
    fn default() -> Self {
        Self {
            outer_pad_tiles: 10.0,
            attack_range_tiles: 5.5,
            through_wall_radius_tiles: 0.0,
            rally_engage_radius_tiles: 28.0,
            portal_cooldown_sec: 8.0,
            dispatch_hold_sec: 4.0,
            attack_cooldown_sec: 0.6,
            dmg_turret: 10.0,
            dmg_tesla: 8.0,
            hit_log_enabled: true,
            hit_log_interval_sec: 2.0,
            loot_enabled: true,
            loot_scan_radius_tiles: 28.0,
            loot_pickup_radius_tiles: 6.0,
            chain_aggro_radius_tiles: 16.0,
        }
    }
}

impl FlightConfig {
    /// Parse `key=value` config text (`#` / `;` comments ignored). Unknown keys are skipped
    /// and numeric values are clamped into safe gameplay bounds. Returns `(config, applied_keys)`.
    pub fn parse(text: &str) -> (Self, usize) {
        let mut cfg = Self::default();
        let mut applied = 0usize;
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim();
            match key {
                "outer_pad_tiles" => {
                    if let Ok(x) = val.parse::<f32>() {
                        if x.is_finite() {
                            cfg.outer_pad_tiles = x.clamp(2.0, 30.0);
                            applied += 1;
                        }
                    }
                }
                "attack_range_tiles" => {
                    if let Ok(x) = val.parse::<f32>() {
                        if x.is_finite() {
                            cfg.attack_range_tiles = x.clamp(1.5, 16.0);
                            applied += 1;
                        }
                    }
                }
                "through_wall_radius_tiles" => {
                    if let Ok(x) = val.parse::<f32>() {
                        if x.is_finite() {
                            cfg.through_wall_radius_tiles = x.clamp(0.0, 32.0);
                            applied += 1;
                        }
                    }
                }
                "rally_engage_radius_tiles" => {
                    if let Ok(x) = val.parse::<f32>() {
                        if x.is_finite() {
                            cfg.rally_engage_radius_tiles = x.clamp(10.0, 60.0);
                            applied += 1;
                        }
                    }
                }
                "portal_cooldown_sec" => {
                    if let Ok(x) = val.parse::<f32>() {
                        if x.is_finite() {
                            cfg.portal_cooldown_sec = x.clamp(1.0, 60.0);
                            applied += 1;
                        }
                    }
                }
                "dispatch_hold_sec" => {
                    if let Ok(x) = val.parse::<f32>() {
                        if x.is_finite() {
                            cfg.dispatch_hold_sec = x.clamp(0.0, 30.0);
                            applied += 1;
                        }
                    }
                }
                "attack_cooldown_sec" => {
                    if let Ok(x) = val.parse::<f32>() {
                        if x.is_finite() {
                            cfg.attack_cooldown_sec = x.clamp(0.2, 5.0);
                            applied += 1;
                        }
                    }
                }
                "dmg_turret" => {
                    if let Ok(x) = val.parse::<f32>() {
                        if x.is_finite() {
                            cfg.dmg_turret = x.clamp(0.0, 200.0);
                            applied += 1;
                        }
                    }
                }
                "dmg_tesla" => {
                    if let Ok(x) = val.parse::<f32>() {
                        if x.is_finite() {
                            cfg.dmg_tesla = x.clamp(0.0, 200.0);
                            applied += 1;
                        }
                    }
                }
                "hit_log_enabled" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.hit_log_enabled = b;
                        applied += 1;
                    }
                }
                "hit_log_interval_sec" => {
                    if let Ok(x) = val.parse::<f32>() {
                        if x.is_finite() {
                            cfg.hit_log_interval_sec = x.clamp(0.2, 60.0);
                            applied += 1;
                        }
                    }
                }
                "loot_enabled" => {
                    if let Some(b) = parse_bool(val) {
                        cfg.loot_enabled = b;
                        applied += 1;
                    }
                }
                "loot_scan_radius_tiles" => {
                    if let Ok(x) = val.parse::<f32>() {
                        if x.is_finite() {
                            cfg.loot_scan_radius_tiles = x.clamp(6.0, 60.0);
                            applied += 1;
                        }
                    }
                }
                "loot_pickup_radius_tiles" => {
                    if let Ok(x) = val.parse::<f32>() {
                        if x.is_finite() {
                            cfg.loot_pickup_radius_tiles = x.clamp(1.0, 6.0);
                            applied += 1;
                        }
                    }
                }
                "chain_aggro_radius_tiles" => {
                    if let Ok(x) = val.parse::<f32>() {
                        if x.is_finite() {
                            cfg.chain_aggro_radius_tiles = x.clamp(0.0, 30.0);
                            applied += 1;
                        }
                    }
                }
                _ => {}
            }
        }
        (cfg, applied)
    }

    pub fn to_cfg_string(&self) -> String {
        format!(
            "# Flight Tech v0.550 hot-reload config (checked every 1.0s)\n\
             # Edit and save while in game; no restart required.\n\
             # through_wall_radius_tiles=0 disables wall-clipping hits: drones scan through walls,\n\
             # fly into clear line-of-sight (attack_range_tiles), and fire native Spark beam VFX.\n\
             outer_pad_tiles={}\n\
             attack_range_tiles={}\n\
             through_wall_radius_tiles={}\n\
             rally_engage_radius_tiles={}\n\
             portal_cooldown_sec={}\n\
             dispatch_hold_sec={}\n\
             attack_cooldown_sec={}\n\
             dmg_turret={}\n\
             dmg_tesla={}\n\
             hit_log_enabled={}\n\
             hit_log_interval_sec={}\n\
             loot_enabled={}\n\
             loot_scan_radius_tiles={}\n\
             loot_pickup_radius_tiles={}\n\
             chain_aggro_radius_tiles={}\n",
            self.outer_pad_tiles,
            self.attack_range_tiles,
            self.through_wall_radius_tiles,
            self.rally_engage_radius_tiles,
            self.portal_cooldown_sec,
            self.dispatch_hold_sec,
            self.attack_cooldown_sec,
            self.dmg_turret,
            self.dmg_tesla,
            if self.hit_log_enabled { 1 } else { 0 },
            self.hit_log_interval_sec,
            if self.loot_enabled { 1 } else { 0 },
            self.loot_scan_radius_tiles,
            self.loot_pickup_radius_tiles,
            self.chain_aggro_radius_tiles,
        )
    }

    pub fn summary(&self) -> String {
        format!(
            "pad={:.0}t atk_r={:.1}t wall_r={:.1}t rally_r={:.0}t portal_cd={:.1}s dispatch_hold={:.1}s atk_cd={:.2}s dmg=({:.1}/{:.1}) hit_log={}({:.1}s) loot={}({:.0}t/{:.1}t) chain={:.0}t",
            self.outer_pad_tiles,
            self.attack_range_tiles,
            self.through_wall_radius_tiles,
            self.rally_engage_radius_tiles,
            self.portal_cooldown_sec,
            self.dispatch_hold_sec,
            self.attack_cooldown_sec,
            self.dmg_turret,
            self.dmg_tesla,
            if self.hit_log_enabled { "on" } else { "off" },
            self.hit_log_interval_sec,
            if self.loot_enabled { "on" } else { "off" },
            self.loot_scan_radius_tiles,
            self.loot_pickup_radius_tiles,
            self.chain_aggro_radius_tiles,
        )
    }
}

fn parse_bool(val: &str) -> Option<bool> {
    match val.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Pure check deciding whether a drone may fire at a target now.
/// - With clear line-of-sight (`has_los == true`), allowed up to `attack_range_tiles`.
/// - Without LOS (behind a wall), only allowed if `through_wall_radius_tiles > 0` and within it.
pub fn can_attack_target(
    dist_px: f32,
    has_los: bool,
    active_radius_px: f32,
    cfg: &FlightConfig,
) -> bool {
    if !dist_px.is_finite() || dist_px > active_radius_px {
        return false;
    }
    if has_los && dist_px <= cfg.attack_range_tiles * PX_PER_TILE {
        return true;
    }
    cfg.through_wall_radius_tiles > 0.0 && dist_px <= cfg.through_wall_radius_tiles * PX_PER_TILE
}

/// Keep a drone in its current zone while its portal cooldown is active (unless forced).
pub fn should_keep_zone_during_cooldown(was_rally: bool, want_rally: bool, cooling: bool) -> bool {
    if cooling {
        was_rally
    } else {
        want_rally
    }
}

/// Cost-based portal route planner (handles long hops AND short wall-blocked hops like #3 -> #1).
/// Returns `Some((src_idx, dst_idx, best_cost_tiles, direct_cost_tiles))` when a portal pair
/// beats direct flight by at least `MIN_PORTAL_SAVING_TILES`.
pub fn plan_portal_route<F>(
    gx: f32,
    gy: f32,
    dx: f32,
    dy: f32,
    portals: &[(f32, f32)],
    mut has_los: F,
) -> Option<(usize, usize, f32, f32)>
where
    F: FnMut(f32, f32, f32, f32) -> bool,
{
    if portals.len() < 2 {
        return None;
    }
    let direct_d = (dx - gx).hypot(dy - gy) / PX_PER_TILE;
    // Skip portal overhead only if already right next to destination with clear sightline.
    let direct_los = has_los(gx, gy, dx, dy);
    if direct_los && direct_d <= 6.0 {
        return None;
    }
    let direct_cost = direct_d + if direct_los { 0.0 } else { WALL_PENALTY_TILES };

    let mut best: Option<(usize, usize, f32)> = None;
    for (i, &(px, py)) in portals.iter().enumerate() {
        let d_src = (px - gx).hypot(py - gy) / PX_PER_TILE;
        if d_src > PORTAL_MAX_SRC_DIST_TILES {
            continue;
        }
        let src_los_pen = if has_los(gx, gy, px, py) { 0.0 } else { WALL_PENALTY_TILES * 0.5 };
        let src_cost = d_src + src_los_pen;
        if src_cost + PORTAL_HOP_COST_TILES >= direct_cost - MIN_PORTAL_SAVING_TILES {
            continue;
        }
        for (j, &(qx, qy)) in portals.iter().enumerate() {
            if i == j {
                continue;
            }
            if (qx - px).hypot(qy - py) / PX_PER_TILE < PORTAL_MIN_PAIR_SEP_TILES {
                continue;
            }
            let d_dst = (dx - qx).hypot(dy - qy) / PX_PER_TILE;
            if d_dst > PORTAL_MAX_DST_DIST_TILES {
                continue;
            }
            let dst_los_pen = if has_los(qx, qy, dx, dy) { 0.0 } else { WALL_PENALTY_TILES };
            let total = src_cost + PORTAL_HOP_COST_TILES + d_dst + dst_los_pen;
            if total <= direct_cost - MIN_PORTAL_SAVING_TILES
                && best.as_ref().map(|b| total < b.2).unwrap_or(true)
            {
                best = Some((i, j, total));
            }
        }
    }
    best.map(|(i, j, c)| (i, j, c, direct_cost))
}

/// Detects drones trapped in 1-tile stone pits or under closed hatches (moving < 0.5t over
/// `limit_sec` while trying to reach a goal) and triggers escape (instant portal finish or upward hop).
#[derive(Clone, Debug, Default)]
pub struct StuckTracker {
    entries: HashMap<usize, (f32, f32, f32)>, // mob -> (anchor_x, anchor_y, stalled_sec)
}

impl StuckTracker {
    /// Returns `true` when `mob` stayed within `STUCK_DIST_TILES` of its anchor for `>= limit_sec`.
    /// Automatically resets its timer when triggered or when the drone makes real progress.
    pub fn update(&mut self, mob: usize, x: f32, y: f32, dt: f32, limit_sec: f32) -> bool {
        if !x.is_finite() || !y.is_finite() || !dt.is_finite() || dt <= 0.0 {
            return false;
        }
        let thresh_px = STUCK_DIST_TILES * PX_PER_TILE;
        let Some((ax, ay, sec)) = self.entries.get(&mob).copied() else {
            self.entries.insert(mob, (x, y, 0.0));
            return false;
        };
        if (x - ax).hypot(y - ay) >= thresh_px {
            self.entries.insert(mob, (x, y, 0.0));
            return false;
        }
        let next = sec + dt;
        if next >= limit_sec {
            self.entries.insert(mob, (x, y, 0.0));
            true
        } else {
            self.entries.insert(mob, (ax, ay, next));
            false
        }
    }

    pub fn reset(&mut self, mob: usize) {
        self.entries.remove(&mob);
    }

    pub fn retain_live(&mut self, live: &std::collections::HashSet<usize>) {
        self.entries.retain(|k, _| live.contains(k));
    }
}

/// Detects immortal/unresponsive targets (e.g. a `beetle` whose HP stays unchanged across hits)
/// and temporarily blacklists them so drones switch to killable enemies.
#[derive(Clone, Debug, Default)]
pub struct StallBlacklist {
    /// enemy_ptr -> (hp_before_last_hit, consecutive_no_drop_hits)
    hits: HashMap<usize, (f32, u8)>,
    /// enemy_ptr -> remaining blacklist seconds
    blocked: HashMap<usize, f32>,
}

impl StallBlacklist {
    pub fn tick(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        self.blocked.retain(|_, rem| {
            *rem -= dt;
            *rem > 0.0
        });
    }

    pub fn is_blocked(&self, ptr: usize) -> bool {
        self.blocked.get(&ptr).copied().unwrap_or(0.0) > 0.0
    }

    /// Call on each fresh snapshot before hitting again: if a previously hit target is still
    /// alive with HP unchanged (`>= prev_hp - 0.05`), increment its stale counter. After
    /// `STALL_HIT_LIMIT` stalled hits, blacklist it for `STALL_BLACKLIST_SEC`.
    /// Returns `true` when the target was newly blacklisted.
    pub fn observe_hit(&mut self, ptr: usize, cur_hp: f32) -> bool {
        if self.is_blocked(ptr) {
            return false;
        }
        let Some((prev_hp, stale)) = self.hits.get(&ptr).copied() else {
            self.hits.insert(ptr, (cur_hp, 0));
            return false;
        };
        if cur_hp < prev_hp - 0.05 {
            self.hits.insert(ptr, (cur_hp, 0));
            return false;
        }
        let next = stale.saturating_add(1);
        if next >= STALL_HIT_LIMIT {
            self.hits.remove(&ptr);
            self.blocked.insert(ptr, STALL_BLACKLIST_SEC);
            true
        } else {
            self.hits.insert(ptr, (cur_hp, next));
            false
        }
    }

    pub fn retain_live(&mut self, live: &std::collections::HashSet<usize>) {
        self.hits.retain(|k, _| live.contains(k));
        self.blocked.retain(|k, _| live.contains(k));
    }
}

/// Allocate drones across Shelter (home), New/Primary rally, and Old/Secondary rally.
/// Returns `(home_reserve, primary_desired, secondary_desired)` where `primary + secondary <= total - home_reserve`.
/// - New rally always takes priority over the old rally.
/// - Old rally receives 0 drones when empty or when `avail < 3`.
/// - Otherwise old rally keeps 1..=3 rearguard drones scaled to remaining threat.
pub fn allocate_squads(
    total: usize,
    home_threat: f32,
    primary_threat: f32,
    secondary_threat: f32,
    has_primary: bool,
    has_secondary: bool,
    manual_primary: bool,
) -> (usize, usize, usize) {
    if total == 0 {
        return (0, 0, 0);
    }
    let mut reserve = if home_threat == 0.0 && has_primary {
        // When home is completely safe, only leave 1 sentry behind so the rest answer the fight!
        1.min(total)
    } else {
        let base_pct = if home_threat > 0.0 { 0.35 } else { 0.20 };
        let fog_reserve = ((total as f32 * base_pct).ceil() as usize).clamp(1, 8);
        let threat_reserve = (home_threat * 1.2).ceil() as usize;
        (fog_reserve + threat_reserve).min(total)
    };
    // When the player manually opened a portal/rally and home isn't overwhelmed (< 3 intruders),
    // guarantee at least 1 drone answers the call when total >= 2.
    if has_primary && manual_primary && total >= 2 && home_threat < 3.0 && reserve >= total {
        reserve = total - 1;
    }
    let avail = total.saturating_sub(reserve);
    if avail == 0 {
        return (reserve, 0, 0);
    }

    let secondary_want = if !has_secondary || secondary_threat <= 0.0 || avail < 3 {
        0
    } else if !has_primary {
        ((secondary_threat * 1.5).ceil() as usize).max(1).min(avail)
    } else if primary_threat >= 4.0 {
        // Big fight at new rally: leave at most 1 rearguard on the old rally!
        1
    } else if secondary_threat <= 3.0 {
        1
    } else {
        2.min(avail / 3).max(1)
    };

    let primary_cap = avail.saturating_sub(secondary_want);
    let primary_want = if !has_primary {
        0
    } else {
        ((primary_threat * 1.5).ceil() as usize).max(2).min(primary_cap)
    };

    let mut final_secondary = secondary_want;
    if has_secondary && secondary_threat > 0.0 && has_primary && primary_want < primary_cap && avail >= 3 {
        let spare = primary_cap - primary_want;
        let max_sec = if manual_primary { 2.min(primary_want.max(1)) } else { 3 };
        let extra = ((secondary_threat * 1.5).ceil() as usize)
            .saturating_sub(final_secondary)
            .min(spare)
            .min(max_sec.saturating_sub(final_secondary));
        final_secondary += extra;
    }

    (reserve, primary_want, final_secondary)
}

/// Global dispatch stabilizer: scales UP immediately for reinforcements, refreshes hold timer
/// while demand matches current squad size, and holds for `hold_sec` before scaling DOWN.
#[derive(Clone, Debug, Default)]
pub struct DispatchHysteresis {
    initialized: bool,
    last_dispatch: usize,
    hold_timer: f32,
}

impl DispatchHysteresis {
    pub fn tick(&mut self, dt: f32) {
        if dt.is_finite() && dt > 0.0 && self.hold_timer > 0.0 {
            self.hold_timer = (self.hold_timer - dt).max(0.0);
        }
    }

    pub fn reset(&mut self) {
        self.initialized = false;
        self.last_dispatch = 0;
        self.hold_timer = 0.0;
    }

    pub fn resolve(&mut self, desired: usize, max_avail: usize, force: bool, hold_sec: f32) -> usize {
        let clamped = desired.min(max_avail);
        if force || !self.initialized || hold_sec <= 0.0 {
            self.initialized = true;
            self.last_dispatch = clamped;
            self.hold_timer = hold_sec.max(0.0);
            return clamped;
        }
        let prev = self.last_dispatch.min(max_avail);
        if clamped > prev {
            self.last_dispatch = clamped;
            self.hold_timer = hold_sec;
            clamped
        } else if clamped == prev {
            self.last_dispatch = prev;
            self.hold_timer = hold_sec;
            prev
        } else if self.hold_timer > 0.0 {
            self.last_dispatch = prev;
            prev
        } else {
            self.last_dispatch = clamped;
            self.hold_timer = hold_sec;
            clamped
        }
    }
}

/// Rate-limits `Attack hit:` logs instead of permanently stopping after 15 lines.
#[derive(Clone, Debug, Default)]
pub struct HitLogLimiter {
    cooldown: f32,
    suppressed: u32,
}

impl HitLogLimiter {
    pub fn tick(&mut self, dt: f32) {
        if dt.is_finite() && dt > 0.0 && self.cooldown > 0.0 {
            self.cooldown = (self.cooldown - dt).max(0.0);
        }
    }

    /// Returns `Some(suppressed_since_last_emit)` when a log line should be emitted.
    pub fn allow(&mut self, enabled: bool, interval_sec: f32) -> Option<u32> {
        if !enabled {
            self.suppressed = self.suppressed.saturating_add(1);
            return None;
        }
        if self.cooldown <= 0.0 {
            let s = self.suppressed;
            self.suppressed = 0;
            self.cooldown = interval_sec.max(0.2);
            Some(s)
        } else {
            self.suppressed = self.suppressed.saturating_add(1);
            None
        }
    }
}

/// Sample a line segment in tile space (0.35t steps) to check whether open air connects two points.
pub fn is_segment_clear_px<F>(ax: f32, ay: f32, bx: f32, by: f32, is_solid: &F) -> bool
where
    F: Fn(i32, i32) -> bool,
{
    let dx = bx - ax;
    let dy = by - ay;
    let dist_t = dx.hypot(dy) / PX_PER_TILE;
    let steps = (dist_t / 0.35).ceil().max(1.0) as i32;
    let mut last = (i32::MIN, i32::MIN);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let cx = ((ax + dx * t) / PX_PER_TILE).floor() as i32;
        let cy = ((ay + dy * t) / PX_PER_TILE).floor() as i32;
        if (cx, cy) != last {
            last = (cx, cy);
            if is_solid(cx, cy) {
                return false;
            }
        }
    }
    true
}

/// Find the nearest non-solid tile within `max_r` (spiral/ring order by squared distance).
pub fn find_nearest_open_tile<F>(
    cx: i32,
    cy: i32,
    map_w: i32,
    map_h: i32,
    max_r: i32,
    is_solid: &F,
) -> Option<(i32, i32)>
where
    F: Fn(i32, i32) -> bool,
{
    if cx >= 0 && cx < map_w && cy >= 0 && cy < map_h && !is_solid(cx, cy) {
        return Some((cx, cy));
    }
    let mut best: Option<(i32, i32, i32)> = None;
    for r in 1..=max_r {
        for dy in -r..=r {
            for dx in -r..=r {
                if dx.abs().max(dy.abs()) != r {
                    continue;
                }
                let nx = cx + dx;
                let ny = cy + dy;
                if nx < 0 || ny < 0 || nx >= map_w || ny >= map_h {
                    continue;
                }
                if !is_solid(nx, ny) {
                    let d2 = dx * dx + dy * dy;
                    if best.map(|(_, _, b)| d2 < b).unwrap_or(true) {
                        best = Some((nx, ny, d2));
                    }
                }
            }
        }
        if let Some((bx, by, _)) = best {
            return Some((bx, by));
        }
    }
    None
}

#[derive(Copy, Clone, Eq, PartialEq)]
struct AStarNode {
    f: i32,
    g: i32,
    x: i32,
    y: i32,
}

impl Ord for AStarNode {
    fn cmp(&self, other: &Self) -> Ordering {
        other.f.cmp(&self.f).then_with(|| other.g.cmp(&self.g))
    }
}

impl PartialOrd for AStarNode {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn octile_cost(ax: i32, ay: i32, bx: i32, by: i32) -> i32 {
    let dx = (ax - bx).abs();
    let dy = (ay - by).abs();
    let (mn, mx) = if dx < dy { (dx, dy) } else { (dy, dx) };
    mn * 14 + (mx - mn) * 10
}

/// Pure corner-safe 8-direction A* air pathfinder.
/// Routes around stone mountains, out of pits, and through 1-tile shelter doorways without clipping.
/// Returns waypoints (excluding `start`) if a clear path exists within the local window.
pub fn find_air_path<F>(
    sx: i32,
    sy: i32,
    gx: i32,
    gy: i32,
    map_w: i32,
    map_h: i32,
    is_solid: &F,
) -> Option<Vec<(i32, i32)>>
where
    F: Fn(i32, i32) -> bool,
{
    find_air_path_inner(sx, sy, gx, gy, map_w, map_h, is_solid, false)
        .or_else(|| find_air_path_inner(sx, sy, gx, gy, map_w, map_h, is_solid, true))
}

fn find_air_path_inner<F>(
    sx: i32,
    sy: i32,
    gx: i32,
    gy: i32,
    map_w: i32,
    map_h: i32,
    is_solid: &F,
    allow_corner_squeeze: bool,
) -> Option<Vec<(i32, i32)>>
where
    F: Fn(i32, i32) -> bool,
{
    if map_w <= 0 || map_h <= 0 {
        return None;
    }
    let start = find_nearest_open_tile(sx, sy, map_w, map_h, 3, is_solid)?;
    let goal = find_nearest_open_tile(gx, gy, map_w, map_h, 3, is_solid)?;
    if start == goal {
        return Some(vec![goal]);
    }

    let min_x = (start.0.min(goal.0) - AIR_PATH_PAD_TILES).max(0);
    let max_x = (start.0.max(goal.0) + AIR_PATH_PAD_TILES).min(map_w - 1);
    let min_y = (start.1.min(goal.1) - AIR_PATH_PAD_TILES).max(0);
    let max_y = (start.1.max(goal.1) + AIR_PATH_PAD_TILES).min(map_h - 1);

    const DIRS: [(i32, i32, i32); 8] = [
        (1, 0, 10),
        (-1, 0, 10),
        (0, 1, 10),
        (0, -1, 10),
        (1, 1, 14),
        (1, -1, 14),
        (-1, 1, 14),
        (-1, -1, 14),
    ];

    let mut open = BinaryHeap::new();
    let mut g_score: HashMap<(i32, i32), i32> = HashMap::new();
    let mut came_from: HashMap<(i32, i32), (i32, i32)> = HashMap::new();
    let mut closed: HashSet<(i32, i32)> = HashSet::new();

    g_score.insert(start, 0);
    open.push(AStarNode {
        f: octile_cost(start.0, start.1, goal.0, goal.1),
        g: 0,
        x: start.0,
        y: start.1,
    });

    let mut expansions = 0usize;
    let mut reached = false;
    while let Some(cur) = open.pop() {
        let pos = (cur.x, cur.y);
        if pos == goal {
            reached = true;
            break;
        }
        if !closed.insert(pos) {
            continue;
        }
        expansions += 1;
        if expansions > AIR_PATH_MAX_EXPANSIONS {
            break;
        }
        for &(dx, dy, step_cost) in &DIRS {
            let nx = cur.x + dx;
            let ny = cur.y + dy;
            if nx < min_x || nx > max_x || ny < min_y || ny > max_y {
                continue;
            }
            if is_solid(nx, ny) {
                continue;
            }
            // Strict no-corner-cut check on pass 1; pass 2 allows squeezing into narrow 1-tile pockets.
            if !allow_corner_squeeze
                && dx != 0
                && dy != 0
                && (is_solid(cur.x + dx, cur.y) || is_solid(cur.x, cur.y + dy))
            {
                continue;
            }
            let npos = (nx, ny);
            if closed.contains(&npos) {
                continue;
            }
            let ng = cur.g + step_cost;
            if ng < g_score.get(&npos).copied().unwrap_or(i32::MAX) {
                g_score.insert(npos, ng);
                came_from.insert(npos, pos);
                let h = octile_cost(nx, ny, goal.0, goal.1);
                open.push(AStarNode {
                    f: ng + h,
                    g: ng,
                    x: nx,
                    y: ny,
                });
            }
        }
    }

    if !reached {
        return None;
    }

    let mut path = Vec::new();
    let mut cur = goal;
    while cur != start {
        path.push(cur);
        if let Some(&prev) = came_from.get(&cur) {
            cur = prev;
        } else {
            break;
        }
    }
    path.reverse();
    Some(path)
}

/// When a distant mountain blocks the local A* window, climb up into open sky above the blocking
/// column (never entering a solid ceiling) so the drone flies cleanly over the ridge.
pub fn sky_over_ridge_waypoint<F>(
    sx: i32,
    sy: i32,
    gx: i32,
    gy: i32,
    map_w: i32,
    map_h: i32,
    is_solid: &F,
) -> Option<(i32, i32)>
where
    F: Fn(i32, i32) -> bool,
{
    if map_w <= 0 || map_h <= 0 {
        return None;
    }
    let dir = if gx >= sx { 1 } else { -1 };
    let lo = sx.min(gx).max(0);
    let hi = sx.max(gx).min(map_w - 1);

    // Find the highest solid obstacle along the horizontal corridor (lowest y value).
    let mut min_ridge_y = sy.min(gy);
    let mut saw_solid = false;
    let y_bot = sy.max(gy).min(map_h - 1);
    let mut x = lo;
    while x <= hi {
        if (x - sx).abs() <= 24 {
            for y in 1..=y_bot {
                if is_solid(x, y) {
                    if y - 2 < min_ridge_y {
                        min_ridge_y = (y - 2).max(1);
                    }
                    saw_solid = true;
                    break;
                }
            }
        }
        x += 1;
    }
    if !saw_solid {
        return None;
    }
    let target_y = min_ridge_y.max(1);
    if sy > target_y {
        // Only climb straight up if the tile directly above is open air.
        if sy - 1 >= 0 && !is_solid(sx, sy - 1) {
            return Some((sx, (sy - 3).max(target_y)));
        }
        return None;
    }
    // Already above the ridge: step horizontally across open sky toward the goal.
    let next_x = (sx + dir * 4).clamp(0, map_w - 1);
    if !is_solid(next_x, sy) {
        Some((next_x, sy))
    } else {
        None
    }
}

struct CachedAirPath {
    goal_cell: (i32, i32),
    waypoints: Vec<(i32, i32)>,
    replan_timer: f32,
    unreachable: bool,
}

/// Per-drone cached A* air-path tracker so pathfinding runs rarely and stays virtually free.
#[derive(Default)]
pub struct AirPathCache {
    entries: HashMap<usize, CachedAirPath>,
}

impl AirPathCache {
    pub fn next_waypoint_px<F>(
        &mut self,
        mob: usize,
        gx_px: f32,
        gy_px: f32,
        tx_px: f32,
        ty_px: f32,
        dt: f32,
        map_w: i32,
        map_h: i32,
        is_solid: &F,
    ) -> Option<(f32, f32)>
    where
        F: Fn(i32, i32) -> bool,
    {
        let sx = (gx_px / PX_PER_TILE).floor() as i32;
        let sy = (gy_px / PX_PER_TILE).floor() as i32;
        let goal = (
            (tx_px / PX_PER_TILE).floor() as i32,
            (ty_px / PX_PER_TILE).floor() as i32,
        );

        let entry = self.entries.entry(mob).or_insert_with(|| CachedAirPath {
            goal_cell: goal,
            waypoints: Vec::new(),
            replan_timer: AIR_PATH_REPLAN_SEC,
            unreachable: false,
        });
        entry.replan_timer += dt;

        // Drop reached waypoints.
        while let Some(&(wx, wy)) = entry.waypoints.first() {
            let wpx = (wx as f32 + 0.5) * PX_PER_TILE;
            let wpy = (wy as f32 + 0.5) * PX_PER_TILE;
            if (wpx - gx_px).hypot(wpy - gy_px) <= AIR_PATH_ARRIVE_TILES * PX_PER_TILE {
                entry.waypoints.remove(0);
            } else {
                break;
            }
        }

        let goal_shifted = (entry.goal_cell.0 - goal.0).abs() + (entry.goal_cell.1 - goal.1).abs() >= 2;
        let next_blocked = entry
            .waypoints
            .first()
            .map(|&(wx, wy)| is_solid(wx, wy))
            .unwrap_or(true);

        if entry.waypoints.is_empty() || goal_shifted || next_blocked || entry.replan_timer >= AIR_PATH_REPLAN_SEC {
            entry.goal_cell = goal;
            entry.replan_timer = 0.0;
            let under_roof = is_solid(sx, (sy - 1).max(0)) || is_solid(sx, (sy - 2).max(0));
            if let Some(p) = find_air_path(sx, sy, goal.0, goal.1, map_w, map_h, is_solid) {
                entry.waypoints = p;
                entry.unreachable = false;
            } else if !under_roof {
                if let Some(sky) = sky_over_ridge_waypoint(sx, sy, goal.0, goal.1, map_w, map_h, is_solid) {
                    entry.waypoints = vec![sky];
                    entry.unreachable = false;
                } else {
                    entry.waypoints.clear();
                    entry.unreachable = true;
                }
            } else {
                entry.waypoints.clear();
                entry.unreachable = true;
            }
        }

        // Light lookahead shortcut: pick the farthest early waypoint with an unobstructed straight line.
        let mut chosen = entry.waypoints.first().copied()?;
        for &(wx, wy) in entry.waypoints.iter().skip(1).take(4) {
            let wpx = (wx as f32 + 0.5) * PX_PER_TILE;
            let wpy = (wy as f32 + 0.5) * PX_PER_TILE;
            if is_segment_clear_px(gx_px, gy_px, wpx, wpy, is_solid) {
                chosen = (wx, wy);
            } else {
                break;
            }
        }
        Some((
            (chosen.0 as f32 + 0.5) * PX_PER_TILE,
            (chosen.1 as f32 + 0.5) * PX_PER_TILE,
        ))
    }

    pub fn is_unreachable(&self, mob: usize) -> bool {
        self.entries.get(&mob).map(|e| e.unreachable).unwrap_or(false)
    }

    pub fn reset(&mut self, mob: usize) {
        self.entries.remove(&mob);
    }

    pub fn retain_live(&mut self, live: &HashSet<usize>) {
        self.entries.retain(|k, _| live.contains(k));
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DroneTask {
    Combat,
    Loot,
    Idle,
}

/// Role split:
/// - Blue (`is_tesla == true`): Combat first; only rescue loot when NO enemies remain.
/// - Orange (`is_tesla == false`): Loot rescue first (grab drops immediately before lava!);
///   fall back to Combat when no loot is waiting.
pub fn choose_drone_task(is_tesla: bool, has_enemy: bool, has_loot: bool) -> DroneTask {
    if is_tesla {
        if has_enemy {
            DroneTask::Combat
        } else if has_loot {
            DroneTask::Loot
        } else {
            DroneTask::Idle
        }
    } else if has_loot {
        DroneTask::Loot
    } else if has_enemy {
        DroneTask::Combat
    } else {
        DroneTask::Idle
    }
}

/// Decide whether an enemy is inside a drone's engage zone, including chain-aggro
/// around the drone's own current position (bounded by `leash_r` from its anchor).
pub fn in_chain_engage_zone(
    ex: f32,
    ey: f32,
    ax: f32,
    ay: f32,
    anchor_r: f32,
    gx: f32,
    gy: f32,
    chain_r: f32,
    leash_r: f32,
) -> bool {
    let adx = ex - ax;
    let ady = ey - ay;
    let ad2 = adx * adx + ady * ady;
    if ad2 <= anchor_r * anchor_r {
        return true;
    }
    if chain_r > 0.0 && ad2 <= leash_r * leash_r {
        let gdx = ex - gx;
        let gdy = ey - gy;
        if gdx * gdx + gdy * gdy <= chain_r * chain_r {
            return true;
        }
    }
    false
}

/// Lower score = higher priority. Drops close to lava get 4x priority so orange drones save them first.
pub fn score_loot_drop(dist_sq: f32, near_lava: bool, already_claimed_by_other: bool) -> f32 {
    let mut s = dist_sq;
    if near_lava {
        s *= 0.25;
    }
    if already_claimed_by_other {
        s += (24.0 * PX_PER_TILE) * (24.0 * PX_PER_TILE);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_parse_comments_clamps_and_invalid() {
        let txt = r#"
            # comment
            ; semicolon comment
            attack_range_tiles = 99
            through_wall_radius_tiles = 999
            outer_pad_tiles = 1
            portal_cooldown_sec = 12.5
            dispatch_hold_sec = 6.0
            dmg_turret = 15
            hit_log_enabled = false
            hit_log_interval_sec = 0.01
            unknown_key = 42
            bad_line_without_eq
            dmg_tesla = not_a_float
        "#;
        let (cfg, applied) = FlightConfig::parse(txt);
        assert_eq!(applied, 8);
        assert_eq!(cfg.attack_range_tiles, 16.0);
        assert_eq!(cfg.through_wall_radius_tiles, 32.0);
        assert_eq!(cfg.outer_pad_tiles, 2.0);
        assert_eq!(cfg.portal_cooldown_sec, 12.5);
        assert_eq!(cfg.dispatch_hold_sec, 6.0);
        assert_eq!(cfg.dmg_turret, 15.0);
        assert_eq!(cfg.dmg_tesla, 8.0);
        assert!(!cfg.hit_log_enabled);
        assert_eq!(cfg.hit_log_interval_sec, 0.2);

        let def = FlightConfig::default();
        assert_eq!(def.through_wall_radius_tiles, 0.0);
        let (reparsed, count) = FlightConfig::parse(&def.to_cfg_string());
        assert_eq!(count, 15);
        assert_eq!(reparsed, def);
    }

    #[test]
    fn los_attack_requires_line_of_sight_and_range() {
        let mut cfg = FlightConfig::default(); // attack_range=5.5t, through_wall=0.0t
        let active_radius_px = 16.0 * PX_PER_TILE;

        // Close target behind wall: CANNOT hit with default config.
        assert!(!can_attack_target(2.0 * PX_PER_TILE, false, active_radius_px, &cfg));
        // Distant target with LOS (14t): wait until drone flies inside 5.5t.
        assert!(!can_attack_target(14.0 * PX_PER_TILE, true, active_radius_px, &cfg));
        // Target inside 5.5t with clear LOS: FIRE with Spark VFX!
        assert!(can_attack_target(5.0 * PX_PER_TILE, true, active_radius_px, &cfg));

        // Optional hot-reload override restores through-wall hits up to configured radius.
        cfg.through_wall_radius_tiles = 8.0;
        assert!(can_attack_target(7.5 * PX_PER_TILE, false, active_radius_px, &cfg));
        assert!(!can_attack_target(14.0 * PX_PER_TILE, false, active_radius_px, &cfg));
    }

    #[test]
    fn stall_blacklist_drops_immortal_beetle_after_5_hits() {
        let mut bl = StallBlacklist::default();
        let beetle = 0x1000usize;
        // First observation seeds prev_hp=1.0, next 5 unchanged hits blacklist it.
        assert!(!bl.observe_hit(beetle, 1.0));
        assert!(!bl.observe_hit(beetle, 1.0));
        assert!(!bl.observe_hit(beetle, 1.0));
        assert!(!bl.observe_hit(beetle, 1.0));
        assert!(!bl.observe_hit(beetle, 1.0));
        assert!(bl.observe_hit(beetle, 1.0));
        assert!(bl.is_blocked(beetle));

        // After 10s cooldown expires, it becomes eligible again.
        bl.tick(5.0);
        assert!(bl.is_blocked(beetle));
        bl.tick(5.1);
        assert!(!bl.is_blocked(beetle));

        // Normal killable target whose HP drops never gets blacklisted.
        let mob = 0x2000usize;
        assert!(!bl.observe_hit(mob, 30.0));
        assert!(!bl.observe_hit(mob, 20.0));
        assert!(!bl.observe_hit(mob, 10.0));
        assert!(!bl.observe_hit(mob, 2.0));
        assert!(!bl.is_blocked(mob));
    }

    #[test]
    fn dispatch_hysteresis_stops_v0530_oscillation_over_60s() {
        let mut hyst = DispatchHysteresis::default();
        let hold_sec = 4.0;
        let max_avail = 10;
        let mut last = hyst.resolve(5, max_avail, true, hold_sec);
        assert_eq!(last, 5);

        let mut changes = 0usize;
        let pattern = [5usize, 4, 3, 4, 3, 5, 4, 2, 5];
        for tick in 0..3600 {
            hyst.tick(1.0 / 60.0);
            let desired = pattern[(tick / 30) % pattern.len()];
            let cur = hyst.resolve(desired, max_avail, false, hold_sec);
            if cur != last {
                changes += 1;
                last = cur;
            }
        }
        assert_eq!(changes, 0, "dispatch should stay stable at 5 during wave churn");
        assert_eq!(last, 5);
    }

    #[test]
    fn dispatch_hysteresis_scales_up_immediately_and_down_after_hold() {
        let mut hyst = DispatchHysteresis::default();
        assert_eq!(hyst.resolve(3, 10, false, 4.0), 3);

        hyst.tick(2.0);
        assert_eq!(hyst.resolve(1, 10, false, 4.0), 3);

        assert_eq!(hyst.resolve(6, 10, false, 4.0), 6);
        hyst.tick(3.5);
        assert_eq!(hyst.resolve(2, 10, false, 4.0), 6);

        hyst.tick(0.6);
        assert_eq!(hyst.resolve(2, 10, false, 4.0), 2);
        hyst.tick(1.0);
        assert_eq!(hyst.resolve(0, 10, false, 4.0), 2);

        assert_eq!(hyst.resolve(0, 10, true, 4.0), 0);
    }

    #[test]
    fn hit_log_limiter_rate_limits_and_never_stops_at_15() {
        let mut lim = HitLogLimiter::default();
        let mut emitted = Vec::new();
        for _ in 0..40 {
            if let Some(sup) = lim.allow(true, 2.0) {
                emitted.push(sup);
            }
            lim.tick(0.25);
        }
        assert_eq!(emitted.len(), 5, "expected 5 rate-limited emits, got {emitted:?}");
        assert_eq!(emitted[0], 0);
        assert_eq!(emitted[1], 7);
        assert_eq!(lim.allow(false, 2.0), None);
    }

    #[test]
    fn portal_cooldown_prevents_rapid_zone_flip() {
        assert!(should_keep_zone_during_cooldown(true, false, true));
        assert!(!should_keep_zone_during_cooldown(false, true, true));
        assert!(!should_keep_zone_during_cooldown(true, false, false));
        assert!(should_keep_zone_during_cooldown(false, true, false));
    }

    #[test]
    fn portal_planner_takes_short_hop_around_solid_wall() {
        // Real screenshot layout: puddle drone (116.5,54), Portal #3 (120.5,53.5),
        // Portal #1 (122.5,59.5), zombie behind dirt wall (120.0,59.5).
        let portals = [
            (120.5 * PX_PER_TILE, 53.5 * PX_PER_TILE), // #3
            (122.5 * PX_PER_TILE, 59.5 * PX_PER_TILE), // #1
        ];
        let plan = plan_portal_route(
            116.5 * PX_PER_TILE,
            54.0 * PX_PER_TILE,
            120.0 * PX_PER_TILE,
            59.5 * PX_PER_TILE,
            &portals,
            |_ax, ay, _bx, by| {
                // Direct puddle -> zombie is blocked; portal #3 entrance and #1 exit have LOS.
                let is_direct = (ay / PX_PER_TILE) < 55.0 && (by / PX_PER_TILE) > 58.0;
                !is_direct
            },
        );
        let (src, dst, best_c, direct_c) = plan.expect("should route #3 -> #1 around wall");
        assert_eq!((src, dst), (0, 1));
        assert!(best_c + MIN_PORTAL_SAVING_TILES <= direct_c);
    }

    #[test]
    fn portal_planner_skips_detour_in_open_air() {
        let portals = [
            (120.5 * PX_PER_TILE, 53.5 * PX_PER_TILE),
            (122.5 * PX_PER_TILE, 59.5 * PX_PER_TILE),
        ];
        let plan = plan_portal_route(
            116.5 * PX_PER_TILE,
            54.0 * PX_PER_TILE,
            120.0 * PX_PER_TILE,
            59.5 * PX_PER_TILE,
            &portals,
            |_, _, _, _| true, // clear LOS everywhere
        );
        assert!(plan.is_none(), "should fly directly in open air without portal detour");
    }

    #[test]
    fn portal_planner_handles_long_map_jump() {
        let portals = [
            (100.5 * PX_PER_TILE, 43.5 * PX_PER_TILE), // home
            (23.5 * PX_PER_TILE, 44.5 * PX_PER_TILE),  // far left portal
            (122.5 * PX_PER_TILE, 59.5 * PX_PER_TILE), // cave portal
        ];
        let plan = plan_portal_route(
            102.0 * PX_PER_TILE,
            45.0 * PX_PER_TILE,
            25.0 * PX_PER_TILE,
            44.0 * PX_PER_TILE,
            &portals,
            |_, _, _, _| true,
        );
        let (src, dst, best_c, direct_c) = plan.expect("should warp home -> far left");
        assert_eq!((src, dst), (0, 1));
        assert!(best_c < direct_c * 0.2);
    }

    #[test]
    fn portal_planner_routes_distant_squad_via_home_portal() {
        // Real flight_tech.log v0.690 case: drones at (67, 62) -> home(100.5, 43.5)
        // -> red-ant portal(128.5, 87.5) -> attack rally(130.6, 90.6).
        let portals = [
            (100.5 * PX_PER_TILE, 43.5 * PX_PER_TILE), // home
            (109.5 * PX_PER_TILE, 94.5 * PX_PER_TILE), // far cave portal
            (128.5 * PX_PER_TILE, 87.5 * PX_PER_TILE), // red-ant portal
        ];
        let plan = plan_portal_route(
            67.0 * PX_PER_TILE,
            62.0 * PX_PER_TILE,
            130.6 * PX_PER_TILE,
            90.6 * PX_PER_TILE,
            &portals,
            |_, _, _, _| false, // underground rock between all points
        );
        let (src, dst, best_c, direct_c) =
            plan.expect("drones 38t from home portal should still route home -> red-ant portal");
        assert_eq!((src, dst), (0, 2));
        assert!(best_c + MIN_PORTAL_SAVING_TILES <= direct_c);
    }

    #[test]
    fn dual_rally_prioritizes_new_and_leaves_lean_guard_on_old() {
        // Old empty -> 0 left on old, only 1 sentry at safe home, all 6 go to new!
        let (home, new_q, old_q) = allocate_squads(7, 0.0, 20.0, 0.0, true, true, true);
        assert_eq!((home, new_q, old_q), (1, 6, 0));

        // Big fight at new rally (primary_threat=20) leaves at most 1 rearguard on old!
        let (home, new_q, old_q) = allocate_squads(7, 0.0, 20.0, 2.0, true, true, true);
        assert_eq!((home, new_q, old_q), (1, 5, 1));

        // Even with heavy threat on old (15), total=10 sends 8 to new, 1 to old, 1 home!
        let (home, new_q, old_q) = allocate_squads(10, 0.0, 20.0, 15.0, true, true, true);
        assert_eq!((home, new_q, old_q), (1, 8, 1));

        // Small fight at new (newT=2) with heavy old (oldT=12) NEVER lets old steal more than new!
        let (home, new_q, old_q) = allocate_squads(10, 0.0, 2.0, 12.0, true, true, true);
        assert!(new_q >= old_q, "new={new_q} must be >= old={old_q}");
        assert_eq!(home, 1);

        // Tight home emergency (7 * 0.35 -> 3 + 2 * 1.2 -> 3 => reserve=6, avail=1) -> new gets 1, old gets 0!
        let (home, new_q, old_q) = allocate_squads(7, 2.0, 10.0, 10.0, true, true, true);
        assert_eq!((home, new_q, old_q), (6, 1, 0));

        // Moderate home threat (reserve=5, avail=2) -> new gets both, old gets 0!
        let (home, new_q, old_q) = allocate_squads(7, 1.0, 10.0, 10.0, true, true, true);
        assert_eq!((home, new_q, old_q), (5, 2, 0));

        // When new rally is cleared and old still has threat, old takes over remaining avail!
        let (home, new_q, old_q) = allocate_squads(7, 0.0, 0.0, 4.0, false, true, false);
        assert_eq!((home, new_q, old_q), (2, 0, 5));

        // Real 130208 scenario: total=2, manual portal opened, 1..2 intruders near home -> still sends 1!
        let (home, new_q, old_q) = allocate_squads(2, 2.0, 2.0, 0.0, true, false, true);
        assert_eq!((home, new_q, old_q), (1, 1, 0));

        // True severe home breach (homeT=4) with only 2 drones keeps both defending home.
        let (home, new_q, old_q) = allocate_squads(2, 4.0, 2.0, 0.0, true, false, true);
        assert_eq!((home, new_q, old_q), (2, 0, 0));
    }

    #[test]
    fn stuck_tracker_triggers_after_threshold_and_resets_on_progress() {
        let mut st = StuckTracker::default();
        let mob = 0x3000usize;
        // Drone pinned at (98.4, 51.6) moving < 0.1t for 1.0s triggers portal escape.
        let mut fired = 0;
        for _ in 0..5 {
            if st.update(mob, 98.4 * PX_PER_TILE, 51.6 * PX_PER_TILE, 0.25, STUCK_PORTAL_SEC) {
                fired += 1;
            }
        }
        assert_eq!(fired, 1);

        // Moving 2 tiles clears stalled timer cleanly (0.5s + move + 0.5s must not fire).
        assert!(!st.update(mob, 98.4 * PX_PER_TILE, 51.6 * PX_PER_TILE, 0.5, STUCK_PORTAL_SEC));
        assert!(!st.update(mob, 100.4 * PX_PER_TILE, 51.6 * PX_PER_TILE, 0.5, STUCK_PORTAL_SEC));
        assert!(!st.update(mob, 100.4 * PX_PER_TILE, 51.6 * PX_PER_TILE, 0.5, STUCK_PORTAL_SEC));
    }

    #[test]
    fn air_path_climbs_over_solid_stone_mountain_without_clipping() {
        // 5-tile wide grounded stone mountain from y=10..=29 at x=12..=16; open sky at y=0..=9.
        let solid = |x: i32, y: i32| (12..=16).contains(&x) && (10..=29).contains(&y);
        let path = find_air_path(8, 18, 20, 18, 40, 30, &solid).expect("must route over ridge");
        assert!(!path.is_empty());
        assert_eq!(*path.last().unwrap(), (20, 18));
        for &(x, y) in &path {
            assert!(!solid(x, y), "path clipped solid tile ({x},{y})");
        }
        assert!(path.iter().any(|&(_, y)| y <= 9), "path must climb above ridge top y=9");
    }

    #[test]
    fn air_path_exits_shelter_through_one_tile_doorway() {
        // Enclosed shelter box x=5..=12, y=10..=16 with ONE 1-tile door at (12, 14).
        let solid = |x: i32, y: i32| {
            let on_wall = ((x == 5 || x == 12) && (10..=16).contains(&y))
                || ((y == 10 || y == 16) && (5..=12).contains(&x));
            on_wall && !(x == 12 && y == 14)
        };
        let path = find_air_path(8, 13, 18, 13, 30, 25, &solid).expect("must exit through doorway");
        for &(x, y) in &path {
            assert!(!solid(x, y), "path clipped shelter wall at ({x},{y})");
        }
        assert!(path.contains(&(12, 14)), "path must pass cleanly through doorway (12,14)");
    }

    #[test]
    fn air_path_escapes_pit_and_handles_sealed_box() {
        // Pit enclosed on left/right/bottom, open at top.
        let pit = |x: i32, y: i32| {
            ((x == 9 || x == 12) && (12..=20).contains(&y)) || (y == 20 && (9..=12).contains(&x))
        };
        let p = find_air_path(10, 18, 18, 18, 30, 25, &pit).expect("must climb out of pit");
        for &(x, y) in &p {
            assert!(!pit(x, y));
        }
        assert!(p.iter().any(|&(_, y)| y <= 11));

        // Completely sealed room returns None cleanly.
        let sealed = |x: i32, y: i32| {
            ((x == 5 || x == 12) && (10..=16).contains(&y))
                || ((y == 10 || y == 16) && (5..=12).contains(&x))
        };
        assert!(find_air_path(8, 13, 18, 13, 30, 25, &sealed).is_none());
    }

    #[test]
    fn role_split_blue_combat_first_orange_loot_first_with_lava_priority() {
        // Blue (tesla): combat > loot
        assert_eq!(choose_drone_task(true, true, true), DroneTask::Combat);
        assert_eq!(choose_drone_task(true, true, false), DroneTask::Combat);
        assert_eq!(choose_drone_task(true, false, true), DroneTask::Loot);
        assert_eq!(choose_drone_task(true, false, false), DroneTask::Idle);

        // Orange (turret): loot > combat (snaps to fresh drops right after blue kills enemy!)
        assert_eq!(choose_drone_task(false, true, true), DroneTask::Loot);
        assert_eq!(choose_drone_task(false, false, true), DroneTask::Loot);
        assert_eq!(choose_drone_task(false, true, false), DroneTask::Combat);
        assert_eq!(choose_drone_task(false, false, false), DroneTask::Idle);

        // Unclaimed drop near lava beats closer safe drop; claimed drop gets pushed back.
        let safe_close = score_loot_drop((5.0 * PX_PER_TILE).powi(2), false, false);
        let lava_mid = score_loot_drop((8.0 * PX_PER_TILE).powi(2), true, false);
        let claimed = score_loot_drop((2.0 * PX_PER_TILE).powi(2), true, true);
        assert!(lava_mid < safe_close, "lava drop must take priority");
        assert!(safe_close < claimed, "claimed drop should spread to another drone");
    }

    #[test]
    fn chain_aggro_reaches_nearby_cluster_within_leash() {
        let t = PX_PER_TILE;
        // Home anchor at (100, 45), radius=16t; drone killed a mob at (88, 45);
        // next cluster sits at (76, 45) — 24t from home (outside 16t) but only 12t from drone!
        assert!(in_chain_engage_zone(
            76.0 * t, 45.0 * t,
            100.0 * t, 45.0 * t, 16.0 * t,
            88.0 * t, 45.0 * t, 16.0 * t, 40.0 * t
        ));
        // Enemy beyond 40t leash (at x=50) should NOT pull the drone forever across the map.
        assert!(!in_chain_engage_zone(
            50.0 * t, 45.0 * t,
            100.0 * t, 45.0 * t, 16.0 * t,
            60.0 * t, 45.0 * t, 16.0 * t, 40.0 * t
        ));
    }
}
