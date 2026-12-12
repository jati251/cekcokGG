//! Closed-loop Dynamic Resolution Scaler (`LARP_DRS`).
//!
//! Monitors true base-frame times on the render thread (`dlss::render_frame_begins`)
//! using an exponential moving average (EMA) with hysteresis and a multi-second
//! cooldown, stepping the upscaler render scale across clean DLSS/XeSS/FSR tiers
//! (`0.50` Performance <-> `0.58` Balanced <-> `0.67` Quality <-> `0.77` Ultra Quality,
//! plus a `0.45` emergency floor tier on `pascal-4gb`) to hold a smooth target base
//! frame rate without oscillation or frame-reset stutter.
//!
//! Also provides [`velocity_scale_relief`] for smooth, up-to-10% render-scale
//! trimming during fast camera turns / high-speed motion with clean recovery
//! when stationary.
//!
//! Configuration (`LARP_DRS`):
//! - Unset / `"auto"`: enabled at `30` FPS target on `Console::Pascal4Gb` (floor `0.45`),
//!   `35` FPS on `Console::Handheld` (floor `0.50`), `15` FPS emergency floor on
//!   `Console::UltraLight` (floor `0.50`, only steps down when FPS drops to ~15 FPS),
//!   and OFF on other desktop profiles.
//! - `"0"` / `"off"` / `"false"` / `"no"`: disabled everywhere.
//! - `"<fps>"` (integer `10..=120`, e.g. `LARP_DRS=15` or `LARP_DRS=60`): enabled with
//!   that target base FPS on any profile.

use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Clean discrete upscaler render-scale tiers (Performance -> Ultra Quality).
const TIERS: [f32; 4] = [0.50, 0.58, 0.67, 0.77];

/// Extended upscaler render-scale tiers for `pascal-4gb`, adding a `0.45`
/// emergency floor below Performance (`0.50`).
const PASCAL_TIERS: [f32; 5] = [0.45, 0.50, 0.58, 0.67, 0.77];

/// Default render-scale floor for `pascal-4gb` (GTX 1050 Ti / 4 GB GDDR5).
pub const PASCAL_4GB_SCALE_FLOOR: f32 = 0.45;

/// Default render-scale floor for `ultra-light` (RTX 20/30/40 RAGE Diet).
pub const ULTRA_LIGHT_SCALE_FLOOR: f32 = 0.50;

/// Default render-scale floor for standard / handheld profiles.
pub const DEFAULT_SCALE_FLOOR: f32 = 0.50;

/// Default emergency target base FPS for `ultra-light` when `LARP_DRS` is unset/`"auto"`:
/// leaves the user's chosen upscaler mode untouched unless FPS drops to ~15 FPS.
pub const ULTRA_LIGHT_DEFAULT_TARGET_FPS: u32 = 15;

/// Minimum wall-clock seconds between consecutive scale resets so the title's
/// `frame_reset_request` never oscillates or causes noticeable hitches.
const COOLDOWN_SECS: f32 = 5.0;

/// Sustained seconds below `target * 0.90` before stepping down one tier.
const STEP_DOWN_HOLD_SECS: f32 = 3.0;

/// Sustained seconds above `target * 1.15` before stepping up one tier.
const STEP_UP_HOLD_SECS: f32 = 6.0;

/// Initial warmup seconds after launch before DRS can adjust scale.
const WARMUP_SECS: f32 = 10.0;

/// Angular velocity (rad/s) below which velocity-aware DRS applies zero trim.
pub const VEL_RELIEF_DEADZONE_RAD_S: f32 = 0.35;

/// Angular velocity (rad/s) at or above which full 10% velocity relief is applied.
pub const VEL_RELIEF_SATURATION_RAD_S: f32 = 3.0;

/// Maximum fractional render-scale trim (10%) during high-speed camera motion.
pub const VEL_RELIEF_MAX_TRIM: f32 = 0.10;

/// Profile-tuned DRS floor and hysteresis timing parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrsPolicy {
    pub scale_floor: f32,
    pub cooldown_secs: f32,
    pub step_down_hold_secs: f32,
    pub step_up_hold_secs: f32,
    pub warmup_secs: f32,
    /// Fraction of target FPS below which DRS steps down (e.g. `0.90`).
    pub slow_fps_ratio: f32,
    /// Fraction of target FPS above which DRS steps back up (e.g. `1.15`).
    pub fast_fps_ratio: f32,
}

impl Default for DrsPolicy {
    fn default() -> Self {
        Self {
            scale_floor: DEFAULT_SCALE_FLOOR,
            cooldown_secs: COOLDOWN_SECS,
            step_down_hold_secs: STEP_DOWN_HOLD_SECS,
            step_up_hold_secs: STEP_UP_HOLD_SECS,
            warmup_secs: WARMUP_SECS,
            slow_fps_ratio: 0.90,
            fast_fps_ratio: 1.15,
        }
    }
}

/// Returns clean, safe DRS floor & hysteresis defaults for the given profile flags.
/// `pascal_4gb` takes precedence over `ultra_light` when both are set.
pub const fn policy_for(pascal_4gb: bool, ultra_light: bool) -> DrsPolicy {
    if pascal_4gb {
        DrsPolicy {
            scale_floor: PASCAL_4GB_SCALE_FLOOR,
            cooldown_secs: 4.0,
            step_down_hold_secs: 2.5,
            step_up_hold_secs: STEP_UP_HOLD_SECS,
            warmup_secs: WARMUP_SECS,
            slow_fps_ratio: 0.90,
            fast_fps_ratio: 1.15,
        }
    } else if ultra_light {
        DrsPolicy {
            scale_floor: ULTRA_LIGHT_SCALE_FLOOR,
            cooldown_secs: COOLDOWN_SECS,
            step_down_hold_secs: STEP_DOWN_HOLD_SECS,
            step_up_hold_secs: STEP_UP_HOLD_SECS,
            warmup_secs: WARMUP_SECS,
            // Emergency 15 FPS rescue: trigger right below 15 FPS, recover cleanly above 18 FPS.
            slow_fps_ratio: 0.98,
            fast_fps_ratio: 1.20,
        }
    } else {
        DrsPolicy {
            scale_floor: DEFAULT_SCALE_FLOOR,
            cooldown_secs: COOLDOWN_SECS,
            step_down_hold_secs: STEP_DOWN_HOLD_SECS,
            step_up_hold_secs: STEP_UP_HOLD_SECS,
            warmup_secs: WARMUP_SECS,
            slow_fps_ratio: 0.90,
            fast_fps_ratio: 1.15,
        }
    }
}

/// Active DRS floor & hysteresis policy for the current console profile.
pub fn active_policy() -> DrsPolicy {
    policy_for(
        crate::console::is_pascal_4gb(),
        crate::console::is_ultra_light(),
    )
}

/// Smoothly trims `base_scale` by up to 10% during fast camera turns or
/// high-speed motion, clamped safely to `[floor, base_scale]`, and recovers
/// cleanly to `base_scale` when stationary.
///
/// Guards against `NaN`, `±Infinity`, and negative inputs:
/// - Non-finite or negative/deadzone `angular_vel_rad_s` applies zero trim.
/// - Non-finite or non-positive `base_scale` falls back safely to `floor`.
/// - Non-finite `floor` falls back to [`DEFAULT_SCALE_FLOOR`]; valid `floor`
///   is clamped to `[0.25, 1.0]`.
pub fn velocity_scale_relief(angular_vel_rad_s: f32, base_scale: f32, floor: f32) -> f32 {
    let safe_floor = if floor.is_finite() {
        floor.clamp(0.25, 1.0)
    } else {
        DEFAULT_SCALE_FLOOR
    };
    if !base_scale.is_finite() || base_scale <= 0.0 {
        return safe_floor;
    }
    let safe_base = base_scale.clamp(safe_floor, 1.0);
    if !angular_vel_rad_s.is_finite() || angular_vel_rad_s <= VEL_RELIEF_DEADZONE_RAD_S {
        return safe_base;
    }
    let t = ((angular_vel_rad_s - VEL_RELIEF_DEADZONE_RAD_S)
        / (VEL_RELIEF_SATURATION_RAD_S - VEL_RELIEF_DEADZONE_RAD_S))
        .clamp(0.0, 1.0);
    // Cubic smoothstep for C1-continuous onset and recovery.
    let smooth = t * t * (3.0 - 2.0 * t);
    let factor = 1.0 - VEL_RELIEF_MAX_TRIM * smooth;
    (safe_base * factor).clamp(safe_floor, safe_base)
}

/// Parses `LARP_DRS` into an optional target base FPS (`20..=120`) for all profiles.
/// Parses `LARP_DRS` into an optional target base FPS (`10..=120`).
/// Defaults to `30` FPS on `pascal-4gb`, `35` FPS on `handheld`, and `15` FPS
/// emergency rescue on `ultra-light`. Explicit `LARP_DRS` overrides always take precedence.
pub fn parse_target_fps_for_profile(
    raw: Option<&str>,
    handheld: bool,
    pascal_4gb: bool,
    ultra_light: bool,
    _turbo: bool,
) -> Option<u32> {
    let default = if pascal_4gb {
        Some(crate::pascal::DEFAULT_TARGET_FPS)
    } else if handheld {
        Some(35)
    } else if ultra_light {
        Some(ULTRA_LIGHT_DEFAULT_TARGET_FPS)
    } else {
        None
    };
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return default;
    };
    if s.eq_ignore_ascii_case("auto") {
        return default;
    }
    if matches!(s.to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no") {
        return None;
    }
    s.parse::<u32>()
        .ok()
        .filter(|&fps| (10..=120).contains(&fps))
        .or(default)
}

/// Parses `LARP_DRS` into an optional target base FPS (`20..=120`).
/// Defaults to `30` FPS on `pascal-4gb` (stable 30 FPS / 40 FPS configurable)
/// and `35` FPS on `handheld`.
pub fn parse_target_fps_for(
    raw: Option<&str>,
    handheld: bool,
    pascal_4gb: bool,
    turbo: bool,
) -> Option<u32> {
    parse_target_fps_for_profile(raw, handheld, pascal_4gb, false, turbo)
}

/// Parses `LARP_DRS` into an optional target base FPS (`20..=120`).
pub fn parse_target_fps(raw: Option<&str>, handheld: bool, turbo: bool) -> Option<u32> {
    parse_target_fps_for(raw, handheld, false, turbo)
}

/// Active DRS target base FPS for this process, or `None` when disabled.
pub fn target_fps() -> Option<u32> {
    static TARGET: OnceLock<Option<u32>> = OnceLock::new();
    *TARGET.get_or_init(|| {
        let raw = std::env::var("LARP_DRS").ok();
        let target = parse_target_fps_for_profile(
            raw.as_deref(),
            crate::console::is_handheld(),
            crate::console::is_pascal_4gb(),
            crate::console::is_ultra_light(),
            crate::console::is_turbo(),
        );
        if let Some(fps) = target {
            let policy = active_policy();
            tracing::info!(
                target_fps = fps,
                scale_floor = policy.scale_floor,
                cooldown_secs = policy.cooldown_secs,
                "drs: closed-loop dynamic resolution scaling enabled (LARP_DRS)"
            );
        }
        target
    })
}

/// Maps a current render ratio to the nearest index in `tiers`.
fn nearest_tier(tiers: &[f32], ratio: f32) -> usize {
    tiers
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| ((*a - ratio).abs()).total_cmp(&((*b - ratio).abs())))
        .map_or(tiers.len().saturating_sub(2), |(i, _)| i)
}

struct Controller {
    target_ms: f32,
    tiers: &'static [f32],
    policy: DrsPolicy,
    tier: usize,
    max_tier: usize,
    ema_ms: f32,
    elapsed_secs: f32,
    cooldown_secs: f32,
    low_hold_secs: f32,
    high_hold_secs: f32,
    initialized: bool,
}

impl Controller {
    #[cfg(test)]
    fn new(target_fps: u32) -> Self {
        Self::with_policy(target_fps, DrsPolicy::default())
    }

    fn with_policy(target_fps: u32, policy: DrsPolicy) -> Self {
        let target_ms = 1000.0 / (target_fps.max(1) as f32);
        let tiers: &'static [f32] = if policy.scale_floor < DEFAULT_SCALE_FLOOR {
            &PASCAL_TIERS
        } else {
            &TIERS
        };
        let default_tier = tiers.len().saturating_sub(2);
        Self {
            target_ms,
            tiers,
            policy,
            tier: default_tier,
            max_tier: default_tier,
            ema_ms: target_ms,
            elapsed_secs: 0.0,
            cooldown_secs: 0.0,
            low_hold_secs: 0.0,
            high_hold_secs: 0.0,
            initialized: false,
        }
    }

    /// Feeds one base frame delta (`dt_secs`) and current render ratio.
    /// Returns `Some(new_scale)` when a tier step should be requested.
    fn step(&mut self, dt_secs: f32, current_ratio: Option<f32>) -> Option<f32> {
        // Ignore pauses / alt-tab / loading hitches (> 250 ms) or bogus tiny deltas.
        if !dt_secs.is_finite() || dt_secs <= 0.001 || dt_secs > 0.25 {
            return None;
        }
        if !self.initialized
            && let Some(r) = current_ratio
        {
            let t = nearest_tier(self.tiers, r);
            self.tier = t;
            // Never scale ABOVE the user's initially chosen quality tier.
            self.max_tier = t;
            self.initialized = true;
        }
        let dt_ms = dt_secs * 1000.0;
        // ~60-frame EMA smoothing (alpha = 1/32).
        self.ema_ms = self.ema_ms * (31.0 / 32.0) + dt_ms * (1.0 / 32.0);
        self.elapsed_secs += dt_secs;
        if self.cooldown_secs > 0.0 {
            self.cooldown_secs = (self.cooldown_secs - dt_secs).max(0.0);
        }
        if self.elapsed_secs < self.policy.warmup_secs
            || self.cooldown_secs > 0.0
            || !self.initialized
        {
            self.low_hold_secs = 0.0;
            self.high_hold_secs = 0.0;
            return None;
        }

        // Hysteresis thresholds:
        // - Too slow: frame time > target_ms / slow_fps_ratio (FPS < 90% of target)
        // - Plenty of headroom: frame time < target_ms / fast_fps_ratio (FPS > 115% of target)
        let slow_ms = self.target_ms / self.policy.slow_fps_ratio;
        let fast_ms = self.target_ms / self.policy.fast_fps_ratio;

        if self.ema_ms > slow_ms && self.tier > 0 {
            self.low_hold_secs += dt_secs;
            self.high_hold_secs = 0.0;
            if self.low_hold_secs >= self.policy.step_down_hold_secs {
                self.tier -= 1;
                self.low_hold_secs = 0.0;
                self.cooldown_secs = self.policy.cooldown_secs;
                return Some(self.tiers[self.tier].max(self.policy.scale_floor));
            }
        } else if self.ema_ms < fast_ms && self.tier < self.max_tier {
            self.high_hold_secs += dt_secs;
            self.low_hold_secs = 0.0;
            if self.high_hold_secs >= self.policy.step_up_hold_secs {
                self.tier += 1;
                self.high_hold_secs = 0.0;
                self.cooldown_secs = self.policy.cooldown_secs;
                return Some(self.tiers[self.tier].max(self.policy.scale_floor));
            }
        } else {
            self.low_hold_secs = 0.0;
            self.high_hold_secs = 0.0;
        }
        None
    }
}

struct LiveState {
    last: Option<Instant>,
    ctrl: Controller,
}

/// Called once per base rendered frame on the title's render thread
/// (`dlss::render_frame_begins`). Zero overhead when `LARP_DRS` is off.
pub(crate) fn on_frame() {
    let Some(fps) = target_fps() else {
        return;
    };
    if !crate::dlss::live() {
        return;
    }
    static STATE: OnceLock<Mutex<LiveState>> = OnceLock::new();
    let mutex = STATE.get_or_init(|| {
        Mutex::new(LiveState {
            last: None,
            ctrl: Controller::with_policy(fps, active_policy()),
        })
    });
    let Ok(mut state) = mutex.try_lock() else {
        return;
    };
    let now = Instant::now();
    let Some(prev) = state.last.replace(now) else {
        return;
    };
    let dt = now.duration_since(prev).as_secs_f32();
    if let Some(new_scale) = state.ctrl.step(dt, crate::dlss::render_ratio()) {
        tracing::info!(
            target_fps = fps,
            ema_ms = format_args!("{:.1}", state.ctrl.ema_ms),
            new_scale,
            "drs: adjusting upscaler render scale"
        );
        crate::dlss::ask_scale(f64::from(new_scale));
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Controller, DEFAULT_SCALE_FLOOR, PASCAL_4GB_SCALE_FLOOR, TIERS,
        ULTRA_LIGHT_DEFAULT_TARGET_FPS, ULTRA_LIGHT_SCALE_FLOOR, VEL_RELIEF_DEADZONE_RAD_S,
        VEL_RELIEF_SATURATION_RAD_S, parse_target_fps, parse_target_fps_for,
        parse_target_fps_for_profile, policy_for, velocity_scale_relief,
    };

    #[test]
    fn parse_target_fps_honors_handheld_default_and_overrides() {
        assert_eq!(parse_target_fps(None, false, false), None);
        assert_eq!(parse_target_fps(None, false, true), None);
        assert_eq!(parse_target_fps(None, true, true), Some(35));
        assert_eq!(parse_target_fps(Some("auto"), true, true), Some(35));
        assert_eq!(parse_target_fps(Some("auto"), false, true), None);
        assert_eq!(parse_target_fps(Some("0"), true, true), None);
        assert_eq!(parse_target_fps(Some("off"), false, true), None);
        assert_eq!(parse_target_fps(Some("50"), false, false), Some(50));
        assert_eq!(parse_target_fps(Some("60"), true, true), Some(60));
        // Out of range falls back to default.
        assert_eq!(parse_target_fps(Some("5"), false, false), None);
        assert_eq!(parse_target_fps(Some("5"), false, true), None);
        assert_eq!(parse_target_fps(Some("5"), true, true), Some(35));
        assert_eq!(parse_target_fps_for(None, false, true, true), Some(30));
        assert_eq!(parse_target_fps_for(Some("40"), false, true, true), Some(40));
        assert_eq!(parse_target_fps_for(Some("off"), false, true, true), None);
    }

    #[test]
    fn parse_target_fps_for_profile_covers_pascal_ultra_light_and_malformed_env() {
        // Desktop ultra-light defaults to 15 FPS emergency rescue;
        // pascal-4gb defaults to 30 FPS and takes precedence.
        assert_eq!(
            parse_target_fps_for_profile(None, false, false, true, true),
            Some(ULTRA_LIGHT_DEFAULT_TARGET_FPS)
        );
        assert_eq!(
            parse_target_fps_for_profile(Some("auto"), false, false, true, true),
            Some(ULTRA_LIGHT_DEFAULT_TARGET_FPS)
        );
        assert_eq!(
            parse_target_fps_for_profile(None, false, true, true, true),
            Some(30)
        );

        // Explicit LARP_DRS overrides always win on both pascal-4gb and ultra-light.
        for off in ["0", "off", "OFF", "false", "no"] {
            assert_eq!(
                parse_target_fps_for_profile(Some(off), false, true, false, true),
                None
            );
            assert_eq!(
                parse_target_fps_for_profile(Some(off), false, false, true, true),
                None
            );
        }
        assert_eq!(
            parse_target_fps_for_profile(Some("45"), false, true, false, true),
            Some(45)
        );
        assert_eq!(
            parse_target_fps_for_profile(Some("90"), false, false, true, true),
            Some(90)
        );

        // Malformed / out-of-range env values safely fall back to profile default.
        for bad in ["", "   ", "abc", "-30", "NaN", "inf", "9", "121", "999999"] {
            assert_eq!(
                parse_target_fps_for_profile(Some(bad), false, true, false, true),
                Some(30),
                "pascal-4gb fallback failed for {bad:?}"
            );
            assert_eq!(
                parse_target_fps_for_profile(Some(bad), false, false, true, true),
                Some(ULTRA_LIGHT_DEFAULT_TARGET_FPS),
                "ultra-light fallback failed for {bad:?}"
            );
            assert_eq!(
                parse_target_fps_for_profile(Some(bad), false, false, false, false),
                None,
                "desktop fallback failed for {bad:?}"
            );
        }
    }

    #[test]
    fn velocity_scale_relief_trims_smoothly_clamps_to_floor_and_recovers() {
        // Stationary and within deadzone: exact base_scale (clean recovery).
        assert_eq!(velocity_scale_relief(0.0, 0.67, ULTRA_LIGHT_SCALE_FLOOR), 0.67);
        assert_eq!(
            velocity_scale_relief(VEL_RELIEF_DEADZONE_RAD_S, 0.67, ULTRA_LIGHT_SCALE_FLOOR),
            0.67
        );

        // Midpoint angular velocity trims smoothly by 5% (half of 10%).
        let mid_vel = 0.5 * (VEL_RELIEF_DEADZONE_RAD_S + VEL_RELIEF_SATURATION_RAD_S);
        let mid_scale = velocity_scale_relief(mid_vel, 0.67, ULTRA_LIGHT_SCALE_FLOOR);
        assert!((mid_scale - 0.67 * 0.95).abs() < 1e-5, "got {mid_scale}");

        // Saturated fast turn trims by full 10%.
        let fast_scale = velocity_scale_relief(
            VEL_RELIEF_SATURATION_RAD_S + 2.0,
            0.67,
            ULTRA_LIGHT_SCALE_FLOOR,
        );
        assert!((fast_scale - 0.67 * 0.90).abs() < 1e-5, "got {fast_scale}");

        // Monotonically non-increasing with velocity and recovers smoothly when slowing down.
        let mut prev = 1.0f32;
        for step in 0..=40 {
            let vel = step as f32 * 0.1;
            let s = velocity_scale_relief(vel, 0.67, PASCAL_4GB_SCALE_FLOOR);
            assert!(s <= prev + 1e-6, "non-monotonic at vel={vel}: {s} > {prev}");
            prev = s;
        }
        assert_eq!(velocity_scale_relief(0.0, 0.67, PASCAL_4GB_SCALE_FLOOR), 0.67);

        // Clamped strictly to profile floors (0.45 in pascal-4gb, 0.50 in ultra-light).
        assert_eq!(
            velocity_scale_relief(5.0, 0.50, PASCAL_4GB_SCALE_FLOOR),
            PASCAL_4GB_SCALE_FLOOR
        );
        assert_eq!(
            velocity_scale_relief(5.0, 0.46, PASCAL_4GB_SCALE_FLOOR),
            PASCAL_4GB_SCALE_FLOOR
        );
        assert_eq!(
            velocity_scale_relief(5.0, 0.50, ULTRA_LIGHT_SCALE_FLOOR),
            ULTRA_LIGHT_SCALE_FLOOR
        );
        assert_eq!(
            velocity_scale_relief(5.0, 0.52, ULTRA_LIGHT_SCALE_FLOOR),
            ULTRA_LIGHT_SCALE_FLOOR
        );
    }

    #[test]
    fn velocity_scale_relief_guards_nan_inf_and_negative_inputs() {
        for bad_vel in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.01, -100.0] {
            let s = velocity_scale_relief(bad_vel, 0.67, PASCAL_4GB_SCALE_FLOOR);
            assert!(s.is_finite(), "non-finite output for vel={bad_vel:?}");
            assert_eq!(s, 0.67, "invalid vel={bad_vel:?} must apply zero trim");
        }

        for bad_base in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -0.5] {
            let s = velocity_scale_relief(2.0, bad_base, PASCAL_4GB_SCALE_FLOOR);
            assert!(s.is_finite());
            assert_eq!(s, PASCAL_4GB_SCALE_FLOOR);
        }

        // Bad floor falls back to DEFAULT_SCALE_FLOOR and still stays finite & clamped.
        for bad_floor in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let s = velocity_scale_relief(5.0, 0.50, bad_floor);
            assert!(s.is_finite());
            assert_eq!(s, DEFAULT_SCALE_FLOOR);
        }
    }

    #[test]
    fn profile_policies_enforce_safe_floors_and_hysteresis() {
        let pascal = policy_for(true, false);
        assert_eq!(pascal.scale_floor, PASCAL_4GB_SCALE_FLOOR);
        assert!(pascal.cooldown_secs >= 3.0);
        assert!(pascal.step_up_hold_secs > pascal.step_down_hold_secs);
        assert!(pascal.slow_fps_ratio < 1.0 && pascal.fast_fps_ratio > 1.0);

        let ultra = policy_for(false, true);
        assert_eq!(ultra.scale_floor, ULTRA_LIGHT_SCALE_FLOOR);
        assert!(ultra.cooldown_secs >= 4.0);
        assert!(ultra.step_up_hold_secs > ultra.step_down_hold_secs);

        // Pascal controller can step down to the 0.45 emergency floor, while ultra-light stops at 0.50.
        let mut pc = Controller::with_policy(30, pascal);
        // Warmup 10s at 45ms (22 fps) starting at 0.50.
        for _ in 0..250 {
            let _ = pc.step(0.045, Some(0.50));
        }
        let mut stepped = None;
        for _ in 0..100 {
            if let Some(s) = pc.step(0.045, Some(0.50)) {
                stepped = Some(s);
                break;
            }
        }
        assert_eq!(stepped, Some(PASCAL_4GB_SCALE_FLOOR));

        let mut uc = Controller::with_policy(60, ultra);
        for _ in 0..500 {
            assert_eq!(uc.step(0.025, Some(0.50)), None);
        }
    }

    #[test]
    fn controller_steps_down_on_sustained_slow_frames_and_recovers_with_hysteresis() {
        let mut c = Controller::new(40); // target = 25.0 ms, slow > 27.78 ms, fast < 21.74 ms
        // Warmup 10s at 33.3 ms (30 fps) -> must not step during warmup.
        for _ in 0..310 {
            assert_eq!(c.step(0.0333, Some(0.67)), None);
        }
        // Sustained 33.3 ms for ~3.2s -> steps down from 0.67 (tier 2) to 0.58 (tier 1).
        let mut stepped = None;
        for _ in 0..120 {
            if let Some(s) = c.step(0.0333, Some(0.67)) {
                stepped = Some(s);
                break;
            }
        }
        assert_eq!(stepped, Some(TIERS[1]));

        // Cooldown prevents immediate second step.
        for _ in 0..60 {
            assert_eq!(c.step(0.0333, Some(0.58)), None);
        }

        // Fast frames (18 ms = 55 fps) past cooldown + 6s hold -> steps back up to 0.67 (never above max_tier).
        let mut recovered = None;
        for _ in 0..800 {
            if let Some(s) = c.step(0.018, Some(0.58)) {
                recovered = Some(s);
                break;
            }
        }
        assert_eq!(recovered, Some(TIERS[2]));

        // Even faster frames (10 ms = 100 fps) never exceed user's initial 0.67 tier.
        for _ in 0..1000 {
            assert_eq!(c.step(0.010, Some(0.67)), None);
        }
    }
}
