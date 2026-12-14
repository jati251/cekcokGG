//! Closed-loop Dynamic Resolution Scaler (`LARP_DRS`).
//!
//! Monitors true base-frame times on the render thread (`dlss::render_frame_begins`)
//! using an exponential moving average (EMA) with hysteresis and a multi-second
//! cooldown, stepping the upscaler render scale across clean DLSS/XeSS/FSR tiers
//! (`0.50` Performance <-> `0.58` Balanced <-> `0.67` Quality <-> `0.77` Ultra Quality,
//! plus a `0.45` emergency floor tier on `pascal-4gb`) to hold a smooth target base
//! frame rate without oscillation or frame-reset stutter.
//!
//! Configuration (`LARP_DRS`):
//! - Unset / `"auto"`: enabled at `30` FPS target on `Console::Pascal4Gb` (floor `0.45`),
//!   `35` FPS on `Console::Handheld` (floor `0.50`), and OFF on desktop profiles
//!   (`Series X`, `Xbox S`, `UltraLight`) to avoid frame-reset stutters.
//! - `"0"` / `"off"` / `"false"` / `"no"`: disabled everywhere.
//! - `"<fps>"` (integer `10..=120`, e.g. `LARP_DRS=60`): enabled with
//!   that target base FPS on any profile.

use std::sync::atomic::{AtomicU32, AtomicU8, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Rolling frametime window size for zero-allocation 1% low (`p99`) tracking.
const FRAMETIME_WINDOW: usize = 128;

/// Minimum collected samples before `p99` influences HyperDRS pressure.
const P99_MIN_SAMPLES: usize = 32;

/// Weight applied to `p99_ms` when blending into effective frametime pressure
/// (`effective_ms = ema_ms.max(p99_ms * P99_PRESSURE_WEIGHT)`). Keeps brief
/// normal variance quiet while reacting to sustained 1% low dips.
const P99_PRESSURE_WEIGHT: f32 = 0.78;

/// EMA frametime multiplier (`1.45x target_ms`) that engages Overdrive fast-path.
const SEVERE_MS_RATIO: f32 = 1.45;

/// Sustained seconds in Overdrive (`ema_ms > 1.45x target_ms`) before fast downshift.
const SEVERE_HOLD_SECS: f32 = 1.0;

/// Closed-loop HyperDRS gearbox state, readable lock-free by HUD & GPU subsystems
/// (e.g. RT TLAS culling or adaptive VRS).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum HyperGear {
    /// On target / ample headroom.
    Cruise = 0,
    /// Moderate sustained frametime or 1% low pressure (stepped down or holding relief).
    Relief = 1,
    /// Severe sustained frametime overrun (> 1.45x target); fast-path downshift active.
    Overdrive = 2,
}

impl HyperGear {
    #[inline]
    pub const fn from_u8(raw: u8) -> Self {
        match raw {
            1 => HyperGear::Relief,
            2 => HyperGear::Overdrive,
            _ => HyperGear::Cruise,
        }
    }

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            HyperGear::Cruise => "DRS",
            HyperGear::Relief => "DRS·RLF",
            HyperGear::Overdrive => "DRS·OVR",
        }
    }
}

/// Lock-free telemetry snapshot published once per frame by HyperDRS.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HyperDrsSnapshot {
    pub active: bool,
    pub target_fps: u32,
    pub ema_ms: f32,
    pub p99_ms: f32,
    pub scale: f32,
    pub gear: HyperGear,
}

static SNAP_TARGET_FPS: AtomicU32 = AtomicU32::new(0);
static SNAP_EMA_MS_X10: AtomicU32 = AtomicU32::new(0);
static SNAP_P99_MS_X10: AtomicU32 = AtomicU32::new(0);
static SNAP_SCALE_X100: AtomicU32 = AtomicU32::new(0);
static SNAP_GEAR: AtomicU8 = AtomicU8::new(0);

/// Returns the current HyperDRS gearbox state in O(1) without locking.
#[inline]
pub fn current_gear() -> HyperGear {
    HyperGear::from_u8(SNAP_GEAR.load(Relaxed))
}

/// Returns the latest lock-free HyperDRS telemetry snapshot.
pub fn snapshot() -> HyperDrsSnapshot {
    let target_fps = SNAP_TARGET_FPS.load(Relaxed);
    HyperDrsSnapshot {
        active: target_fps > 0,
        target_fps,
        ema_ms: SNAP_EMA_MS_X10.load(Relaxed) as f32 / 10.0,
        p99_ms: SNAP_P99_MS_X10.load(Relaxed) as f32 / 10.0,
        scale: SNAP_SCALE_X100.load(Relaxed) as f32 / 100.0,
        gear: current_gear(),
    }
}

fn publish_snapshot(target_fps: u32, ema_ms: f32, p99_ms: f32, scale: f32, gear: HyperGear) {
    SNAP_TARGET_FPS.store(target_fps, Relaxed);
    SNAP_EMA_MS_X10.store((ema_ms.clamp(0.0, 9999.0) * 10.0).round() as u32, Relaxed);
    SNAP_P99_MS_X10.store((p99_ms.clamp(0.0, 9999.0) * 10.0).round() as u32, Relaxed);
    SNAP_SCALE_X100.store((scale.clamp(0.0, 2.0) * 100.0).round() as u32, Relaxed);
    SNAP_GEAR.store(gear as u8, Relaxed);
}

/// Fixed-capacity ring buffer computing 1% low (`p99`) frametime with zero heap allocations.
struct FrametimeWindow {
    samples: [f32; FRAMETIME_WINDOW],
    cursor: usize,
    len: usize,
}

impl FrametimeWindow {
    const fn new() -> Self {
        Self {
            samples: [0.0; FRAMETIME_WINDOW],
            cursor: 0,
            len: 0,
        }
    }

    fn push(&mut self, dt_ms: f32) {
        self.samples[self.cursor] = dt_ms;
        self.cursor = (self.cursor + 1) % FRAMETIME_WINDOW;
        if self.len < FRAMETIME_WINDOW {
            self.len += 1;
        }
    }

    fn clear(&mut self) {
        self.cursor = 0;
        self.len = 0;
    }

    /// Returns the 99th-percentile frametime (ms) across the collected window,
    /// or `None` until at least [`P99_MIN_SAMPLES`] frames have been recorded.
    fn p99_ms(&self) -> Option<f32> {
        if self.len < P99_MIN_SAMPLES {
            return None;
        }
        let mut scratch = [0.0f32; FRAMETIME_WINDOW];
        let slice = &mut scratch[..self.len];
        slice.copy_from_slice(&self.samples[..self.len]);
        // 99th percentile index (e.g. index 126 of 128).
        let idx = ((self.len * 99) / 100).min(self.len - 1);
        let (_, nth, _) = slice.select_nth_unstable_by(idx, f32::total_cmp);
        Some(*nth)
    }
}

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

/// Number of frames ignored after a DRS tier change so upscaler / render-target
/// reallocation hitches never poison `ema_ms` or the 128-frame `p99` window.
const TRANSITION_SETTLE_FRAMES: u8 = 8;

/// Sustained seconds below `target * 0.90` before stepping down one tier.
const STEP_DOWN_HOLD_SECS: f32 = 3.0;

/// Sustained seconds above `target * 1.15` before stepping up one tier.
const STEP_UP_HOLD_SECS: f32 = 6.0;

/// Initial warmup seconds after launch before DRS can adjust scale.
const WARMUP_SECS: f32 = 10.0;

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

/// Parses `LARP_DRS` into an optional target base FPS (`10..=120`).
/// Defaults to `30` FPS on `pascal-4gb`, `35` FPS on `handheld`, and OFF on
/// desktop profiles. Explicit `LARP_DRS` overrides always take precedence.
pub fn parse_target_fps_for_profile(
    raw: Option<&str>,
    handheld: bool,
    pascal_4gb: bool,
    _ultra_light: bool,
    _turbo: bool,
) -> Option<u32> {
    let default = if pascal_4gb {
        Some(crate::pascal::DEFAULT_TARGET_FPS)
    } else if handheld {
        Some(35)
    } else {
        // Desktop profiles (Low / Super Low / Balanced / High) default OFF so
        // DRS never triggers swapchain/DLSS reset hitches; opt-in via LARP_DRS=<fps>.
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
    window: FrametimeWindow,
    last_p99_ms: f32,
    gear: HyperGear,
    elapsed_secs: f32,
    cooldown_secs: f32,
    low_hold_secs: f32,
    severe_hold_secs: f32,
    high_hold_secs: f32,
    settle_frames: u8,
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
            window: FrametimeWindow::new(),
            last_p99_ms: target_ms,
            gear: HyperGear::Cruise,
            elapsed_secs: 0.0,
            cooldown_secs: 0.0,
            low_hold_secs: 0.0,
            severe_hold_secs: 0.0,
            high_hold_secs: 0.0,
            settle_frames: 0,
            initialized: false,
        }
    }

    /// Clears frametime history and ignores the next [`TRANSITION_SETTLE_FRAMES`]
    /// frames after a tier shift so swapchain/upscaler reset spikes cannot trigger
    /// a cascading second downshift.
    fn reset_after_transition(&mut self) {
        self.window.clear();
        self.ema_ms = self.target_ms;
        self.last_p99_ms = self.target_ms;
        self.low_hold_secs = 0.0;
        self.severe_hold_secs = 0.0;
        self.high_hold_secs = 0.0;
        self.settle_frames = TRANSITION_SETTLE_FRAMES;
    }

    #[cfg(test)]
    fn step(&mut self, dt_secs: f32, current_ratio: Option<f32>) -> Option<f32> {
        self.step_with_context(dt_secs, current_ratio, false)
    }

    /// Feeds one base frame delta (`dt_secs`), current render ratio, and whether
    /// VRAM is currently under pressure (`cardmem::under_pressure()`).
    /// Returns `Some(new_scale)` when a tier step should be requested.
    fn step_with_context(
        &mut self,
        dt_secs: f32,
        current_ratio: Option<f32>,
        vram_under_pressure: bool,
    ) -> Option<f32> {
        // Ignore pauses / alt-tab / loading hitches (> 250 ms) or bogus tiny deltas.
        if !dt_secs.is_finite() || dt_secs <= 0.001 || dt_secs > 0.25 {
            return None;
        }
        if let Some(r) = current_ratio {
            if !self.initialized {
                let t = nearest_tier(self.tiers, r);
                self.tier = t;
                // Never scale ABOVE the user's initially chosen quality tier.
                self.max_tier = t;
                self.initialized = true;
            } else if self.cooldown_secs <= 0.0
                && (r - self.tiers[self.tier]).abs() > 0.025
            {
                // User changed upscaler tier live in F10: re-sync DRS ceiling to respect it.
                let t = nearest_tier(self.tiers, r);
                self.tier = t;
                self.max_tier = t;
                self.reset_after_transition();
            }
        }
        self.elapsed_secs += dt_secs;
        if self.cooldown_secs > 0.0 {
            self.cooldown_secs = (self.cooldown_secs - dt_secs).max(0.0);
        }
        if self.settle_frames > 0 {
            self.settle_frames -= 1;
            return None;
        }
        let dt_ms = dt_secs * 1000.0;
        // ~60-frame EMA smoothing (alpha = 1/32) + 128-frame rolling p99 (1% low).
        self.ema_ms = self.ema_ms * (31.0 / 32.0) + dt_ms * (1.0 / 32.0);
        self.window.push(dt_ms);
        let p99_ms = self.window.p99_ms().unwrap_or(self.ema_ms);
        self.last_p99_ms = p99_ms;
        let effective_ms = self.ema_ms.max(p99_ms * P99_PRESSURE_WEIGHT);

        // Hysteresis thresholds:
        // - Severe overrun (Overdrive): EMA > 1.45x target_ms for 1.0s -> fast downshift
        // - Too slow (Relief): effective_ms > target_ms / slow_fps_ratio
        // - Plenty of headroom: effective_ms < target_ms / fast_fps_ratio AND VRAM not pressured
        let slow_ms = self.target_ms / self.policy.slow_fps_ratio;
        let fast_ms = self.target_ms / self.policy.fast_fps_ratio;
        let severe_ms = self.target_ms * SEVERE_MS_RATIO;

        // Update live HyperGear state only once initialized so an inactive DRS
        // never escalates downstream RT culling (`SNAP_GEAR`) while idle.
        self.gear = if !self.initialized {
            HyperGear::Cruise
        } else if self.ema_ms > severe_ms {
            HyperGear::Overdrive
        } else if effective_ms > slow_ms || self.tier < self.max_tier {
            HyperGear::Relief
        } else {
            HyperGear::Cruise
        };

        if self.elapsed_secs < self.policy.warmup_secs
            || self.cooldown_secs > 0.0
            || !self.initialized
        {
            self.low_hold_secs = 0.0;
            self.severe_hold_secs = 0.0;
            self.high_hold_secs = 0.0;
            return None;
        }

        // Severe Overdrive fast-path: downshift in 1.0s instead of waiting 3.0s.
        if self.ema_ms > severe_ms && self.tier > 0 {
            self.severe_hold_secs += dt_secs;
            self.low_hold_secs += dt_secs;
            self.high_hold_secs = 0.0;
            if self.severe_hold_secs >= SEVERE_HOLD_SECS {
                self.tier -= 1;
                self.cooldown_secs = self.policy.cooldown_secs;
                self.reset_after_transition();
                return Some(self.tiers[self.tier].max(self.policy.scale_floor));
            }
        } else if effective_ms > slow_ms && self.tier > 0 {
            self.low_hold_secs += dt_secs;
            self.severe_hold_secs = 0.0;
            self.high_hold_secs = 0.0;
            if self.low_hold_secs >= self.policy.step_down_hold_secs {
                self.tier -= 1;
                self.cooldown_secs = self.policy.cooldown_secs;
                self.reset_after_transition();
                return Some(self.tiers[self.tier].max(self.policy.scale_floor));
            }
        } else if effective_ms < fast_ms && self.tier < self.max_tier && !vram_under_pressure {
            self.high_hold_secs += dt_secs;
            self.low_hold_secs = 0.0;
            self.severe_hold_secs = 0.0;
            if self.high_hold_secs >= self.policy.step_up_hold_secs {
                self.tier += 1;
                self.cooldown_secs = self.policy.cooldown_secs;
                self.reset_after_transition();
                return Some(self.tiers[self.tier].max(self.policy.scale_floor));
            }
        } else {
            self.low_hold_secs = 0.0;
            self.severe_hold_secs = 0.0;
            self.high_hold_secs = 0.0;
        }
        None
    }

    fn current_scale(&self) -> f32 {
        self.tiers[self.tier].max(self.policy.scale_floor)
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
    let vram_pressure = crate::cardmem::under_pressure();
    let decision = state
        .ctrl
        .step_with_context(dt, crate::dlss::upscaler_render_ratio(), vram_pressure);
    publish_snapshot(
        fps,
        state.ctrl.ema_ms,
        state.ctrl.last_p99_ms,
        state.ctrl.current_scale(),
        state.ctrl.gear,
    );
    if let Some(new_scale) = decision {
        tracing::info!(
            target_fps = fps,
            ema_ms = format_args!("{:.1}", state.ctrl.ema_ms),
            p99_ms = format_args!("{:.1}", state.ctrl.last_p99_ms),
            gear = ?state.ctrl.gear,
            vram_pressure,
            new_scale,
            "hyper-drs: adjusting upscaler render scale"
        );
        crate::dlss::ask_scale(f64::from(new_scale));
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Controller, PASCAL_4GB_SCALE_FLOOR, TIERS,
        ULTRA_LIGHT_SCALE_FLOOR, parse_target_fps, parse_target_fps_for,
        parse_target_fps_for_profile, policy_for,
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
        // Desktop ultra-light defaults OFF (avoids reset hitches);
        // pascal-4gb defaults to 30 FPS and takes precedence.
        assert_eq!(
            parse_target_fps_for_profile(None, false, false, true, true),
            None
        );
        assert_eq!(
            parse_target_fps_for_profile(Some("auto"), false, false, true, true),
            None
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
                None,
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

    #[test]
    fn frametime_window_computes_p99_with_wraparound() {
        use super::{FRAMETIME_WINDOW, FrametimeWindow, P99_MIN_SAMPLES};

        let mut w = FrametimeWindow::new();
        for _ in 0..(P99_MIN_SAMPLES - 1) {
            w.push(16.0);
            assert_eq!(w.p99_ms(), None);
        }
        w.push(16.0);
        assert_eq!(w.p99_ms(), Some(16.0));

        // Fill > 1 full ring (200 samples): 126 fast frames + 2 slow 42ms spikes.
        for i in 0..200 {
            let ms = if i >= 198 { 42.0 } else { 15.0 };
            w.push(ms);
        }
        assert_eq!(w.len, FRAMETIME_WINDOW);
        assert_eq!(w.p99_ms(), Some(42.0));
    }

    #[test]
    fn hyper_drs_severe_overdrive_downshifts_fast_and_respects_vram_veto() {
        use super::{HyperGear, TIERS};

        let mut c = Controller::new(60); // target = 16.67 ms, severe > 24.17 ms
        // Warmup 10s at steady 16 ms (62.5 fps).
        for _ in 0..650 {
            assert_eq!(c.step_with_context(0.016, Some(0.67), false), None);
        }
        assert_eq!(c.gear, HyperGear::Cruise);

        // Sudden heavy scene at 30 ms (~33 fps): EMA crosses 24.17ms and Overdrive steps down in ~1s (< 2.5s total).
        let mut frames = 0u32;
        let mut stepped = None;
        for _ in 0..90 {
            frames += 1;
            if let Some(s) = c.step_with_context(0.030, Some(0.67), false) {
                stepped = Some(s);
                break;
            }
        }
        assert_eq!(stepped, Some(TIERS[1]));
        assert_eq!(c.gear, HyperGear::Overdrive);
        assert!(frames < 85, "expected Overdrive fast-path < 85 frames, took {frames}");

        // Fast frames (11 ms) while VRAM is under pressure MUST NOT step back up.
        for _ in 0..1200 {
            assert_eq!(c.step_with_context(0.011, Some(0.58), true), None);
        }

        // Once VRAM pressure clears, controller recovers cleanly to 0.67.
        let mut recovered = None;
        for _ in 0..800 {
            if let Some(s) = c.step_with_context(0.011, Some(0.58), false) {
                recovered = Some(s);
                break;
            }
        }
        assert_eq!(recovered, Some(TIERS[2]));
    }

    #[test]
    fn hyper_drs_reacts_to_sustained_p99_stutter_dips() {
        use super::{HyperGear, TIERS};

        let mut c = Controller::new(40); // target = 25.0 ms, slow > 27.78 ms
        // Warmup 10s at steady 24 ms (41.7 fps).
        for _ in 0..430 {
            assert_eq!(c.step_with_context(0.024, Some(0.67), false), None);
        }
        // Average stays ~25ms (under slow_ms = 27.78ms), but periodic 42ms stutter spikes
        // push p99 to 42ms -> effective_ms = 42 * 0.78 = 32.76ms > slow_ms -> steps down!
        let mut stepped = None;
        for i in 0..300 {
            let dt = if i % 25 == 0 { 0.042 } else { 0.024 };
            if let Some(s) = c.step_with_context(dt, Some(0.67), false) {
                stepped = Some(s);
                break;
            }
        }
        assert_eq!(stepped, Some(TIERS[1]));
        assert_eq!(c.gear, HyperGear::Relief);
    }

    #[test]
    fn hyper_drs_snapshot_round_trips_lock_free() {
        use super::{HyperGear, current_gear, publish_snapshot, snapshot};

        publish_snapshot(60, 16.4, 24.8, 0.58, HyperGear::Relief);
        let s = snapshot();
        assert!(s.active);
        assert_eq!(s.target_fps, 60);
        assert!((s.ema_ms - 16.4).abs() < 0.15);
        assert!((s.p99_ms - 24.8).abs() < 0.15);
        assert!((s.scale - 0.58).abs() < 0.02);
        assert_eq!(s.gear, HyperGear::Relief);
        assert_eq!(current_gear(), HyperGear::Relief);
    }

    #[test]
    fn hyper_drs_ignores_post_transition_reset_spikes() {
        use super::TIERS;

        let mut c = Controller::new(60); // target = 16.67 ms
        // Warmup 10s at steady 16 ms on Quality (0.67).
        for _ in 0..640 {
            assert_eq!(c.step_with_context(0.016, Some(0.67), false), None);
        }
        // Sustain slow frames (~22 ms) until it steps down once to Balanced (0.58).
        let mut stepped = None;
        for _ in 0..200 {
            if let Some(s) = c.step_with_context(0.022, Some(0.67), false) {
                stepped = Some(s);
                break;
            }
        }
        assert_eq!(stepped, Some(TIERS[1]));

        // Simulate 4 heavy 200 ms upscaler/RT reset spikes right after the transition.
        for _ in 0..4 {
            assert_eq!(c.step_with_context(0.200, Some(0.58), false), None);
        }
        // Now gameplay runs smoothly at 16 ms on Balanced (0.58) for 10 seconds:
        // must NOT cascade into Performance (0.50) due to poisoned p99/EMA.
        for _ in 0..600 {
            let decision = c.step_with_context(0.016, Some(0.58), false);
            assert_ne!(
                decision,
                Some(TIERS[0]),
                "post-transition reset spikes must not poison p99 and cause a cascading downshift"
            );
        }
    }
}
