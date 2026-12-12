//! Temporal Non-RT Compute Throttler (`LARP_COMPUTE_THROTTLE`) and
//! 4-Frame Staggered Compute Decimation (`LARP_STAGGER_COMPUTE`).
//!
//! 1. Volumetric local-light raymarching (`GatherRaymarchedLocalLightsClassified0..31`):
//!    - Half-rate on `Turbo` (`pc-optimized` default) and `Handheld` (even frames).
//!    - 100% bypassed (`BypassVolumetrics`) on `ultra-light` and `pascal-4gb`.
//!
//!    Configuration (`LARP_COMPUTE_THROTTLE`):
//!    - Unset / `"auto"`: profile default (`BypassVolumetrics` on `ultra-light`/`pascal-4gb`,
//!      half-rate on `Turbo`/`Handheld`, off otherwise).
//!    - `"0"` / `"off"` / `"false"` / `"no"`: disabled everywhere.
//!    - `"1"` / `"on"` / `"true"` / `"yes"` / `"half"`: half-rate on any profile.
//!    - `"bypass"` / `"full"` / `"skip"` / `"2"`: 100% bypass on any profile.
//!    - Comma-separated 16-hex shader hashes: overrides the default hash set for
//!      live experimentation without recompiling.
//!
//! 2. 4-Frame Staggered Compute Decimation (`LARP_STAGGER_COMPUTE`):
//!    - Spreads non-critical temporal compute passes across phases `0..=3` using
//!      `frame & 3` (75% GPU dispatch savings) without ever skipping pipeline
//!      compilation or touching geometry-culling / indirect-arg writers.
//!    - Unset / `"auto"`: enabled by default on `ultra-light` and `pascal-4gb`.
//!    - `"0"` / `"off"` / `"false"` / `"no"`: disabled everywhere.
//!    - `"1"` / `"on"` / `"true"` / `"yes"`: enabled on any profile.
//!    - Comma-separated 16-hex shader hashes: custom staggered hash set distributed
//!      evenly across phases `0..=3`.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// Sorted 16-hex compute shader hashes for RAGE9's volumetric local-light
/// raymarching (`GatherRaymarchedLocalLightsClassified0..31`), extracted from
/// `crate::indirect::BOUNDED`.
const VOLUMETRIC_LOCAL_LIGHT_HASHES: &[&str] = &[
    "06796b9a23b4a7b1", // GatherRaymarchedLocalLightsClassified13
    "0d6e8ac93ccea91b", // GatherRaymarchedLocalLightsClassified6
    "13f18b271bfdaca6", // GatherRaymarchedLocalLightsClassified28
    "1ac5f63486c4698b", // GatherRaymarchedLocalLightsClassified30
    "20ab5ea44cad8dca", // GatherRaymarchedLocalLightsClassified3
    "2d1a812e23c2b70f", // GatherRaymarchedLocalLightsClassified11
    "2dc1a06791036e46", // GatherRaymarchedLocalLightsClassified8
    "4a88a9732b2f30c4", // GatherRaymarchedLocalLightsClassified10
    "4c97c2ac777ebc3c", // GatherRaymarchedLocalLightsClassified5
    "4c9cd93d98b9347f", // GatherRaymarchedLocalLightsClassified15
    "4fed4bf6248dbea2", // GatherRaymarchedLocalLightsClassified29
    "542917a7b1af4dcd", // GatherRaymarchedLocalLightsClassified21
    "5b919f378a79b1a1", // GatherRaymarchedLocalLightsClassified19
    "5e197ce95da2d6ad", // GatherRaymarchedLocalLightsClassified22
    "6697dff15287e544", // GatherRaymarchedLocalLightsClassified16
    "7398df71d31fc190", // GatherRaymarchedLocalLightsClassified4
    "782e8e19cfa21ce1", // GatherRaymarchedLocalLightsClassified12
    "7a071f906f98311b", // GatherRaymarchedLocalLightsClassified20
    "8d0899ce5fcf72a7", // GatherRaymarchedLocalLightsClassified9
    "95233550c259a69e", // GatherRaymarchedLocalLightsClassified31
    "962a7cfc5520cf4f", // GatherRaymarchedLocalLightsClassified7
    "9c15f00bc28065f6", // GatherRaymarchedLocalLightsClassified0
    "a9983f75e1e974a1", // GatherRaymarchedLocalLightsClassified14
    "ab8bd5a9904baf76", // GatherRaymarchedLocalLightsClassified2
    "b461734931c923ed", // GatherRaymarchedLocalLightsClassified18
    "b90ad53ea8b086b0", // GatherRaymarchedLocalLightsClassified26
    "c5c4a7e31b5aa399", // GatherRaymarchedLocalLightsClassified27
    "d1934235b4c1a802", // GatherRaymarchedLocalLightsClassified17
    "dafaedf3b3cf3c09", // GatherRaymarchedLocalLightsClassified1
    "e510f34f4e2abadb", // GatherRaymarchedLocalLightsClassified23
    "e71c92f2a86c8760", // GatherRaymarchedLocalLightsClassified24
    "fb251bdc3c450bd3", // GatherRaymarchedLocalLightsClassified25
];

/// Sorted `(16-hex hash, phase 0..=3)` pairs for non-critical temporal compute
/// passes (GI final gather, raymarch reconstruction, spatial denoiser filters,
/// and water simulation) extracted from `crate::indirect::{BOUNDED, OVER}`.
/// Balanced 2 hashes per phase across `0..=3` for 75% GPU dispatch savings
/// without ever bypassing pipeline compilation or touching culling passes.
const STAGGERED_COMPUTE_HASHES: &[(&str, u8)] = &[
    ("2dc364df5d3278b8", 0), // FinalGather_0_1_1_0
    ("38c735dff962d023", 1), // Sweep (water simulation)
    ("63381c3250b287fa", 2), // SpatialFilter_Std
    ("940c2635dc1312f4", 3), // FinalGather_1_1_1_0
    ("982f3cccd5c04294", 0), // ReconstructRaymarchClassifiedNoAlpha
    ("d9978c76c746d809", 2), // ReconstructRaymarchClassifiedFull
    ("e1efefa86dc88889", 1), // ComputeTimestep (water simulation)
    ("ff6fdf23ce0b9048", 3), // SpatialFilter
];

#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
    Off,
    /// Half-rate (skip odd frames): Turbo / Handheld.
    DefaultVolumetrics,
    /// Full 100% bypass (skip every frame): Ultra-Light / Pascal 4GB playable-first.
    BypassVolumetrics,
    Custom(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum StaggerMode {
    Off,
    /// Spread built-in non-critical temporal compute hashes across phases `0..=3`.
    DefaultStagger,
    /// Custom sorted 16-hex hashes, assigned deterministically to phases `idx & 3`.
    Custom(Vec<String>),
}

static SKIPPED_TOTAL: AtomicU64 = AtomicU64::new(0);
static STAGGER_SKIPPED_TOTAL: AtomicU64 = AtomicU64::new(0);

fn parse_custom_hashes(lower: &str) -> Vec<String> {
    let mut hashes: Vec<String> = lower
        .split(',')
        .map(str::trim)
        .filter(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_owned)
        .collect();
    hashes.sort();
    hashes.dedup();
    hashes
}

#[cfg(test)]
fn parse_mode(raw: Option<&str>, default_on: bool) -> Mode {
    parse_mode_with_bypass(raw, default_on, false)
}

fn parse_mode_with_bypass(raw: Option<&str>, default_on: bool, default_bypass: bool) -> Mode {
    let default_mode = if default_bypass {
        Mode::BypassVolumetrics
    } else if default_on {
        Mode::DefaultVolumetrics
    } else {
        Mode::Off
    };
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return default_mode;
    };
    let lower = s.to_ascii_lowercase();
    match lower.as_str() {
        "0" | "off" | "false" | "no" => Mode::Off,
        "auto" => default_mode,
        "1" | "on" | "true" | "yes" | "half" => Mode::DefaultVolumetrics,
        "bypass" | "full" | "skip" | "2" => Mode::BypassVolumetrics,
        _ => {
            let hashes = parse_custom_hashes(&lower);
            if hashes.is_empty() {
                default_mode
            } else {
                Mode::Custom(hashes)
            }
        }
    }
}

fn parse_stagger_mode(raw: Option<&str>, default_on: bool) -> StaggerMode {
    let default_mode = if default_on {
        StaggerMode::DefaultStagger
    } else {
        StaggerMode::Off
    };
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return default_mode;
    };
    let lower = s.to_ascii_lowercase();
    match lower.as_str() {
        "0" | "off" | "false" | "no" => StaggerMode::Off,
        "auto" => default_mode,
        "1" | "on" | "true" | "yes" => StaggerMode::DefaultStagger,
        _ => {
            let hashes = parse_custom_hashes(&lower);
            if hashes.is_empty() {
                default_mode
            } else {
                StaggerMode::Custom(hashes)
            }
        }
    }
}

fn mode() -> &'static Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    MODE.get_or_init(|| {
        let raw = std::env::var("LARP_COMPUTE_THROTTLE").ok();
        let default_on = crate::console::is_turbo()
            || crate::console::is_handheld()
            || crate::console::is_ultra_light()
            || crate::console::is_pascal_4gb();
        // Use temporal half-rate (`DefaultVolumetrics`) by default: 100%
        // volumetric bypass leaves stale/blocky cloud & froxel tiles on sky.
        let m = parse_mode_with_bypass(raw.as_deref(), default_on, false);
        match &m {
            Mode::BypassVolumetrics => tracing::info!(
                shaders = VOLUMETRIC_LOCAL_LIGHT_HASHES.len(),
                "compute throttle: 100% volumetric local-light raymarching BYPASS enabled (ultra-light/pascal-4gb)"
            ),
            Mode::DefaultVolumetrics => tracing::info!(
                shaders = VOLUMETRIC_LOCAL_LIGHT_HASHES.len(),
                "compute throttle: temporal half-rate volumetric local-light raymarching enabled (LARP_COMPUTE_THROTTLE)"
            ),
            Mode::Custom(list) => tracing::info!(
                shaders = list.len(),
                "compute throttle: temporal half-rate enabled for custom shader list (LARP_COMPUTE_THROTTLE)"
            ),
            Mode::Off => {}
        }
        m
    })
}

fn stagger_mode() -> &'static StaggerMode {
    static STAGGER_MODE: OnceLock<StaggerMode> = OnceLock::new();
    STAGGER_MODE.get_or_init(|| {
        let raw = std::env::var("LARP_STAGGER_COMPUTE").ok();
        // Opt-in only (`LARP_STAGGER_COMPUTE=1`): staggering raymarch/denoiser
        // passes 1-in-4 frames causes blocky sky/cloud artifacts.
        let m = parse_stagger_mode(raw.as_deref(), false);
        match &m {
            StaggerMode::DefaultStagger => tracing::info!(
                shaders = STAGGERED_COMPUTE_HASHES.len(),
                "compute stagger: 4-frame staggered compute decimation enabled (LARP_STAGGER_COMPUTE, 75% dispatch savings)"
            ),
            StaggerMode::Custom(list) => tracing::info!(
                shaders = list.len(),
                "compute stagger: 4-frame staggered compute decimation enabled for custom shader list (LARP_STAGGER_COMPUTE)"
            ),
            StaggerMode::Off => {}
        }
        m
    })
}

#[inline]
fn matches_mode(m: &Mode, hash: &str) -> bool {
    match m {
        Mode::Off => false,
        Mode::DefaultVolumetrics | Mode::BypassVolumetrics => {
            VOLUMETRIC_LOCAL_LIGHT_HASHES.binary_search(&hash).is_ok()
        }
        Mode::Custom(list) => list.binary_search_by(|h| h.as_str().cmp(hash)).is_ok(),
    }
}

/// Returns the assigned stagger phase (`0..=3`) when `hash` is managed by
/// 4-frame staggered compute decimation, or `None` if it should run every frame.
#[inline]
fn stagger_phase(m: &StaggerMode, hash: &str) -> Option<u8> {
    match m {
        StaggerMode::Off => None,
        StaggerMode::DefaultStagger => STAGGERED_COMPUTE_HASHES
            .binary_search_by(|(h, _)| (*h).cmp(hash))
            .ok()
            .map(|idx| STAGGERED_COMPUTE_HASHES[idx].1 & 3),
        StaggerMode::Custom(list) => list
            .binary_search_by(|h| h.as_str().cmp(hash))
            .ok()
            .map(|idx| (idx as u8) & 3),
    }
}

#[inline]
fn should_skip_stagger_on_frame(m: &StaggerMode, hash: &str, frame: u64) -> bool {
    match stagger_phase(m, hash) {
        Some(assigned_phase) => ((frame & 3) as u8) != assigned_phase,
        None => false,
    }
}

#[inline]
fn should_skip_volumetric_on_frame(m: &Mode, hash: &str, frame: u64) -> bool {
    if matches!(m, Mode::Off) {
        return false;
    }
    if !matches!(m, Mode::BypassVolumetrics) && (frame & 1) == 0 {
        return false;
    }
    matches_mode(m, hash)
}

/// Returns `true` when compute shader `hash` is 100% bypassed on every frame
/// (so startup pipeline precompilation can skip queuing it altogether).
///
/// Staggered compute hashes are intentionally NEVER reported as always-bypassed
/// because they execute on 1 of every 4 frames and must compile normally.
#[inline]
pub(crate) fn is_always_bypassed(hash: &str) -> bool {
    matches!(mode(), Mode::BypassVolumetrics)
        && VOLUMETRIC_LOCAL_LIGHT_HASHES.binary_search(&hash).is_ok()
}

/// Returns `true` when compute shader `hash` should be skipped on the current
/// frame:
/// - `BypassVolumetrics` skips volumetric local-light shaders every frame.
/// - Half-rate (`LARP_COMPUTE_THROTTLE`) skips matched shaders on odd frames.
/// - 4-frame stagger (`LARP_STAGGER_COMPUTE`) skips matched non-critical
///   temporal compute shaders on the 3 non-assigned phases of `frame & 3`.
#[inline]
pub(crate) fn should_skip(hash: &str) -> bool {
    let frame = crate::frame::current();
    if should_skip_volumetric_on_frame(mode(), hash, frame) {
        SKIPPED_TOTAL.fetch_add(1, Ordering::Relaxed);
        return true;
    }
    if should_skip_stagger_on_frame(stagger_mode(), hash, frame) {
        SKIPPED_TOTAL.fetch_add(1, Ordering::Relaxed);
        STAGGER_SKIPPED_TOTAL.fetch_add(1, Ordering::Relaxed);
        return true;
    }
    false
}

/// Total throttled or staggered compute dispatches skipped since process start.
#[allow(dead_code)]
pub(crate) fn skipped_total() -> u64 {
    SKIPPED_TOTAL.load(Ordering::Relaxed)
}

/// Total 4-frame staggered compute dispatches skipped since process start.
#[allow(dead_code)]
pub(crate) fn stagger_skipped_total() -> u64 {
    STAGGER_SKIPPED_TOTAL.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::{
        Mode, STAGGERED_COMPUTE_HASHES, StaggerMode, VOLUMETRIC_LOCAL_LIGHT_HASHES, matches_mode,
        parse_mode, parse_mode_with_bypass, parse_stagger_mode, should_skip_stagger_on_frame,
        should_skip_volumetric_on_frame, stagger_phase,
    };

    #[test]
    fn volumetric_hashes_are_strictly_sorted_for_binary_search() {
        for pair in VOLUMETRIC_LOCAL_LIGHT_HASHES.windows(2) {
            assert!(pair[0] < pair[1], "unsorted hash pair: {} >= {}", pair[0], pair[1]);
        }
        assert_eq!(VOLUMETRIC_LOCAL_LIGHT_HASHES.len(), 32);
    }

    #[test]
    fn staggered_hashes_are_strictly_sorted_balanced_and_disjoint_from_volumetrics() {
        for pair in STAGGERED_COMPUTE_HASHES.windows(2) {
            assert!(
                pair[0].0 < pair[1].0,
                "unsorted stagger hash pair: {} >= {}",
                pair[0].0,
                pair[1].0
            );
        }
        let mut phase_counts = [0usize; 4];
        for &(hash, phase) in STAGGERED_COMPUTE_HASHES {
            assert_eq!(hash.len(), 16, "hash must be 16 hex chars: {hash}");
            assert!(
                hash.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
                "hash must be lowercase hex: {hash}"
            );
            assert!(phase < 4, "phase out of range 0..=3: {phase}");
            assert!(
                VOLUMETRIC_LOCAL_LIGHT_HASHES.binary_search(&hash).is_err(),
                "staggered hash overlaps volumetric bypass list: {hash}"
            );
            phase_counts[phase as usize] += 1;
        }
        assert_eq!(phase_counts, [2, 2, 2, 2], "all 4 phases must be evenly balanced");
    }

    #[test]
    fn parse_mode_respects_defaults_and_custom_hashes() {
        assert_eq!(parse_mode(None, false), Mode::Off);
        assert_eq!(parse_mode(None, true), Mode::DefaultVolumetrics);
        assert_eq!(parse_mode(Some("0"), true), Mode::Off);
        assert_eq!(parse_mode(Some("off"), true), Mode::Off);
        assert_eq!(parse_mode(Some("1"), false), Mode::DefaultVolumetrics);
        assert_eq!(parse_mode(Some("bypass"), false), Mode::BypassVolumetrics);
        assert_eq!(
            parse_mode_with_bypass(None, true, true),
            Mode::BypassVolumetrics
        );
        assert_eq!(
            parse_mode_with_bypass(Some("half"), true, true),
            Mode::DefaultVolumetrics
        );
        assert_eq!(
            parse_mode_with_bypass(Some("0"), true, true),
            Mode::Off
        );
        assert_eq!(
            parse_mode(Some("6697dff15287e544, 2dc364df5d3278b8"), false),
            Mode::Custom(vec![
                "2dc364df5d3278b8".to_owned(),
                "6697dff15287e544".to_owned(),
            ])
        );
    }

    #[test]
    fn parse_stagger_mode_defaults_opt_out_and_custom_hashes() {
        assert_eq!(parse_stagger_mode(None, false), StaggerMode::Off);
        assert_eq!(parse_stagger_mode(None, true), StaggerMode::DefaultStagger);
        assert_eq!(parse_stagger_mode(Some("auto"), false), StaggerMode::Off);
        assert_eq!(parse_stagger_mode(Some("AUTO"), true), StaggerMode::DefaultStagger);
        for opt_out in ["0", "off", "OFF", "false", "no", "  off  "] {
            assert_eq!(parse_stagger_mode(Some(opt_out), true), StaggerMode::Off);
        }
        for opt_in in ["1", "on", "ON", "true", "yes"] {
            assert_eq!(parse_stagger_mode(Some(opt_in), false), StaggerMode::DefaultStagger);
        }
        assert_eq!(
            parse_stagger_mode(
                Some("  FF6FDF23CE0B9048 , 2dc364df5d3278b8, ff6fdf23ce0b9048 "),
                false,
            ),
            StaggerMode::Custom(vec![
                "2dc364df5d3278b8".to_owned(),
                "ff6fdf23ce0b9048".to_owned(),
            ])
        );
    }

    #[test]
    fn parse_mode_and_stagger_handle_negative_and_malformed_env_vars() {
        let malformed_inputs = [
            "",
            "   ",
            "-1",
            "-999",
            "garbage",
            ",,, ,",
            "1234",
            "0123456789abcde",    // 15 chars (too short)
            "0123456789abcdef0",  // 17 chars (too long)
            "zzzzzzzzzzzzzzzz",   // 16 non-hex chars
            "0123456789abcdeg",   // trailing non-hex
        ];
        for raw in malformed_inputs {
            assert_eq!(
                parse_stagger_mode(Some(raw), false),
                StaggerMode::Off,
                "malformed stagger input {raw:?} should fall back to Off"
            );
            assert_eq!(
                parse_stagger_mode(Some(raw), true),
                StaggerMode::DefaultStagger,
                "malformed stagger input {raw:?} should fall back to DefaultStagger"
            );
            assert_eq!(
                parse_mode_with_bypass(Some(raw), true, true),
                Mode::BypassVolumetrics,
                "malformed throttle input {raw:?} should fall back to BypassVolumetrics"
            );
        }

        // Mixed valid and malformed tokens keep only valid 16-hex hashes.
        assert_eq!(
            parse_stagger_mode(
                Some("-1, badhash, ABCDEF0123456789, 123, 0011223344556677, zzzzzzzzzzzzzzzz"),
                false,
            ),
            StaggerMode::Custom(vec![
                "0011223344556677".to_owned(),
                "abcdef0123456789".to_owned(),
            ])
        );
    }

    #[test]
    fn matches_mode_identifies_volumetric_and_custom_hashes() {
        assert!(matches_mode(&Mode::DefaultVolumetrics, "6697dff15287e544"));
        assert!(!matches_mode(&Mode::DefaultVolumetrics, "2dc364df5d3278b8"));
        assert!(!matches_mode(&Mode::Off, "6697dff15287e544"));
        let custom = parse_mode(Some("2dc364df5d3278b8"), false);
        assert!(matches_mode(&custom, "2dc364df5d3278b8"));
        assert!(!matches_mode(&custom, "6697dff15287e544"));
    }

    #[test]
    fn stagger_phase_cycle_achieves_75_percent_dispatch_savings() {
        let mode = StaggerMode::DefaultStagger;
        let mut total_checks = 0usize;
        let mut total_skipped = 0usize;

        for frame in 0u64..8 {
            let mut active_this_frame = 0usize;
            for &(hash, expected_phase) in STAGGERED_COMPUTE_HASHES {
                assert_eq!(stagger_phase(&mode, hash), Some(expected_phase));
                let skipped = should_skip_stagger_on_frame(&mode, hash, frame);
                let should_run = ((frame & 3) as u8) == expected_phase;
                assert_eq!(
                    skipped, !should_run,
                    "hash {hash} phase {expected_phase} on frame {frame}"
                );
                total_checks += 1;
                if skipped {
                    total_skipped += 1;
                } else {
                    active_this_frame += 1;
                }
            }
            assert_eq!(
                active_this_frame, 2,
                "exactly 2 of 8 staggered hashes should run on frame {frame}"
            );
            // Unlisted shader and volumetric shaders are never skipped by default stagger.
            assert!(!should_skip_stagger_on_frame(&mode, "deadbeefcafebabe", frame));
            assert!(!should_skip_stagger_on_frame(&mode, "6697dff15287e544", frame));
            assert!(!should_skip_stagger_on_frame(&StaggerMode::Off, "2dc364df5d3278b8", frame));
        }

        // 48 skipped out of 64 dispatches = exact 75% GPU dispatch savings.
        assert_eq!(total_checks, 64);
        assert_eq!(total_skipped, 48);
    }

    #[test]
    fn custom_stagger_hashes_spread_across_all_four_phases() {
        let mode = parse_stagger_mode(
            Some("0000000000000001, 0000000000000002, 0000000000000003, 0000000000000004"),
            false,
        );
        let hashes = [
            "0000000000000001",
            "0000000000000002",
            "0000000000000003",
            "0000000000000004",
        ];
        for (expected_phase, hash) in hashes.iter().enumerate() {
            assert_eq!(stagger_phase(&mode, hash), Some(expected_phase as u8));
            for frame in 0u64..8 {
                let skipped = should_skip_stagger_on_frame(&mode, hash, frame);
                assert_eq!(skipped, (frame & 3) as usize != expected_phase);
            }
        }
    }

    #[test]
    fn bypass_volumetrics_skips_every_frame_while_half_rate_skips_odd_frames() {
        let vol_hash = VOLUMETRIC_LOCAL_LIGHT_HASHES[0];
        let stagger_hash = STAGGERED_COMPUTE_HASHES[0].0;

        for frame in 0u64..8 {
            assert!(should_skip_volumetric_on_frame(&Mode::BypassVolumetrics, vol_hash, frame));
            assert!(!should_skip_volumetric_on_frame(&Mode::BypassVolumetrics, stagger_hash, frame));
            assert_eq!(
                should_skip_volumetric_on_frame(&Mode::DefaultVolumetrics, vol_hash, frame),
                (frame & 1) != 0
            );
            assert!(!should_skip_volumetric_on_frame(&Mode::Off, vol_hash, frame));
        }
    }
}
