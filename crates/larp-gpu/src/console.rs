//! Which console or profile the title runs under. Titles pick settings
//! (resolution, memory budgets) by console model, so the user chooses;
//! `PcOptimized` presents Series S (`0x60`) to the guest while activating
//! hardware-adaptive PC CPU/VRAM optimizations that preserve original visuals.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

const GIB: usize = 1 << 30;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Console {
    Low = 0,
    #[default]
    XboxS = 1,
    XboxX = 2,
}

impl Console {
    /// Title memory in bytes: (GPU-optimal, standard). Xbox X uses the
    /// Series X pool; Low and Xbox S expose the Series S console-mode range
    /// (7,776 MiB) to the guest title.
    pub const fn title_memory(self) -> (usize, usize) {
        match self {
            Console::XboxX => (10 * GIB, 7 * GIB / 2),
            Console::Low | Console::XboxS => (0, 7_776 << 20),
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Console::Low => "Low",
            Console::XboxS => "Xbox S",
            Console::XboxX => "Xbox X",
        }
    }

    /// True for profiles that present Xbox Series S (`0x60`) to the guest title.
    pub const fn is_series_s_guest(self) -> bool {
        matches!(self, Console::Low | Console::XboxS)
    }

    /// True when the `Low` lightweight RAGE 9 profile is active.
    pub const fn is_low(self) -> bool {
        matches!(self, Console::Low)
    }

    /// Alias for `is_low()` (internal GPU/shader helpers).
    pub const fn is_ultra_light(self) -> bool {
        matches!(self, Console::Low)
    }
}

static CONSOLE: AtomicU8 = AtomicU8::new(Console::XboxS as u8);
static PASCAL_AUTO_PROMOTED: AtomicBool = AtomicBool::new(false);
static HANDHELD_CLI: AtomicBool = AtomicBool::new(false);

/// Set before the title starts.
pub fn set(console: Console) {
    CONSOLE.store(console as u8, Ordering::Relaxed);
}

/// Enables Handheld mode from CLI (`--console handheld`) before `settings::load()`.
pub fn enable_handheld() {
    HANDHELD_CLI.store(true, Ordering::Release);
}

/// Enables Pascal 4 GB fallback mode from CLI (`--console pascal-4gb`) before `settings::load()`.
pub fn enable_pascal_4gb() {
    PASCAL_AUTO_PROMOTED.store(true, Ordering::Release);
}

/// Auto-enables legacy hardware-fallback mode when `Low` runs on a GPU
/// missing DXR / Mesh Shaders or with `<= 4.5 GB` dedicated VRAM.
pub(crate) fn promote_to_pascal_4gb() -> bool {
    current() == Console::Low && !PASCAL_AUTO_PROMOTED.swap(true, Ordering::AcqRel)
}

pub fn current() -> Console {
    match CONSOLE.load(Ordering::Relaxed) {
        0 => Console::Low,
        2 => Console::XboxX,
        _ => Console::XboxS,
    }
}

/// Convenience check: true when the active profile presents Series S (`0x60`) to the guest.
pub fn is_series_s_guest() -> bool {
    current().is_series_s_guest()
}

/// Convenience check: true when `LARP_HANDHELD=1` or `--console handheld` is active.
pub fn is_handheld() -> bool {
    static HANDHELD_ENV: OnceLock<Option<bool>> = OnceLock::new();
    let env_override = *HANDHELD_ENV.get_or_init(|| {
        parse_turbo_env(std::env::var("LARP_HANDHELD").ok().as_deref())
    });
    env_override.unwrap_or_else(|| HANDHELD_CLI.load(Ordering::Acquire))
}

/// Pure helper resolving legacy 4 GB / non-DXR hardware fallback (`LARP_PASCAL_MODE`).
pub fn parse_pascal_mode(raw: Option<&str>, profile_pascal: bool) -> bool {
    parse_turbo_env(raw).unwrap_or(profile_pascal)
}

/// Convenience check: true when `LARP_PASCAL_MODE=1` or hardware fallback auto-promoted.
pub fn is_pascal_4gb() -> bool {
    static PASCAL_ENV: OnceLock<Option<bool>> = OnceLock::new();
    let env_override = *PASCAL_ENV.get_or_init(|| {
        parse_turbo_env(std::env::var("LARP_PASCAL_MODE").ok().as_deref())
    });
    env_override.unwrap_or_else(|| PASCAL_AUTO_PROMOTED.load(Ordering::Acquire))
}

/// Pure helper resolving Ultra-Light RAGE Diet mode from `LARP_ULTRA_LIGHT`,
/// `LARP_RAGE_DIET`, and the active console profile.
pub fn parse_ultra_light(
    raw_ultra: Option<&str>,
    raw_diet: Option<&str>,
    profile_ultra: bool,
) -> bool {
    parse_turbo_env(raw_ultra)
        .or_else(|| parse_turbo_env(raw_diet))
        .unwrap_or(profile_ultra)
}

/// Convenience check: true when `Console::UltraLight` (`--console ultra-light`,
/// the default profile on RTX 20/30/40) or `LARP_ULTRA_LIGHT=1` / `LARP_RAGE_DIET=1`
/// is active (and not overridden/promoted to `pascal-4gb`).
pub fn is_ultra_light() -> bool {
    static ULTRA_ENV: OnceLock<Option<bool>> = OnceLock::new();
    let env_override = *ULTRA_ENV.get_or_init(|| {
        parse_turbo_env(std::env::var("LARP_ULTRA_LIGHT").ok().as_deref())
            .or_else(|| parse_turbo_env(std::env::var("LARP_RAGE_DIET").ok().as_deref()))
    });
    env_override.unwrap_or_else(|| current().is_ultra_light())
}

/// Zero-DXR Global Illumination fallback flag (`LARP_ZERO_DXR_GI`):
/// defaults to `true` under `Console::Pascal4Gb` / `LARP_PASCAL_MODE=1`
/// (replacing hardware DXR ScreenProbes with 2.5D Radiance Cascades + sparse
/// world-space SH L1 clipmap), and `false` elsewhere unless explicitly enabled.
pub fn is_zero_dxr_gi_fallback() -> bool {
    static ZERO_DXR_GI_ENV: OnceLock<Option<bool>> = OnceLock::new();
    let env_override = *ZERO_DXR_GI_ENV.get_or_init(|| {
        parse_turbo_env(std::env::var("LARP_ZERO_DXR_GI").ok().as_deref())
    });
    env_override.unwrap_or_else(is_pascal_4gb)
}

/// Parses an explicit `LARP_TURBO` override:
/// - `Some(true)` for `"1" | "on" | "true" | "yes"`
/// - `Some(false)` for `"0" | "off" | "false" | "no"`
/// - `None` when unset, empty, or unrecognized (fall back to profile default).
pub fn parse_turbo_env(raw: Option<&str>) -> Option<bool> {
    let value = raw?.trim();
    if value.is_empty() {
        return None;
    }
    match value.to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

/// Pure helper resolving Turbo / Max-FPS mode from `LARP_TURBO` and the active
/// console profile: explicit `LARP_TURBO` always wins; when unset/empty,
/// defaults to `true` under `Console::PcOptimized` and `false` otherwise.
pub fn parse_turbo(raw: Option<&str>, pc_optimized: bool) -> bool {
    parse_turbo_env(raw).unwrap_or(pc_optimized)
}

/// Sweet-Spot GPU tuning mode (`LARP_SWEET_SPOT=1|0`, **default ON**):
/// Digital Foundry-style visual-safe GPU preset for GPU-bound desktop cards
/// (especially 10–12 GB+ GPUs running `Xbox S` / `Xbox X`):
/// activates `VRS+` (`foveated`), half-rate volumetric local-light compute
/// throttling, `Smart` velocity-gated interleaved phases, scoped barriers,
/// `upload-only` ReBAR (on >= 10 GiB VRAM), and visual-safe RAGE 9 micro-cuts
/// while keeping RTGI, `ssro_sample_count = 4`, `draw_scale = 100%`, and full
/// textures 100% intact. Opt out via `LARP_SWEET_SPOT=0` for raw stock defaults.
pub fn is_sweet_spot() -> bool {
    static SWEET_ENV: OnceLock<bool> = OnceLock::new();
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let enabled = *SWEET_ENV.get_or_init(|| {
        parse_turbo_env(std::env::var("LARP_SWEET_SPOT").ok().as_deref()).unwrap_or(true)
    });
    if enabled && !LOGGED.swap(true, Ordering::Relaxed) {
        tracing::info!(
            "console: Sweet-Spot GPU mode enabled (default ON, opt-out LARP_SWEET_SPOT=0: VRS+, half-rate volumetrics, smart phases, scoped barriers, upload-only ReBAR, visual-safe RAGE micro-cuts)"
        );
    }
    enabled
}

/// Turbo / Max-FPS mode (`LARP_TURBO`):
/// - Defaults to `true` under `Console::PcOptimized` (and `false` on Series S/X).
/// - Explicitly controlled via `LARP_TURBO=1|on|true|yes` or `0|off|false|no`.
///
/// Caches only the parsed `LARP_TURBO` override so `console::set(...)` is always
/// honored dynamically.
pub fn is_turbo() -> bool {
    static TURBO_ENV: OnceLock<Option<bool>> = OnceLock::new();
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let env_override = *TURBO_ENV.get_or_init(|| {
        parse_turbo_env(std::env::var("LARP_TURBO").ok().as_deref())
    });
    let enabled = env_override.unwrap_or_else(|| is_handheld() || is_pascal_4gb());
    if enabled && !LOGGED.swap(true, Ordering::Relaxed) {
        let via = if env_override == Some(true) {
            "LARP_TURBO"
        } else if is_handheld() {
            "handheld default"
        } else {
            "pascal-4gb default"
        };
        tracing::info!(
            via,
            "console: Turbo / Max-FPS mode enabled (RAGE Turbo soft defaults)"
        );
    }
    enabled
}

/// ChronoRT half-rate / distance-clamped RT mode (`LARP_CHRONO_RT`):
/// defaults to `true` under `Console::Handheld` only (off by default on
/// desktop `ultra-light` to prevent temporal shadow boiling & foliage crawling
/// on static cameras), and `false` elsewhere unless explicitly overridden via
/// `LARP_CHRONO_RT=1|0`.
pub fn is_chrono_rt() -> bool {
    static CHRONO_ENV: OnceLock<Option<bool>> = OnceLock::new();
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let env_override = *CHRONO_ENV.get_or_init(|| {
        parse_turbo_env(std::env::var("LARP_CHRONO_RT").ok().as_deref())
    });
    let enabled = env_override.unwrap_or_else(|| {
        is_handheld() && !is_no_rt_lightweight()
    });
    if enabled && !LOGGED.swap(true, Ordering::Relaxed) {
        let via = if env_override == Some(true) {
            "LARP_CHRONO_RT"
        } else {
            "handheld default"
        };
        tracing::info!(via, "console: ChronoRT lean 120 m RTGI + 0-ray collision enabled");
    }
    enabled
}

/// Wave-coherent half-rate RT shadows + distance-clamped RT reflections (`LARP_HALF_RATE_RT`):
/// opt-in (`LARP_HALF_RATE_RT=1`), default OFF until double-checkerboard flicker on temporal
/// shadow passes is resolved.
pub fn is_half_rate_rt() -> bool {
    static HALF_RATE_ENV: OnceLock<Option<bool>> = OnceLock::new();
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let env_override = *HALF_RATE_ENV.get_or_init(|| {
        parse_turbo_env(std::env::var("LARP_HALF_RATE_RT").ok().as_deref())
    });
    let enabled = env_override.unwrap_or(false);
    if enabled && !LOGGED.swap(true, Ordering::Relaxed) {
        tracing::info!(
            via = "LARP_HALF_RATE_RT",
            "console: Half-Rate RT enabled (wave-coherent half-rate RT shadows + 250 m reflection TMax)"
        );
    }
    enabled
}

/// Zero-RT Super-Lightweight mode (`LARP_NO_RT_LIGHTWEIGHT=1`, or automatic
/// under `Console::UltraLight` (default) and `Console::Pascal4Gb` / `LARP_PASCAL_MODE=1`):
/// skips host BLAS/TLAS builds & sparse RT positions pool (~1 MiB RT VRAM) and substitutes
/// all 24 heavy RT compute shaders (including ScreenProbes RTGI) with zero-ray variants.
/// Opt out with `LARP_NO_RT_LIGHTWEIGHT=0` on RTX GPUs to re-enable lean ChronoRTGI.
pub fn is_no_rt_lightweight() -> bool {
    static NO_RT_ENV: OnceLock<Option<bool>> = OnceLock::new();
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let env_override = *NO_RT_ENV.get_or_init(|| {
        parse_turbo_env(std::env::var("LARP_NO_RT_LIGHTWEIGHT").ok().as_deref())
    });
    let enabled = env_override.unwrap_or_else(is_pascal_4gb);
    if enabled && !LOGGED.swap(true, Ordering::Relaxed) {
        let via = if env_override == Some(true) {
            "LARP_NO_RT_LIGHTWEIGHT"
        } else {
            "pascal-4gb default"
        };
        tracing::info!(
            via,
            "console: Zero-RT Lightweight mode enabled (0-ray shadows/reflections/GI + BVH/TLAS skip, ~1 MiB RT VRAM)"
        );
    }
    enabled
}

/// RTGI-Only Ultra-Lite mode (`LARP_RTGI_ONLY`, default ON under `PcOptimized`, `Handheld`,
/// and `UltraLight` when `LARP_NO_RT_LIGHTWEIGHT=0`, opt-out via `LARP_RTGI_ONLY=0`):
/// cuts 100% of secondary RT rays (0-ray RT Shadows, 0-ray RT Reflections -> SSR/cubemap,
/// 0-ray Particle Collision) while keeping ultra-lean ChronoRT ScreenProbes RTGI (cap 8, 120 m)
/// active so interiors never suffer HDR sky-blowout or pitch-black rooms.
pub fn is_rtgi_only() -> bool {
    static RTGI_ONLY_ENV: OnceLock<Option<bool>> = OnceLock::new();
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let env_override = *RTGI_ONLY_ENV.get_or_init(|| {
        parse_turbo_env(std::env::var("LARP_RTGI_ONLY").ok().as_deref())
    });
    // Default ON only for `handheld` (opt-in on desktop via `LARP_RTGI_ONLY=1`):
    // live A/B testing proved 0-ray RT shadow/reflection replacement causes
    // shadow disco flicker and RT memory inflation on desktop `Low`.
    let default_on = is_handheld() && !is_no_rt_lightweight();
    let enabled = env_override.unwrap_or(default_on);
    if enabled && !LOGGED.swap(true, Ordering::Relaxed) {
        let via = if env_override == Some(true) {
            "LARP_RTGI_ONLY"
        } else {
            "handheld default"
        };
        tracing::info!(
            via,
            "console: RTGI-Only Ultra-Lite mode enabled (0-ray shadows/reflections/collision + lean 120 m RTGI)"
        );
    }
    enabled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_turbo_defaults_on_for_pc_optimized_and_honors_explicit_overrides() {
        // Unset / empty follows Console::PcOptimized (ON by default under pc-optimized, OFF on Series S/X).
        for unset in [None, Some(""), Some("   ")] {
            assert!(parse_turbo(unset, true), "pc-optimized should default Turbo ON for {unset:?}");
            assert!(!parse_turbo(unset, false), "Series X/S should default Turbo OFF for {unset:?}");
        }

        // Explicit truthy enables Turbo on any profile.
        for on in ["1", "on", "ON", "true", "True", "yes", " YES ", " 1 "] {
            assert_eq!(parse_turbo_env(Some(on)), Some(true), "expected Some(true) for {on:?}");
            assert!(parse_turbo(Some(on), true));
            assert!(parse_turbo(Some(on), false));
        }

        // Explicit falsy disables Turbo even under pc-optimized.
        for off in ["0", "off", "OFF", "false", "False", "no", " NO ", " 0 "] {
            assert_eq!(parse_turbo_env(Some(off)), Some(false), "expected Some(false) for {off:?}");
            assert!(!parse_turbo(Some(off), true));
            assert!(!parse_turbo(Some(off), false));
        }

        // Unknown values fall back to profile default.
        assert_eq!(parse_turbo_env(Some("turbo")), None);
        assert!(parse_turbo(Some("turbo"), true));
        assert!(!parse_turbo(Some("turbo"), false));
    }

    #[test]
    fn console_profiles_have_clean_names_and_guest_tiers() {
        assert_eq!(Console::default(), Console::XboxS);
        assert_eq!(Console::Low.name(), "Low");
        assert_eq!(Console::XboxS.name(), "Xbox S");
        assert_eq!(Console::XboxX.name(), "Xbox X");

        assert!(Console::Low.is_series_s_guest());
        assert!(Console::Low.is_low());
        assert_eq!(Console::Low.title_memory(), (0, 7_776 << 20));

        assert!(Console::XboxS.is_series_s_guest());
        assert!(!Console::XboxS.is_low());
        assert_eq!(Console::XboxS.title_memory(), (0, 7_776 << 20));

        assert!(!Console::XboxX.is_series_s_guest());
        assert!(!Console::XboxX.is_low());
        assert_eq!(Console::XboxX.title_memory(), (10 * GIB, 7 * GIB / 2));

        assert!(parse_pascal_mode(None, true));
        assert!(!parse_pascal_mode(None, false));
        assert!(parse_pascal_mode(Some("1"), false));
        assert!(!parse_pascal_mode(Some("0"), true));

        assert!(parse_ultra_light(None, None, true));
        assert!(!parse_ultra_light(None, None, false));
        assert!(parse_ultra_light(Some("1"), None, false));
        assert!(parse_ultra_light(None, Some("1"), false));
        assert!(!parse_ultra_light(Some("0"), Some("1"), true));
    }
}
