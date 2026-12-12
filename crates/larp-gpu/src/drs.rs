//! Closed-loop Dynamic Resolution Scaler (`LARP_DRS`).
//!
//! Monitors true base-frame times on the render thread (`dlss::render_frame_begins`)
//! using an exponential moving average (EMA) with hysteresis and a multi-second
//! cooldown, stepping the upscaler render scale across clean DLSS/XeSS/FSR tiers
//! (`0.50` Performance <-> `0.58` Balanced <-> `0.67` Quality <-> `0.77` Ultra Quality)
//! to hold a smooth target base frame rate without oscillation or frame-reset stutter.
//!
//! Configuration (`LARP_DRS`):
//! - Unset / `"auto"`: enabled at `35` FPS target on `Console::Handheld`, OFF on desktop.
//! - `"0"` / `"off"` / `"false"` / `"no"`: disabled everywhere.
//! - `"<fps>"` (integer `20..=120`, e.g. `LARP_DRS=45` or `LARP_DRS=60`): enabled with
//!   that target base FPS on any profile.

use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Clean discrete upscaler render-scale tiers (Performance -> Ultra Quality).
const TIERS: [f32; 4] = [0.50, 0.58, 0.67, 0.77];

/// Minimum wall-clock seconds between consecutive scale resets so the title's
/// `frame_reset_request` never oscillates or causes noticeable hitches.
const COOLDOWN_SECS: f32 = 5.0;

/// Sustained seconds below `target * 0.90` before stepping down one tier.
const STEP_DOWN_HOLD_SECS: f32 = 3.0;

/// Sustained seconds above `target * 1.15` before stepping up one tier.
const STEP_UP_HOLD_SECS: f32 = 6.0;

/// Initial warmup seconds after launch before DRS can adjust scale.
const WARMUP_SECS: f32 = 10.0;

/// Parses `LARP_DRS` into an optional target base FPS (`20..=120`).
/// Defaults to `30` FPS on `pascal-4gb` (stable 30 FPS / 40 FPS configurable)
/// and `35` FPS on `handheld`.
pub fn parse_target_fps_for(
    raw: Option<&str>,
    handheld: bool,
    pascal_4gb: bool,
    _turbo: bool,
) -> Option<u32> {
    let default = if pascal_4gb {
        Some(crate::pascal::DEFAULT_TARGET_FPS)
    } else if handheld {
        Some(35)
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
        .filter(|&fps| (20..=120).contains(&fps))
        .or(default)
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
        let target = parse_target_fps_for(
            raw.as_deref(),
            crate::console::is_handheld(),
            crate::console::is_pascal_4gb(),
            crate::console::is_turbo(),
        );
        if let Some(fps) = target {
            tracing::info!(
                target_fps = fps,
                "drs: closed-loop dynamic resolution scaling enabled (LARP_DRS)"
            );
        }
        target
    })
}

/// Maps a current render ratio to the nearest index in [`TIERS`].
fn nearest_tier(ratio: f32) -> usize {
    TIERS
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| ((*a - ratio).abs()).total_cmp(&((*b - ratio).abs())))
        .map_or(2, |(i, _)| i)
}

struct Controller {
    target_ms: f32,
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
    fn new(target_fps: u32) -> Self {
        let target_ms = 1000.0 / (target_fps as f32);
        Self {
            target_ms,
            tier: 2,
            max_tier: 2,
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
            let t = nearest_tier(r);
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
        if self.elapsed_secs < WARMUP_SECS || self.cooldown_secs > 0.0 || !self.initialized {
            self.low_hold_secs = 0.0;
            self.high_hold_secs = 0.0;
            return None;
        }

        // Hysteresis thresholds:
        // - Too slow: frame time > target_ms / 0.90 (FPS < 90% of target)
        // - Plenty of headroom: frame time < target_ms / 1.15 (FPS > 115% of target)
        let slow_ms = self.target_ms / 0.90;
        let fast_ms = self.target_ms / 1.15;

        if self.ema_ms > slow_ms && self.tier > 0 {
            self.low_hold_secs += dt_secs;
            self.high_hold_secs = 0.0;
            if self.low_hold_secs >= STEP_DOWN_HOLD_SECS {
                self.tier -= 1;
                self.low_hold_secs = 0.0;
                self.cooldown_secs = COOLDOWN_SECS;
                return Some(TIERS[self.tier]);
            }
        } else if self.ema_ms < fast_ms && self.tier < self.max_tier {
            self.high_hold_secs += dt_secs;
            self.low_hold_secs = 0.0;
            if self.high_hold_secs >= STEP_UP_HOLD_SECS {
                self.tier += 1;
                self.high_hold_secs = 0.0;
                self.cooldown_secs = COOLDOWN_SECS;
                return Some(TIERS[self.tier]);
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
            ctrl: Controller::new(fps),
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
    use super::{Controller, TIERS, parse_target_fps};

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
        assert_eq!(super::parse_target_fps_for(None, false, true, true), Some(30));
        assert_eq!(super::parse_target_fps_for(Some("40"), false, true, true), Some(40));
        assert_eq!(super::parse_target_fps_for(Some("off"), false, true, true), None);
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
