//! Pure, Win32-free policy helpers and offline simulation tests for Flight Tech v0.540.
//!
//! Kept free of `unsafe` and engine pointers so `cargo test --lib` verifies dispatch
//! hysteresis, portal cooldown stability, through-wall range limits, config hot-reload
//! parsing, and hit-log rate limiting in milliseconds without launching the game.

pub const PX_PER_TILE: f32 = 60.0;

#[derive(Clone, Debug, PartialEq)]
pub struct FlightConfig {
    /// Extra padding (tiles) around the detected shelter bbox for home targeting.
    pub outer_pad_tiles: f32,
    /// Maximum distance (tiles) for silent through-wall direct damage. `0.0` disables it.
    /// Targeting/chasing still uses `active_radius`, so drones fly closer before firing.
    pub through_wall_radius_tiles: f32,
    /// Search radius (tiles) around the active rally point.
    pub rally_engage_radius_tiles: f32,
    /// Per-drone cooldown (sec) after crossing a portal or switching zones.
    pub portal_cooldown_sec: f32,
    /// Global hold window (sec) before reducing dispatched squad size (prevents oscillation).
    pub dispatch_hold_sec: f32,
    /// Interval (sec) between through-wall direct-hit ticks.
    pub attack_cooldown_sec: f32,
    /// Direct damage dealt per hit by `flying_turret_drone`.
    pub dmg_turret: f32,
    /// Direct damage dealt per hit by `flying_tesla_drone`.
    pub dmg_tesla: f32,
    /// Enable/disable `Through-wall hit:` log emission.
    pub hit_log_enabled: bool,
    /// Minimum seconds between emitted `Through-wall hit:` log lines.
    pub hit_log_interval_sec: f32,
}

impl Default for FlightConfig {
    fn default() -> Self {
        Self {
            outer_pad_tiles: 10.0,
            through_wall_radius_tiles: 8.0,
            rally_engage_radius_tiles: 28.0,
            portal_cooldown_sec: 8.0,
            dispatch_hold_sec: 4.0,
            attack_cooldown_sec: 0.6,
            dmg_turret: 10.0,
            dmg_tesla: 8.0,
            hit_log_enabled: true,
            hit_log_interval_sec: 2.0,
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
                _ => {}
            }
        }
        (cfg, applied)
    }

    pub fn to_cfg_string(&self) -> String {
        format!(
            "# Flight Tech v0.540 hot-reload config (checked every 1.0s)\n\
             # Edit and save while in game; no restart required.\n\
             outer_pad_tiles={}\n\
             through_wall_radius_tiles={}\n\
             rally_engage_radius_tiles={}\n\
             portal_cooldown_sec={}\n\
             dispatch_hold_sec={}\n\
             attack_cooldown_sec={}\n\
             dmg_turret={}\n\
             dmg_tesla={}\n\
             hit_log_enabled={}\n\
             hit_log_interval_sec={}\n",
            self.outer_pad_tiles,
            self.through_wall_radius_tiles,
            self.rally_engage_radius_tiles,
            self.portal_cooldown_sec,
            self.dispatch_hold_sec,
            self.attack_cooldown_sec,
            self.dmg_turret,
            self.dmg_tesla,
            if self.hit_log_enabled { 1 } else { 0 },
            self.hit_log_interval_sec,
        )
    }

    pub fn summary(&self) -> String {
        format!(
            "pad={:.0}t wall_hit={:.0}t rally_r={:.0}t portal_cd={:.1}s dispatch_hold={:.1}s atk_cd={:.2}s dmg=({:.1}/{:.1}) hit_log={}({:.1}s)",
            self.outer_pad_tiles,
            self.through_wall_radius_tiles,
            self.rally_engage_radius_tiles,
            self.portal_cooldown_sec,
            self.dispatch_hold_sec,
            self.attack_cooldown_sec,
            self.dmg_turret,
            self.dmg_tesla,
            if self.hit_log_enabled { "on" } else { "off" },
            self.hit_log_interval_sec,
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

/// Pure check deciding whether a drone may deal silent through-wall direct damage.
pub fn can_through_wall_hit(dist_px: f32, active_radius_px: f32, cfg: &FlightConfig) -> bool {
    if cfg.through_wall_radius_tiles <= 0.0 || !dist_px.is_finite() {
        return false;
    }
    let wall_px = cfg.through_wall_radius_tiles * PX_PER_TILE;
    dist_px <= active_radius_px && dist_px <= wall_px
}

/// Keep a drone in its current zone while its portal cooldown is active (unless forced).
pub fn should_keep_zone_during_cooldown(was_rally: bool, want_rally: bool, cooling: bool) -> bool {
    if cooling {
        was_rally
    } else {
        want_rally
    }
}

/// Global dispatch stabilizer: scales UP immediately for reinforcements, but holds current
/// dispatch count for `hold_sec` before scaling DOWN so a single dead mob never triggers
/// rapid portal ping-pong (`5 -> 4 -> 3 -> 4 -> 3 -> 2`).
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
        // Clamp previous value in case total drones decreased or reserve increased strictly.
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

/// Rate-limits `Through-wall hit:` logs instead of permanently stopping after 15 lines.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_parse_comments_clamps_and_invalid() {
        let txt = r#"
            # comment
            ; semicolon comment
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
        assert_eq!(applied, 7);
        assert_eq!(cfg.through_wall_radius_tiles, 32.0);
        assert_eq!(cfg.outer_pad_tiles, 2.0);
        assert_eq!(cfg.portal_cooldown_sec, 12.5);
        assert_eq!(cfg.dispatch_hold_sec, 6.0);
        assert_eq!(cfg.dmg_turret, 15.0);
        assert_eq!(cfg.dmg_tesla, 8.0);
        assert!(!cfg.hit_log_enabled);
        assert_eq!(cfg.hit_log_interval_sec, 0.2);

        // Round-trip serialization preserves defaults cleanly.
        let def = FlightConfig::default();
        let (reparsed, count) = FlightConfig::parse(&def.to_cfg_string());
        assert_eq!(count, 10);
        assert_eq!(reparsed, def);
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
            // Oscillate desired demand every 0.5s (30 ticks), mimicking rapid wave churn.
            let desired = pattern[(tick / 30) % pattern.len()];
            let cur = hyst.resolve(desired, max_avail, false, hold_sec);
            if cur != last {
                changes += 1;
                last = cur;
            }
        }
        // Without hysteresis, pattern flips 120 times. With 4s hold + instant scale-up, it stays at 5!
        assert_eq!(changes, 0, "dispatch should stay stable at 5 during wave churn");
        assert_eq!(last, 5);
    }

    #[test]
    fn dispatch_hysteresis_scales_up_immediately_and_down_after_hold() {
        let mut hyst = DispatchHysteresis::default();
        assert_eq!(hyst.resolve(3, 10, false, 4.0), 3);

        // Demand drop inside hold window stays at 3.
        hyst.tick(2.0);
        assert_eq!(hyst.resolve(1, 10, false, 4.0), 3);

        // Demand spike scales UP immediately and resets hold timer.
        assert_eq!(hyst.resolve(6, 10, false, 4.0), 6);
        hyst.tick(3.5);
        assert_eq!(hyst.resolve(2, 10, false, 4.0), 6);

        // Once full hold expires, scale DOWN happens once and starts a fresh hold.
        hyst.tick(0.6);
        assert_eq!(hyst.resolve(2, 10, false, 4.0), 2);
        hyst.tick(1.0);
        assert_eq!(hyst.resolve(0, 10, false, 4.0), 2);

        // Manual force always overrides immediately.
        assert_eq!(hyst.resolve(0, 10, true, 4.0), 0);
    }

    #[test]
    fn through_wall_radius_blocks_goblin_shop_snipe() {
        let mut cfg = FlightConfig::default(); // 8.0 tiles
        let active_radius_px = 16.0 * PX_PER_TILE;
        // Real case from slot2/game1.sav: drone at (44.6, 41.6), beholder at (58.5, 40.5) => 13.94t.
        let dist_px = ((58.5f32 - 44.6).hypot(40.5 - 41.6)) * PX_PER_TILE;
        assert!(!can_through_wall_hit(dist_px, active_radius_px, &cfg));

        // Close range (6.0t) is allowed.
        assert!(can_through_wall_hit(6.0 * PX_PER_TILE, active_radius_px, &cfg));

        // Raising config hot-reload radius to 16.0t allows it again.
        cfg.through_wall_radius_tiles = 16.0;
        assert!(can_through_wall_hit(dist_px, active_radius_px, &cfg));

        // Setting 0.0 disables silent through-wall hits completely.
        cfg.through_wall_radius_tiles = 0.0;
        assert!(!can_through_wall_hit(1.0 * PX_PER_TILE, active_radius_px, &cfg));
    }

    #[test]
    fn hit_log_limiter_rate_limits_and_never_stops_at_15() {
        let mut lim = HitLogLimiter::default();
        let mut emitted = Vec::new();
        // 40 hits over 10 seconds (exact 0.25s steps), with 2.0s interval -> 5 emitted lines.
        for _ in 0..40 {
            if let Some(sup) = lim.allow(true, 2.0) {
                emitted.push(sup);
            }
            lim.tick(0.25);
        }
        assert_eq!(emitted.len(), 5, "expected 5 rate-limited emits, got {emitted:?}");
        assert_eq!(emitted[0], 0);
        assert_eq!(emitted[1], 7);
        // Disabled suppresses all lines.
        assert_eq!(lim.allow(false, 2.0), None);
    }

    #[test]
    fn portal_cooldown_prevents_rapid_zone_flip() {
        assert!(should_keep_zone_during_cooldown(true, false, true));
        assert!(!should_keep_zone_during_cooldown(false, true, true));
        assert!(!should_keep_zone_during_cooldown(true, false, false));
        assert!(should_keep_zone_during_cooldown(false, true, false));
    }
}
