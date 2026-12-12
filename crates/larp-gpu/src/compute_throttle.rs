//! Temporal Half-Rate Non-RT Compute Throttler (`LARP_COMPUTE_THROTTLE`).
//!
//! Cuts heavy volumetric raymarched local-light compute dispatches
//! (`GatherRaymarchedLocalLightsClassified0..31`) to half-rate (updating on even
//! frames and reusing the temporally reprojected froxel lighting on odd frames).
//! Works universally across all GPUs (NVIDIA, AMD, Intel Arc / MSI Claw, and
//! low-end PCs) while also skipping the CPU descriptor-table bind on skipped
//! dispatches.
//!
//! Configuration (`LARP_COMPUTE_THROTTLE`):
//! - Unset / `"auto"`: enabled under `Turbo` (`pc-optimized` default) and `Handheld`.
//! - `"0"` / `"off"` / `"false"` / `"no"`: disabled everywhere.
//! - `"1"` / `"on"` / `"true"`: enabled on any console profile.
//! - Comma-separated 16-hex shader hashes: overrides the default hash set for
//!   live experimentation without recompiling.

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

#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
    Off,
    /// Half-rate (skip odd frames): Turbo / Handheld.
    DefaultVolumetrics,
    /// Full 100% bypass (skip every frame): Ultra-Light / Pascal 4GB playable-first.
    BypassVolumetrics,
    Custom(Vec<String>),
}

static SKIPPED_TOTAL: AtomicU64 = AtomicU64::new(0);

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
            let mut hashes: Vec<String> = lower
                .split(',')
                .map(str::trim)
                .filter(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_owned)
                .collect();
            hashes.sort();
            hashes.dedup();
            if hashes.is_empty() {
                default_mode
            } else {
                Mode::Custom(hashes)
            }
        }
    }
}

fn mode() -> &'static Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    MODE.get_or_init(|| {
        let raw = std::env::var("LARP_COMPUTE_THROTTLE").ok();
        let default_bypass = crate::console::is_ultra_light() || crate::console::is_pascal_4gb();
        let default_on = crate::console::is_turbo()
            || crate::console::is_handheld()
            || default_bypass;
        let m = parse_mode_with_bypass(raw.as_deref(), default_on, default_bypass);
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

/// Returns `true` when compute shader `hash` is 100% bypassed on every frame
/// (so startup pipeline precompilation can skip queuing it altogether).
#[inline]
pub(crate) fn is_always_bypassed(hash: &str) -> bool {
    matches!(mode(), Mode::BypassVolumetrics)
        && VOLUMETRIC_LOCAL_LIGHT_HASHES.binary_search(&hash).is_ok()
}

/// Returns `true` when compute shader `hash` should be skipped on the current
/// frame (`BypassVolumetrics` skips every frame; half-rate skips odd frames only).
#[inline]
pub(crate) fn should_skip(hash: &str) -> bool {
    let m = mode();
    if matches!(m, Mode::Off) {
        return false;
    }
    if !matches!(m, Mode::BypassVolumetrics) && (crate::frame::current() & 1) == 0 {
        return false;
    }
    if matches_mode(m, hash) {
        SKIPPED_TOTAL.fetch_add(1, Ordering::Relaxed);
        return true;
    }
    false
}

/// Total throttled compute dispatches skipped since process start.
#[allow(dead_code)]
pub(crate) fn skipped_total() -> u64 {
    SKIPPED_TOTAL.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::{Mode, VOLUMETRIC_LOCAL_LIGHT_HASHES, matches_mode, parse_mode};

    #[test]
    fn volumetric_hashes_are_strictly_sorted_for_binary_search() {
        for pair in VOLUMETRIC_LOCAL_LIGHT_HASHES.windows(2) {
            assert!(pair[0] < pair[1], "unsorted hash pair: {} >= {}", pair[0], pair[1]);
        }
        assert_eq!(VOLUMETRIC_LOCAL_LIGHT_HASHES.len(), 32);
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
            super::parse_mode_with_bypass(None, true, true),
            Mode::BypassVolumetrics
        );
        assert_eq!(
            super::parse_mode_with_bypass(Some("half"), true, true),
            Mode::DefaultVolumetrics
        );
        assert_eq!(
            super::parse_mode_with_bypass(Some("0"), true, true),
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
    fn matches_mode_identifies_volumetric_and_custom_hashes() {
        assert!(matches_mode(&Mode::DefaultVolumetrics, "6697dff15287e544"));
        assert!(!matches_mode(&Mode::DefaultVolumetrics, "2dc364df5d3278b8"));
        assert!(!matches_mode(&Mode::Off, "6697dff15287e544"));
        let custom = parse_mode(Some("2dc364df5d3278b8"), false);
        assert!(matches_mode(&custom, "2dc364df5d3278b8"));
        assert!(!matches_mode(&custom, "6697dff15287e544"));
    }
}
