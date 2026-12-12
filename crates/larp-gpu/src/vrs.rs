//! Hardware Variable Rate Shading (VRS) forwarding and cekcokGG Dynamic Foveated VRS+/VRS++.
//!
//! Controlled by `LARP_VRS`:
//! - `off`: disabled completely (zero D3D12 VRS calls).
//! - `on`: forwards RAGE's native `RSSetShadingRate` (Tier 1 / Tier 2 base rate).
//! - `foveated`: forwards native VRS and applies a Tier-2 foveated `R8_UINT`
//!   Shading Rate Image (`1x1` center ellipse `<= 0.68`, `2x1`/`1x2` mid-ring
//!   `0.68..=0.86`, `2x2` outer periphery `> 0.86`) on eligible full-resolution
//!   color render targets.
//! - `foveated-aggressive` / `turbo`: tighter Tier-2 foveated Shading Rate Image
//!   (`VRS++`: `1x1` center ellipse `<= 0.55`, `2x1`/`1x2` mid-ring `0.55..=0.76`,
//!   `2x2` outer periphery `> 0.76`).
//! - `auto` / unset: `foveated-aggressive` on handheld 720p, `off` on Intel Arc,
//!   Pascal 4GB (SW-VRS), or `ultra-light` (prevents `2x2`/`4x2` coarse blocks on
//!   moving asphalt when paired with DLSS Performance + `draw_scale`), and `on`
//!   (native content-aware RAGE VRS) on other desktop GPUs. Forced foveation
//!   (`VRS+`/`VRS++`) remains opt-in via `LARP_VRS=foveated` or
//!   `LARP_VRS=foveated-aggressive`.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8_UINT, DXGI_SAMPLE_DESC};
use windows::core::{IUnknown, Interface};

use crate::host::Host;

/// D3D12 shading rate byte/enum constants (`D3D12_SHADING_RATE`).
pub const RATE_1X1: u8 = 0x0;
pub const RATE_1X2: u8 = 0x1;
pub const RATE_2X1: u8 = 0x4;
pub const RATE_2X2: u8 = 0x5;
pub const RATE_2X4: u8 = 0x6;
pub const RATE_4X2: u8 = 0x9;
pub const RATE_4X4: u8 = 0xA;

/// D3D12 shading rate combiner constants (`D3D12_SHADING_RATE_COMBINER`).
pub const COMBINER_PASSTHROUGH: u32 = 0;
pub const COMBINER_OVERRIDE: u32 = 1;
pub const COMBINER_MIN: u32 = 2;
pub const COMBINER_MAX: u32 = 3;
pub const COMBINER_SUM: u32 = 4;

/// Tier 0 (`Still`) inner foveated radius (`VRS+`): 100% native `1x1` center sharpness.
const FOVEA_INNER_RADIUS: f32 = 0.68;
/// Tier 0 (`Still`) mid-periphery ring outer radius (`VRS+`): `2x1` left/right, `1x2` top/bottom; `> 0.86` uses `2x2`.
const FOVEA_MID_RADIUS: f32 = 0.86;
/// Tier 0 (`Still`) aggressive Turbo (`VRS++`) inner sharp `1x1` focus ellipse radius.
const FOVEA_AGGRESSIVE_INNER_RADIUS: f32 = 0.55;
/// Tier 0 (`Still`) aggressive Turbo (`VRS++`) mid-periphery ring outer radius (`2x1`/`1x2`; `> 0.76` uses `2x2`).
const FOVEA_AGGRESSIVE_MID_RADIUS: f32 = 0.76;

/// Tier 1 (`Moving`) tighter ellipse radii for `VRS+` and `VRS++`.
const FOVEA_MOVING_INNER_RADIUS: f32 = 0.55;
const FOVEA_MOVING_MID_RADIUS: f32 = 0.76;
const FOVEA_AGGRESSIVE_MOVING_INNER_RADIUS: f32 = 0.48;
const FOVEA_AGGRESSIVE_MOVING_MID_RADIUS: f32 = 0.68;

/// Tier 2 (`FastPan`) tightest crisp focus center (`0.42 / 0.64`) with `2x2` outer periphery
/// and optional `2x4`/`4x2` beyond `0.86` when `AdditionalShadingRatesSupported` is true.
const FOVEA_FAST_INNER_RADIUS: f32 = 0.42;
const FOVEA_FAST_MID_RADIUS: f32 = 0.64;
const FOVEA_FAST_EXTREME_RADIUS: f32 = 0.86;

/// VelocityVRS camera-motion hysteresis thresholds (per frame).
const ANGULAR_TIER1_ENTER: f32 = 0.015;
const ANGULAR_TIER2_ENTER: f32 = 0.045;
const LINEAR_TIER1_ENTER: f32 = 0.20;
const LINEAR_TIER2_ENTER: f32 = 0.55;
const ANGULAR_TIER1_EXIT: f32 = 0.008;
const ANGULAR_TIER2_EXIT: f32 = 0.028;
const LINEAR_TIER1_EXIT: f32 = 0.12;
const LINEAR_TIER2_EXIT: f32 = 0.35;
/// Consecutive calm frames held before stepping down one VelocityVRS tier
/// (~15 frames prevents per-frame SRI flickering).
const HOLD_FRAMES_STEP_DOWN: u8 = 15;

/// Motion-velocity adaptive VRS tier selecting which pre-uploaded SRI in the
/// 3-tier immutable bank is bound on eligible full-resolution color targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum MotionTier {
    /// Camera still or slow movement: widest `1x1` center ellipse.
    Still = 0,
    /// Moderate camera turning or driving speed: tighter ellipse.
    Moving = 1,
    /// Fast camera pan or high-speed motion: tightest crisp center (`0.42 / 0.64`)
    /// with `2x2` outer periphery and optional `2x4`/`4x2` extreme corners.
    FastPan = 2,
}

impl MotionTier {
    pub const ALL: [MotionTier; 3] = [MotionTier::Still, MotionTier::Moving, MotionTier::FastPan];

    #[inline]
    pub const fn from_u8(raw: u8) -> Self {
        match raw {
            1 => MotionTier::Moving,
            2 => MotionTier::FastPan,
            _ => MotionTier::Still,
        }
    }

    #[inline]
    pub const fn as_usize(self) -> usize {
        self as usize
    }
}

/// Fast-escalate / slow-decay hysteresis state machine for VelocityVRS.
#[derive(Debug, Clone, Copy)]
struct VelocityTracker {
    tier: MotionTier,
    calm_frames: u8,
}

impl VelocityTracker {
    const fn new() -> Self {
        Self {
            tier: MotionTier::Still,
            calm_frames: 0,
        }
    }

    /// Advances the tracker by one frame of `(angular_rad, linear_units)` camera
    /// motion and returns `Some(new_tier)` only when the active tier changes.
    fn update(&mut self, angular_rad: f32, linear_units: f32) -> Option<MotionTier> {
        let ang = if angular_rad.is_finite() && angular_rad > 0.0 {
            angular_rad
        } else {
            0.0
        };
        let lin = if linear_units.is_finite() && linear_units > 0.0 {
            linear_units
        } else {
            0.0
        };

        let wants_tier2 = ang >= ANGULAR_TIER2_ENTER || lin >= LINEAR_TIER2_ENTER;
        let sustains_tier2 = ang >= ANGULAR_TIER2_EXIT || lin >= LINEAR_TIER2_EXIT;
        let wants_tier1 = ang >= ANGULAR_TIER1_ENTER || lin >= LINEAR_TIER1_ENTER;
        let sustains_tier1 = ang >= ANGULAR_TIER1_EXIT || lin >= LINEAR_TIER1_EXIT;

        let prev = self.tier;
        match self.tier {
            MotionTier::Still => {
                if wants_tier2 {
                    self.tier = MotionTier::FastPan;
                    self.calm_frames = 0;
                } else if wants_tier1 {
                    self.tier = MotionTier::Moving;
                    self.calm_frames = 0;
                }
            }
            MotionTier::Moving => {
                if wants_tier2 {
                    self.tier = MotionTier::FastPan;
                    self.calm_frames = 0;
                } else if sustains_tier1 {
                    self.calm_frames = 0;
                } else {
                    self.calm_frames = self.calm_frames.saturating_add(1);
                    if self.calm_frames >= HOLD_FRAMES_STEP_DOWN {
                        self.tier = MotionTier::Still;
                        self.calm_frames = 0;
                    }
                }
            }
            MotionTier::FastPan => {
                if sustains_tier2 {
                    self.calm_frames = 0;
                } else {
                    self.calm_frames = self.calm_frames.saturating_add(1);
                    if self.calm_frames >= HOLD_FRAMES_STEP_DOWN {
                        self.tier = MotionTier::Moving;
                        self.calm_frames = 0;
                    }
                }
            }
        }
        (self.tier != prev).then_some(self.tier)
    }
}

/// Resolved VRS mode for the current run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Completely disabled (`LARP_VRS=off`).
    Off,
    /// Native `RSSetShadingRate` forwarding only (`LARP_VRS=on`).
    On,
    /// Native VRS forwarding + cekcokGG Tier-2 Foveated Shading Rate Image (`LARP_VRS=foveated`).
    Foveated,
    /// Native VRS forwarding + tighter Turbo Tier-2 Foveated Shading Rate Image (`LARP_VRS=foveated-aggressive|turbo`).
    FoveatedAggressive,
}

impl Mode {
    /// True when a Tier-2 foveated Shading Rate Image mode (`Foveated` or `FoveatedAggressive`) is active.
    #[inline]
    pub const fn is_foveated(self) -> bool {
        matches!(self, Mode::Foveated | Mode::FoveatedAggressive)
    }
}

/// Raw `LARP_VRS` environment setting before resolving `Auto` against
/// `console::is_turbo()` and `console::is_pc_optimized()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Auto,
    Off,
    On,
    Foveated,
    FoveatedAggressive,
}

/// Cached host GPU VRS capabilities from `D3D12_FEATURE_D3D12_OPTIONS6`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Caps {
    /// `0` = NotSupported, `1` = Tier 1, `2` = Tier 2.
    pub tier: u8,
    /// Shading rate image tile size in pixels (typically 8, 16, or 32 on Tier 2; 0 otherwise).
    pub tile_size: u32,
    /// Whether `2x4`, `4x2`, and `4x4` rates are supported in addition to `1x1..=2x2`.
    pub additional_rates: bool,
}

/// Uploaded Tier-2 foveated Shading Rate Image (`R8_UINT`, permanently in
/// `D3D12_RESOURCE_STATE_SHADING_RATE_SOURCE`).
pub(crate) struct FoveatedImage {
    pub(crate) resource: ID3D12Resource,
    pub(crate) unknown: IUnknown,
    pub(crate) raw: usize,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) tiles_x: u32,
    pub(crate) tiles_y: u32,
    pub(crate) tile_size: u32,
}

// SAFETY: `ID3D12Resource` and `IUnknown` are free-threaded COM interfaces; the
// texture is immutable and permanently in `D3D12_RESOURCE_STATE_SHADING_RATE_SOURCE`
// once uploaded.
unsafe impl Send for FoveatedImage {}
// SAFETY: as above.
unsafe impl Sync for FoveatedImage {}

/// Pre-uploaded 3-tier immutable Shading Rate Image bank (`Still`, `Moving`,
/// `FastPan`) for a specific `(width, height, tile_size, mode, additional_rates)`.
struct FoveatedBank {
    tiers: [Arc<FoveatedImage>; 3],
    width: u32,
    height: u32,
    tile_size: u32,
    mode: Mode,
    additional_rates: bool,
}

impl FoveatedBank {
    #[inline]
    fn matches(&self, width: u32, height: u32, tile_size: u32, mode: Mode, additional_rates: bool) -> bool {
        self.width == width
            && self.height == height
            && self.tile_size == tile_size
            && self.mode == mode
            && self.additional_rates == additional_rates
    }
}

static CAPS: OnceLock<Caps> = OnceLock::new();
static FOVEATED_CACHE: RwLock<Option<FoveatedBank>> = RwLock::new(None);
static FOVEATED_BUILD_LOCK: Mutex<()> = Mutex::new(());
static FOVEATED_WARNED: AtomicBool = AtomicBool::new(false);
static ACTIVE_TIER: AtomicU8 = AtomicU8::new(MotionTier::Still as u8);
/// Monotonic epoch bumped ONLY when the active VelocityVRS tier changes or a
/// new SRI bank is uploaded (starts at 1 so `0` in `draw::State::default()`
/// always triggers initial synchronization).
static SRI_EPOCH: AtomicU64 = AtomicU64::new(1);
static VELOCITY_TRACKER: Mutex<VelocityTracker> = Mutex::new(VelocityTracker::new());

/// Current monotonic SRI epoch for zero-lock fast-path checking in `draw.rs`.
#[inline]
pub fn sri_epoch() -> u64 {
    SRI_EPOCH.load(Ordering::Acquire)
}

/// Active VelocityVRS motion tier (`Still`, `Moving`, or `FastPan`).
#[inline]
pub fn active_tier() -> MotionTier {
    MotionTier::from_u8(ACTIVE_TIER.load(Ordering::Acquire))
}

/// Updates VelocityVRS camera-motion hysteresis once per frame from the
/// camera's per-frame angular delta (`angular_rad`) and linear displacement
/// (`linear_units`). Updates `ACTIVE_TIER` and bumps `SRI_EPOCH` ONLY when
/// the active tier actually changes.
pub fn update_camera_motion(angular_rad: f32, linear_units: f32) {
    let changed = {
        let mut tracker = VELOCITY_TRACKER.lock().unwrap_or_else(|e| e.into_inner());
        tracker.update(angular_rad, linear_units)
    };
    if let Some(tier) = changed {
        ACTIVE_TIER.store(tier as u8, Ordering::Release);
        SRI_EPOCH.fetch_add(1, Ordering::Release);
    }
}

fn parse_asked(raw: Option<&str>) -> Asked {
    let Some(raw) = raw else {
        return Asked::Auto;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return Asked::Auto;
    }
    if trimmed.eq_ignore_ascii_case("off")
        || trimmed == "0"
        || trimmed.eq_ignore_ascii_case("false")
        || trimmed.eq_ignore_ascii_case("no")
    {
        return Asked::Off;
    }
    if trimmed.eq_ignore_ascii_case("on")
        || trimmed == "1"
        || trimmed.eq_ignore_ascii_case("native")
        || trimmed.eq_ignore_ascii_case("tier1")
    {
        return Asked::On;
    }
    if trimmed.eq_ignore_ascii_case("foveated-aggressive")
        || trimmed.eq_ignore_ascii_case("foveated_aggressive")
        || trimmed.eq_ignore_ascii_case("turbo")
        || trimmed.eq_ignore_ascii_case("vrs++")
    {
        return Asked::FoveatedAggressive;
    }
    if trimmed.eq_ignore_ascii_case("foveated")
        || trimmed.eq_ignore_ascii_case("vrs+")
        || trimmed.eq_ignore_ascii_case("tier2")
        || trimmed == "2"
    {
        return Asked::Foveated;
    }
    tracing::warn!(value = trimmed, "LARP_VRS: unknown value, falling back to auto");
    Asked::Auto
}

/// Parses `LARP_VRS` (`"auto"` / unset, `"foveated-aggressive"` / `"turbo"`,
/// `"foveated"`, `"on"`, `"off"`) given whether `Console::PcOptimized` and
/// Turbo mode are active.
pub fn parse_mode(raw: Option<&str>, pc_optimized: bool, turbo: bool) -> Mode {
    match parse_asked(raw) {
        Asked::Off => Mode::Off,
        Asked::On => Mode::On,
        Asked::Foveated => Mode::Foveated,
        Asked::FoveatedAggressive => Mode::FoveatedAggressive,
        Asked::Auto => {
            if turbo {
                Mode::FoveatedAggressive
            } else if pc_optimized {
                Mode::Foveated
            } else {
                Mode::On
            }
        }
    }
}

/// Active VRS mode for this process (zero-allocation fast path).
#[inline]
pub fn mode() -> Mode {
    static ASKED: OnceLock<Asked> = OnceLock::new();
    let asked = *ASKED.get_or_init(|| {
        let raw = std::env::var("LARP_VRS").ok();
        parse_asked(raw.as_deref())
    });
    match asked {
        Asked::Off => Mode::Off,
        Asked::On => Mode::On,
        Asked::Foveated => Mode::Foveated,
        Asked::FoveatedAggressive => Mode::FoveatedAggressive,
        Asked::Auto => {
            if crate::host::is_intel_gpu()
                || crate::console::is_pascal_4gb()
                || crate::console::is_ultra_light()
            {
                // Intel Arc uses XeSS; Pascal GP107 lacks hardware VRS and routes
                // foveated shading through software velocity-stencil VRS instead;
                // ultra-light pairs DLSS Performance with 85% draw_scale where
                // RAGE's motion-based 2x2/4x2 VRS produces pixelated blocks on
                // moving asphalt. Explicit `LARP_VRS=on|foveated` still overrides.
                Mode::Off
            } else if crate::console::is_handheld() {
                // Handheld small 720p screens hide peripheral coarse shading well.
                Mode::FoveatedAggressive
            } else {
                // Native content-aware RAGE VRS only (`1x1` on high-contrast
                // textures/lamps/cutscene edges; avoids visible 2x2/4x2 blocks
                // on screen peripheries when paired with DLSS/FSR).
                // Forced foveation remains opt-in via `LARP_VRS=foveated` or
                // `LARP_VRS=foveated-aggressive`.
                Mode::On
            }
        }
    }
}

/// Pure helper computing the compact HUD label from `(mode, caps)`.
pub const fn label_for(mode: Mode, caps: Caps) -> Option<&'static str> {
    match mode {
        Mode::Off => None,
        Mode::On => {
            if caps.tier >= 1 {
                Some("VRS")
            } else {
                None
            }
        }
        Mode::Foveated => {
            if caps.tier >= 2 && caps.tile_size > 0 {
                Some("VRS+")
            } else if caps.tier >= 1 {
                Some("VRS")
            } else {
                None
            }
        }
        Mode::FoveatedAggressive => {
            if caps.tier >= 2 && caps.tile_size > 0 {
                Some("VRS++")
            } else if caps.tier >= 1 {
                Some("VRS")
            } else {
                None
            }
        }
    }
}

/// Compact indicator label for HUD/telemetry:
/// - `Some("VRS++")` when Tier-2 Aggressive Foveated VRS++ (Turbo) is active
/// - `Some("VRS+")` when Tier-2 Dynamic Foveated VRS+ is active
/// - `Some("VRS")` when Tier-1 / native VRS forwarding is active
/// - `None` when disabled or unsupported by the host GPU
pub fn active_label() -> Option<&'static str> {
    let m = mode();
    if m == Mode::Off {
        return None;
    }
    let caps = CAPS.get().copied().or_else(|| crate::host::host().map(caps))?;
    label_for(m, caps).or_else(|| crate::pascal::software_stencil_vrs().then_some("SW-VRS"))
}

/// Queries and caches host GPU VRS capabilities via `D3D12_FEATURE_D3D12_OPTIONS6`.
pub(crate) fn caps(host: &Host) -> Caps {
    *CAPS.get_or_init(|| {
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS6::default();
        // SAFETY: `CheckFeatureSupport` writes `options` of exact `size_of_val(&options)`.
        let ok = unsafe {
            host.device
                .CheckFeatureSupport(
                    D3D12_FEATURE_D3D12_OPTIONS6,
                    (&raw mut options).cast(),
                    size_of_val(&options) as u32,
                )
                .is_ok()
        };
        let c = if ok {
            let tier = match options.VariableShadingRateTier {
                D3D12_VARIABLE_SHADING_RATE_TIER_2 => 2,
                D3D12_VARIABLE_SHADING_RATE_TIER_1 => 1,
                _ => 0,
            };
            Caps {
                tier,
                tile_size: if tier >= 2 { options.ShadingRateImageTileSize } else { 0 },
                additional_rates: options.AdditionalShadingRatesSupported.as_bool(),
            }
        } else {
            Caps::default()
        };
        let m = mode();
        tracing::info!(
            tier = c.tier,
            tile_size = c.tile_size,
            additional_rates = c.additional_rates,
            mode = ?m,
            active = label_for(m, c).unwrap_or("off"),
            "host device: variable rate shading (VRS)"
        );
        c
    })
}

/// True when Tier-2 foveated VRS+/VRS++ is enabled and supported by the host GPU.
#[inline]
pub(crate) fn foveated_active(host: &Host) -> bool {
    if !mode().is_foveated() {
        return false;
    }
    let c = caps(host);
    c.tier >= 2 && c.tile_size > 0
}

/// Sanitizes a raw console `D3D12_SHADING_RATE` value against host capabilities.
pub const fn sanitize_shading_rate(raw: u32, additional_rates: bool) -> u32 {
    match raw {
        0x0 | 0x1 | 0x4 | 0x5 => raw,
        0x6 | 0x9 | 0xA => {
            if additional_rates {
                raw
            } else {
                RATE_2X2 as u32
            }
        }
        _ => RATE_1X1 as u32,
    }
}

/// Sanitizes a raw console `D3D12_SHADING_RATE_COMBINER` value.
pub const fn sanitize_combiner(raw: u32) -> u32 {
    if raw <= COMBINER_SUM {
        raw
    } else {
        COMBINER_PASSTHROUGH
    }
}

/// Computes the effective `(base_rate, combiners, use_foveated_sri)` to bind on
/// the host command list for a graphics draw.
pub const fn effective_state(
    mode: Mode,
    caps: Caps,
    title_rate: u32,
    num_rtvs: usize,
    foveated_eligible: bool,
) -> (u32, Option<[u32; 2]>, bool) {
    if matches!(mode, Mode::Off) || caps.tier == 0 {
        return (RATE_1X1 as u32, None, false);
    }
    let rate = sanitize_shading_rate(title_rate, caps.additional_rates);
    if mode.is_foveated() && caps.tier >= 2 && caps.tile_size > 0 && foveated_eligible {
        let image_combiner = if rate == RATE_1X1 as u32 {
            COMBINER_OVERRIDE
        } else {
            COMBINER_MAX
        };
        return (rate, Some([COMBINER_PASSTHROUGH, image_combiner]), true);
    }
    // Non-eligible target or native-only mode: never bind foveated SRI, always reset combiners to None.
    // On depth-only / shadow passes (num_rtvs == 0) in foveated mode, also reset shading rate to 1x1.
    if mode.is_foveated() && num_rtvs == 0 {
        return (RATE_1X1 as u32, None, false);
    }
    (rate, None, false)
}

/// Determines whether a graphics draw's render target configuration is eligible
/// for the Tier-2 foveated Shading Rate Image, enforcing all D3D12 validation rules.
#[allow(clippy::too_many_arguments)]
pub fn is_foveated_eligible(
    num_rtvs: usize,
    rt_width: u32,
    rt_height: u32,
    max_bound_w: u32,
    max_bound_h: u32,
    out_width: u32,
    out_height: u32,
    sample_count: u32,
    viewport_dims: Option<(f32, f32)>,
    sri_tiles_x: u32,
    sri_tiles_y: u32,
    tile_size: u32,
) -> bool {
    // Never apply foveation to depth-only / shadow passes or MSAA targets.
    if num_rtvs == 0 || sample_count != 1 {
        return false;
    }
    if rt_width == 0 || rt_height == 0 || out_width == 0 || out_height == 0 || tile_size == 0 {
        return false;
    }
    // Must be a full-resolution scene target (>= 75% and <= 100% of output size).
    // This rejects shadow maps, half-res buffers, tiny LUTs, and larger-than-output
    // targets such as a 4K UI overlay plane while output is 1080p.
    let min_w = out_width.saturating_mul(3) / 4;
    let min_h = out_height.saturating_mul(3) / 4;
    if rt_width < min_w || rt_height < min_h || rt_width > out_width || rt_height > out_height {
        return false;
    }
    // Reject sub-viewport draws (e.g. minimap, decoration bake corner, small HUD widgets).
    if let Some((vp_w, vp_h)) = viewport_dims
        && (vp_w < rt_width as f32 * 0.75 || vp_h < rt_height as f32 * 0.75)
    {
        return false;
    }
    // Strict D3D12 Tier-2 validation: SRI dimensions must be >= ceil(bound_w / tile_size)
    // x ceil(bound_h / tile_size) across all bound RTVs and DSV.
    let req_tx = max_bound_w.max(rt_width).div_ceil(tile_size);
    let req_ty = max_bound_h.max(rt_height).div_ceil(tile_size);
    sri_tiles_x >= req_tx && sri_tiles_y >= req_ty
}

/// Pure foveated Tier-2 Shading Rate Image generator with configurable inner
/// (`1x1`), mid (`2x1`/`1x2`), and optional extreme (`2x4`/`4x2` when
/// `additional_rates` is supported) normalized ellipse radii.
fn build_foveated_tiles_with_radii(
    width: u32,
    height: u32,
    tile_size: u32,
    inner_radius: f32,
    mid_radius: f32,
    extreme_radius: Option<f32>,
) -> (u32, u32, Vec<u8>) {
    if width == 0 || height == 0 || tile_size == 0 {
        return (0, 0, Vec::new());
    }
    let tiles_x = width.div_ceil(tile_size);
    let tiles_y = height.div_ceil(tile_size);
    let mut data = vec![RATE_1X1; (tiles_x as usize) * (tiles_y as usize)];
    let w_f = width as f32;
    let h_f = height as f32;
    let tile_f = tile_size as f32;
    let inner_r2 = inner_radius * inner_radius;
    let mid_r2 = mid_radius * mid_radius;
    let extreme_r2 = extreme_radius.map(|r| r * r);

    for ty in 0..tiles_y {
        let py = ((ty as f32 + 0.5) * tile_f).min(h_f);
        let ny = (py / h_f) * 2.0 - 1.0;
        let ny2 = ny * ny;
        let row_offset = (ty as usize) * (tiles_x as usize);
        for tx in 0..tiles_x {
            let px = ((tx as f32 + 0.5) * tile_f).min(w_f);
            let nx = (px / w_f) * 2.0 - 1.0;
            let r2 = nx * nx + ny2;
            let rate = if r2 <= inner_r2 {
                RATE_1X1
            } else if r2 <= mid_r2 {
                if nx.abs() >= ny.abs() {
                    RATE_2X1
                } else {
                    RATE_1X2
                }
            } else if let Some(ext_r2) = extreme_r2
                && r2 > ext_r2
            {
                if nx.abs() >= ny.abs() {
                    RATE_2X4
                } else {
                    RATE_4X2
                }
            } else {
                RATE_2X2
            };
            data[row_offset + tx as usize] = rate;
        }
    }
    (tiles_x, tiles_y, data)
}

/// Returns `(inner_radius, mid_radius, extreme_radius_opt)` for a `(mode, tier, additional_rates)` tuple.
const fn radii_for(mode: Mode, tier: MotionTier, additional_rates: bool) -> (f32, f32, Option<f32>) {
    match (mode, tier) {
        (Mode::FoveatedAggressive, MotionTier::Still) => {
            (FOVEA_AGGRESSIVE_INNER_RADIUS, FOVEA_AGGRESSIVE_MID_RADIUS, None)
        }
        (_, MotionTier::Still) => (FOVEA_INNER_RADIUS, FOVEA_MID_RADIUS, None),
        (Mode::FoveatedAggressive, MotionTier::Moving) => {
            (FOVEA_AGGRESSIVE_MOVING_INNER_RADIUS, FOVEA_AGGRESSIVE_MOVING_MID_RADIUS, None)
        }
        (_, MotionTier::Moving) => (FOVEA_MOVING_INNER_RADIUS, FOVEA_MOVING_MID_RADIUS, None),
        (_, MotionTier::FastPan) => (
            FOVEA_FAST_INNER_RADIUS,
            FOVEA_FAST_MID_RADIUS,
            if additional_rates {
                Some(FOVEA_FAST_EXTREME_RADIUS)
            } else {
                None
            },
        ),
    }
}

/// Pure foveated Tier-2 Shading Rate Image generator (`Mode::Foveated`, `MotionTier::Still`):
///
/// Produces `(tiles_x, tiles_y, data)` as an `R8_UINT` row-major tile grid where:
/// - Inner `~68%` radius ellipse (screen center): `0x0` (`1x1` native pixel sharpness)
/// - Mid-periphery ring (`~68%..=86%` radius): `0x4` (`2x1`) on left/right edges or
///   `0x1` (`1x2`) on top/bottom edges
/// - Far outer borders/corners (`> 86%` radius): `0x5` (`2x2`, 1/4 pixel-shader cost)
pub fn build_foveated_tiles(width: u32, height: u32, tile_size: u32) -> (u32, u32, Vec<u8>) {
    build_foveated_tiles_with_radii(
        width,
        height,
        tile_size,
        FOVEA_INNER_RADIUS,
        FOVEA_MID_RADIUS,
        None,
    )
}

/// Pure foveated Tier-2 Shading Rate Image generator for a specific [`Mode`] at `MotionTier::Still`:
/// - `Mode::FoveatedAggressive` (`VRS++`): `0.55` inner `1x1`, `0.55..=0.76` mid `2x1`/`1x2`, `> 0.76` outer `2x2`
/// - Otherwise (`Mode::Foveated`): `0.68` inner `1x1`, `0.68..=0.86` mid `2x1`/`1x2`, `> 0.86` outer `2x2`
pub fn build_foveated_tiles_for_mode(
    mode: Mode,
    width: u32,
    height: u32,
    tile_size: u32,
) -> (u32, u32, Vec<u8>) {
    build_foveated_tiles_for_tier(mode, MotionTier::Still, width, height, tile_size, false)
}

/// Pure VelocityVRS Tier-2 Shading Rate Image generator for a specific `(mode, tier, additional_rates)`.
/// Emits `RATE_2X4` (`0x6`) / `RATE_4X2` (`0x9`) beyond `0.86` radius ONLY on
/// `MotionTier::FastPan` when `additional_rates` is `true`.
pub fn build_foveated_tiles_for_tier(
    mode: Mode,
    tier: MotionTier,
    width: u32,
    height: u32,
    tile_size: u32,
    additional_rates: bool,
) -> (u32, u32, Vec<u8>) {
    let (inner, mid, extreme) = radii_for(mode, tier, additional_rates);
    build_foveated_tiles_with_radii(width, height, tile_size, inner, mid, extreme)
}

/// Ensures the cached 3-tier VelocityVRS Shading Rate Image bank matches
/// `(width, height)` and the active foveated mode, uploading all 3 immutable
/// `D3D12_RESOURCE_STATE_SHADING_RATE_SOURCE` `R8_UINT` `Texture2D`s once when
/// first needed or after a swapchain resize.
pub(crate) fn ensure_foveated_image(host: &Host, width: u32, height: u32) {
    if width == 0 || height == 0 || !foveated_active(host) {
        return;
    }
    let m = mode();
    let c = caps(host);
    // Fast path: read lock check.
    if let Ok(guard) = FOVEATED_CACHE.read()
        && let Some(bank) = guard.as_ref()
        && bank.matches(width, height, c.tile_size, m, c.additional_rates)
    {
        return;
    }
    let _build = FOVEATED_BUILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // Double-check after acquiring build lock.
    if let Ok(guard) = FOVEATED_CACHE.read()
        && let Some(bank) = guard.as_ref()
        && bank.matches(width, height, c.tile_size, m, c.additional_rates)
    {
        return;
    }
    match upload_foveated_bank(host, width, height, c.tile_size, m, c.additional_rates) {
        Ok(bank) => {
            let tag = label_for(m, c).unwrap_or("VRS+");
            let tiles_x = bank.tiers[0].tiles_x;
            let tiles_y = bank.tiers[0].tiles_y;
            tracing::info!(
                width,
                height,
                tile_size = c.tile_size,
                tiles_x,
                tiles_y,
                additional_rates = c.additional_rates,
                mode = ?m,
                "{tag}: uploaded 3-tier VelocityVRS shading rate image bank"
            );
            {
                let mut guard = FOVEATED_CACHE.write().unwrap_or_else(|e| e.into_inner());
                *guard = Some(bank);
            }
            SRI_EPOCH.fetch_add(1, Ordering::Release);
        }
        Err(error) => {
            if !FOVEATED_WARNED.swap(true, Ordering::Relaxed) {
                tracing::warn!(
                    width,
                    height,
                    tile_size = c.tile_size,
                    mode = ?m,
                    %error,
                    "VRS+: failed to upload 3-tier VelocityVRS shading rate image bank; falling back to native VRS"
                );
            }
        }
    }
}

/// Returns the cached Tier-2 foveated Shading Rate Image for the current output
/// resolution and active VelocityVRS motion tier, lazily building/rebuilding
/// the 3-tier bank if the swapchain size changed.
pub(crate) fn foveated_image(host: &Host) -> Option<Arc<FoveatedImage>> {
    if !foveated_active(host) {
        return None;
    }
    let (out_w, out_h) = crate::host::swapchain_size()?;
    let m = mode();
    let c = caps(host);
    let tier = active_tier().as_usize();
    {
        let guard = FOVEATED_CACHE.read().unwrap_or_else(|e| e.into_inner());
        if let Some(bank) = guard.as_ref()
            && bank.matches(out_w, out_h, c.tile_size, m, c.additional_rates)
        {
            return Some(Arc::clone(&bank.tiers[tier]));
        }
    }
    ensure_foveated_image(host, out_w, out_h);
    let guard = FOVEATED_CACHE.read().unwrap_or_else(|e| e.into_inner());
    guard
        .as_ref()
        .filter(|bank| bank.matches(out_w, out_h, c.tile_size, m, c.additional_rates))
        .map(|bank| Arc::clone(&bank.tiers[tier]))
}

fn upload_foveated_bank(
    host: &Host,
    width: u32,
    height: u32,
    tile_size: u32,
    mode: Mode,
    additional_rates: bool,
) -> windows::core::Result<FoveatedBank> {
    let grids = MotionTier::ALL.map(|tier| {
        build_foveated_tiles_for_tier(mode, tier, width, height, tile_size, additional_rates)
    });
    let (tiles_x, tiles_y, _) = &grids[0];
    let (tiles_x, tiles_y) = (*tiles_x, *tiles_y);
    if tiles_x == 0 || tiles_y == 0 {
        return Err(windows::core::Error::empty());
    }

    let tex_desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: u64::from(tiles_x),
        Height: tiles_y,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8_UINT,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: D3D12_RESOURCE_FLAG_NONE,
    };

    let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
    let mut total_bytes = 0u64;
    // SAFETY: queries footprint for subresource 0 of `tex_desc`.
    unsafe {
        host.device.GetCopyableFootprints(
            &tex_desc,
            0,
            1,
            0,
            Some(&mut footprint),
            None,
            None,
            Some(&mut total_bytes),
        );
    }

    let default_heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let upload_desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: total_bytes.max(256),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_NONE,
    };
    let upload_heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_UPLOAD,
        ..Default::default()
    };

    let row_pitch = footprint.Footprint.RowPitch as usize;
    let row_bytes = tiles_x as usize;

    let mut resources: Vec<ID3D12Resource> = Vec::with_capacity(3);
    let mut uploads: Vec<ID3D12Resource> = Vec::with_capacity(3);

    for (_, _, tiles) in &grids {
        let mut resource: Option<ID3D12Resource> = None;
        // SAFETY: valid device, heap props, texture desc, and initial COPY_DEST state.
        unsafe {
            host.device.CreateCommittedResource(
                &default_heap,
                D3D12_HEAP_FLAG_NONE,
                &tex_desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut resource,
            )?;
        }
        let resource = resource.ok_or_else(windows::core::Error::empty)?;

        let mut upload: Option<ID3D12Resource> = None;
        // SAFETY: valid upload buffer allocation.
        unsafe {
            host.device.CreateCommittedResource(
                &upload_heap,
                D3D12_HEAP_FLAG_NONE,
                &upload_desc,
                D3D12_RESOURCE_STATE_GENERIC_READ,
                None,
                &mut upload,
            )?;
        }
        let upload = upload.ok_or_else(windows::core::Error::empty)?;

        let mut mapped: *mut std::ffi::c_void = std::ptr::null_mut();
        // SAFETY: mapping upload buffer to write row-aligned R8_UINT shading rate tiles.
        unsafe {
            upload.Map(0, None, Some(&mut mapped))?;
            let dst_base = mapped.cast::<u8>().add(footprint.Offset as usize);
            for y in 0..tiles_y as usize {
                std::ptr::copy_nonoverlapping(
                    tiles.as_ptr().add(y * row_bytes),
                    dst_base.add(y * row_pitch),
                    row_bytes,
                );
            }
            upload.Unmap(0, None);
        }

        resources.push(resource);
        uploads.push(upload);
    }

    // One-shot direct command list: upload all 3 tiers and transition each
    // COPY_DEST -> SHADING_RATE_SOURCE once permanently (zero per-frame uploads
    // or barriers).
    // SAFETY: valid device creating temporary allocator and direct command list.
    let (allocator, list): (ID3D12CommandAllocator, ID3D12GraphicsCommandList) = unsafe {
        let allocator: ID3D12CommandAllocator =
            host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
        let list: ID3D12GraphicsCommandList =
            host.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
        (allocator, list)
    };

    for i in 0..3 {
        let mut dst_loc = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::ManuallyDrop::new(Some(resources[i].clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        let mut src_loc = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::ManuallyDrop::new(Some(uploads[i].clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
        };
        // SAFETY: open direct list, valid source/dest locations; drop cloned COM refs after copy.
        unsafe {
            list.CopyTextureRegion(&dst_loc, 0, 0, 0, &src_loc, None);
            std::mem::ManuallyDrop::drop(&mut dst_loc.pResource);
            std::mem::ManuallyDrop::drop(&mut src_loc.pResource);
        }
    }

    let barriers = [
        crate::host::transition(
            &resources[0],
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_SHADING_RATE_SOURCE,
        ),
        crate::host::transition(
            &resources[1],
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_SHADING_RATE_SOURCE,
        ),
        crate::host::transition(
            &resources[2],
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_SHADING_RATE_SOURCE,
        ),
    ];

    // SAFETY: open direct list with valid transition barriers for all 3 textures.
    let record_res = unsafe {
        list.ResourceBarrier(&barriers);
        list.Close()
    };
    record_res?;

    // Execute on graphics queue and wait synchronously so `uploads`, `list`, and `allocator`
    // can be dropped immediately and all 3 textures are guaranteed ready in SHADING_RATE_SOURCE.
    host.run_one_shot(&list)?;
    drop(list);
    drop(allocator);
    drop(uploads);

    let mut tiers_vec: Vec<Arc<FoveatedImage>> = Vec::with_capacity(3);
    for resource in resources {
        let unknown = resource.cast::<IUnknown>()?;
        let raw = resource.as_raw() as usize;
        tiers_vec.push(Arc::new(FoveatedImage {
            resource,
            unknown,
            raw,
            width,
            height,
            tiles_x,
            tiles_y,
            tile_size,
        }));
    }
    let tiers: [Arc<FoveatedImage>; 3] = tiers_vec
        .try_into()
        .map_err(|_| windows::core::Error::empty())?;

    Ok(FoveatedBank {
        tiers,
        width,
        height,
        tile_size,
        mode,
        additional_rates,
    })
}

/// Resets host VRS state to `1x1` with no shading rate image on a direct command list
/// (e.g. before internal helper passes like depth-twin plane draws).
pub(crate) fn reset_on_list(host: &Host, list: &ID3D12GraphicsCommandList7) {
    if mode() == Mode::Off {
        return;
    }
    let c = caps(host);
    if c.tier == 0 {
        return;
    }
    // SAFETY: an open direct command list on a VRS-capable device; List7 inherits List5.
    unsafe {
        if c.tier >= 2 {
            list.RSSetShadingRateImage(None);
        }
        list.RSSetShadingRate(D3D12_SHADING_RATE_1X1, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_larp_vrs_modes() {
        // Auto / unset resolves to FoveatedAggressive in Turbo (default for pc-optimized),
        // Foveated in non-Turbo PcOptimized, and On otherwise.
        assert_eq!(parse_mode(None, true, true), Mode::FoveatedAggressive);
        assert_eq!(parse_mode(None, false, true), Mode::FoveatedAggressive);
        assert_eq!(parse_mode(None, true, false), Mode::Foveated);
        assert_eq!(parse_mode(None, false, false), Mode::On);
        assert_eq!(parse_mode(Some(""), true, true), Mode::FoveatedAggressive);
        assert_eq!(parse_mode(Some(""), true, false), Mode::Foveated);
        assert_eq!(parse_mode(Some(""), false, false), Mode::On);
        assert_eq!(parse_mode(Some("auto"), true, true), Mode::FoveatedAggressive);
        assert_eq!(parse_mode(Some("auto"), true, false), Mode::Foveated);
        assert_eq!(parse_mode(Some("AUTO"), false, false), Mode::On);

        // Explicit overrides always win regardless of console profile or Turbo.
        assert_eq!(parse_mode(Some("off"), true, true), Mode::Off);
        assert_eq!(parse_mode(Some("0"), true, true), Mode::Off);
        assert_eq!(parse_mode(Some("false"), false, false), Mode::Off);
        assert_eq!(parse_mode(Some("on"), true, true), Mode::On);
        assert_eq!(parse_mode(Some("1"), false, true), Mode::On);
        assert_eq!(parse_mode(Some("native"), true, true), Mode::On);
        assert_eq!(parse_mode(Some("foveated"), false, true), Mode::Foveated);
        assert_eq!(parse_mode(Some("VRS+"), false, false), Mode::Foveated);
        assert_eq!(parse_mode(Some("  foveated  "), true, true), Mode::Foveated);
        assert_eq!(parse_mode(Some("foveated-aggressive"), false, false), Mode::FoveatedAggressive);
        assert_eq!(parse_mode(Some("TURBO"), false, false), Mode::FoveatedAggressive);
        assert_eq!(parse_mode(Some("VRS++"), false, false), Mode::FoveatedAggressive);

        // Unknown values fall back to auto.
        assert_eq!(parse_mode(Some("bogus"), true, true), Mode::FoveatedAggressive);
        assert_eq!(parse_mode(Some("bogus"), true, false), Mode::Foveated);
        assert_eq!(parse_mode(Some("bogus"), false, false), Mode::On);
    }

    #[test]
    fn active_label_reflects_mode_and_hardware_tier() {
        let none = Caps { tier: 0, tile_size: 0, additional_rates: false };
        let tier1 = Caps { tier: 1, tile_size: 0, additional_rates: false };
        let tier2 = Caps { tier: 2, tile_size: 16, additional_rates: true };
        let tier2_bad_tile = Caps { tier: 2, tile_size: 0, additional_rates: true };

        assert_eq!(label_for(Mode::Off, tier2), None);
        assert_eq!(label_for(Mode::On, none), None);
        assert_eq!(label_for(Mode::Foveated, none), None);
        assert_eq!(label_for(Mode::FoveatedAggressive, none), None);
        assert_eq!(label_for(Mode::On, tier1), Some("VRS"));
        assert_eq!(label_for(Mode::On, tier2), Some("VRS"));
        assert_eq!(label_for(Mode::Foveated, tier1), Some("VRS"));
        assert_eq!(label_for(Mode::Foveated, tier2), Some("VRS+"));
        assert_eq!(label_for(Mode::Foveated, tier2_bad_tile), Some("VRS"));
        assert_eq!(label_for(Mode::FoveatedAggressive, tier1), Some("VRS"));
        assert_eq!(label_for(Mode::FoveatedAggressive, tier2), Some("VRS++"));
        assert_eq!(label_for(Mode::FoveatedAggressive, tier2_bad_tile), Some("VRS"));
    }

    #[test]
    fn build_foveated_tiles_geometry_and_validity() {
        for &(w, h, tile) in &[(1920, 1080, 16), (2560, 1440, 16), (3840, 2160, 8), (1280, 720, 32)] {
            let (tx, ty, data) = build_foveated_tiles(w, h, tile);
            assert_eq!(tx, w.div_ceil(tile));
            assert_eq!(ty, h.div_ceil(tile));
            assert_eq!(data.len(), (tx * ty) as usize);

            // Every tile must be a valid D3D12 Tier-2 shading rate byte (no invalid values).
            for &b in &data {
                assert!(
                    matches!(b, RATE_1X1 | RATE_1X2 | RATE_2X1 | RATE_2X2),
                    "unexpected shading rate byte {b:#x}"
                );
            }

            // Exact screen center must be 1x1 native sharpness.
            let cx = (tx / 2) as usize;
            let cy = (ty / 2) as usize;
            assert_eq!(data[cy * tx as usize + cx], RATE_1X1, "center must be 1x1 for {w}x{h} tile={tile}");

            // All four far corners must be 2x2.
            let last_x = (tx - 1) as usize;
            let last_y = (ty - 1) as usize;
            assert_eq!(data[0], RATE_2X2, "top-left corner must be 2x2");
            assert_eq!(data[last_x], RATE_2X2, "top-right corner must be 2x2");
            assert_eq!(data[last_y * tx as usize], RATE_2X2, "bottom-left corner must be 2x2");
            assert_eq!(data[last_y * tx as usize + last_x], RATE_2X2, "bottom-right corner must be 2x2");
        }

        // Mid-periphery directional rates at 1920x1080 (tile=16 -> 120x68).
        let (tx, ty, data) = build_foveated_tiles(1920, 1080, 16);
        let mid_y = (ty / 2) as usize;
        let mid_x = (tx / 2) as usize;
        // ~77% radius along horizontal midline (nx = -0.77 -> tx ~ 14) -> 2x1.
        let horiz_ring_x = ((1.0 - 0.77) * 0.5 * tx as f32) as usize;
        assert_eq!(data[mid_y * tx as usize + horiz_ring_x], RATE_2X1);
        // ~77% radius along vertical midline (ny = -0.77 -> ty ~ 8) -> 1x2.
        let vert_ring_y = ((1.0 - 0.77) * 0.5 * ty as f32) as usize;
        assert_eq!(data[vert_ring_y * tx as usize + mid_x], RATE_1X2);

        // Degenerate zero inputs return empty safely.
        assert_eq!(build_foveated_tiles(0, 1080, 16), (0, 0, Vec::new()));
        assert_eq!(build_foveated_tiles(1920, 0, 16), (0, 0, Vec::new()));
        assert_eq!(build_foveated_tiles(1920, 1080, 0), (0, 0, Vec::new()));
    }

    #[test]
    fn foveated_aggressive_has_more_2x2_outer_tiles_and_keeps_center_1x1() {
        for &(w, h, tile) in &[(1920, 1080, 16), (2560, 1440, 16), (3840, 2160, 8), (1280, 720, 32)] {
            let (tx, ty, normal) = build_foveated_tiles_for_mode(Mode::Foveated, w, h, tile);
            let (tx_a, ty_a, aggressive) =
                build_foveated_tiles_for_mode(Mode::FoveatedAggressive, w, h, tile);
            assert_eq!((tx, ty), (tx_a, ty_a));
            assert_eq!(normal.len(), aggressive.len());

            for &b in &aggressive {
                assert!(
                    matches!(b, RATE_1X1 | RATE_1X2 | RATE_2X1 | RATE_2X2),
                    "unexpected shading rate byte {b:#x}"
                );
            }

            // Center focus area stays strictly 1x1 sharp.
            let cx = (tx / 2) as usize;
            let cy = (ty / 2) as usize;
            assert_eq!(
                aggressive[cy * tx as usize + cx],
                RATE_1X1,
                "VRS++ center must stay 1x1 for {w}x{h} tile={tile}"
            );

            // Strictly more 2x2 outer tiles and strictly fewer 1x1 tiles than standard Foveated.
            let normal_2x2 = normal.iter().filter(|&&r| r == RATE_2X2).count();
            let aggr_2x2 = aggressive.iter().filter(|&&r| r == RATE_2X2).count();
            let normal_1x1 = normal.iter().filter(|&&r| r == RATE_1X1).count();
            let aggr_1x1 = aggressive.iter().filter(|&&r| r == RATE_1X1).count();
            assert!(
                aggr_2x2 > normal_2x2,
                "expected VRS++ 2x2 tiles ({aggr_2x2}) > VRS+ ({normal_2x2}) for {w}x{h} tile={tile}"
            );
            assert!(
                aggr_1x1 < normal_1x1,
                "expected VRS++ 1x1 tiles ({aggr_1x1}) < VRS+ ({normal_1x1}) for {w}x{h} tile={tile}"
            );
        }

        // Verify aggressive mid-ring (0.55..=0.76) directional shading and outer > 0.76 -> 2x2.
        let (tx, ty, data) = build_foveated_tiles_for_mode(Mode::FoveatedAggressive, 1920, 1080, 16);
        let mid_y = (ty / 2) as usize;
        let mid_x = (tx / 2) as usize;
        // ~65% radius along horizontal midline -> 2x1.
        let horiz_ring_x = ((1.0 - 0.65) * 0.5 * tx as f32) as usize;
        assert_eq!(data[mid_y * tx as usize + horiz_ring_x], RATE_2X1);
        // ~65% radius along vertical midline -> 1x2.
        let vert_ring_y = ((1.0 - 0.65) * 0.5 * ty as f32) as usize;
        assert_eq!(data[vert_ring_y * tx as usize + mid_x], RATE_1X2);
        // ~80% radius along horizontal midline (2x1 in standard Foveated, 2x2 in FoveatedAggressive!).
        let outer_x = ((1.0 - 0.80) * 0.5 * tx as f32) as usize;
        assert_eq!(data[mid_y * tx as usize + outer_x], RATE_2X2);
    }

    #[test]
    fn sanitize_rates_and_effective_state() {
        let tier1 = Caps { tier: 1, tile_size: 0, additional_rates: false };
        let tier2_basic = Caps { tier: 2, tile_size: 16, additional_rates: false };
        let tier2_full = Caps { tier: 2, tile_size: 16, additional_rates: true };

        // Additional rates clamp to 2x2 when unsupported.
        assert_eq!(sanitize_shading_rate(RATE_4X4 as u32, false), RATE_2X2 as u32);
        assert_eq!(sanitize_shading_rate(RATE_4X4 as u32, true), RATE_4X4 as u32);
        assert_eq!(sanitize_shading_rate(0xFF, true), RATE_1X1 as u32);

        // Tier-2 foveated (both Foveated and FoveatedAggressive) on eligible full-res RT:
        // 1x1 title uses OVERRIDE, coarser title uses MAX.
        for m in [Mode::Foveated, Mode::FoveatedAggressive] {
            assert_eq!(
                effective_state(m, tier2_full, RATE_1X1 as u32, 1, true),
                (RATE_1X1 as u32, Some([COMBINER_PASSTHROUGH, COMBINER_OVERRIDE]), true)
            );
            assert_eq!(
                effective_state(m, tier2_full, RATE_2X1 as u32, 1, true),
                (RATE_2X1 as u32, Some([COMBINER_PASSTHROUGH, COMBINER_MAX]), true)
            );
            // Depth-only / shadow pass in foveated mode resets to 1x1 and unbinds SRI.
            assert_eq!(
                effective_state(m, tier2_full, RATE_2X2 as u32, 0, false),
                (RATE_1X1 as u32, None, false)
            );
        }

        // Native-only / Tier-1 forwards sanitized base rate with None combiners and no SRI.
        assert_eq!(
            effective_state(Mode::On, tier1, RATE_2X2 as u32, 1, true),
            (RATE_2X2 as u32, None, false)
        );
        assert_eq!(
            effective_state(Mode::On, tier2_basic, RATE_4X4 as u32, 1, false),
            (RATE_2X2 as u32, None, false)
        );
    }

    #[test]
    fn foveated_eligibility_enforces_d3d12_rules() {
        let (tx, ty) = (1920u32.div_ceil(16), 1080u32.div_ceil(16));

        // Full-res 1080p color RT -> eligible.
        assert!(is_foveated_eligible(1, 1920, 1080, 1920, 1080, 1920, 1080, 1, Some((1920.0, 1080.0)), tx, ty, 16));
        // 80% DRS RT -> eligible.
        assert!(is_foveated_eligible(2, 1536, 864, 1536, 864, 1920, 1080, 1, Some((1536.0, 864.0)), tx, ty, 16));
        // Depth-only / shadow pass -> NOT eligible.
        assert!(!is_foveated_eligible(0, 1920, 1080, 1920, 1080, 1920, 1080, 1, None, tx, ty, 16));
        // Half-res RT -> NOT eligible.
        assert!(!is_foveated_eligible(1, 960, 540, 960, 540, 1920, 1080, 1, None, tx, ty, 16));
        // 4K UI overlay plane while output is 1080p -> NOT eligible (also larger than SRI!).
        assert!(!is_foveated_eligible(1, 3840, 2160, 3840, 2160, 1920, 1080, 1, None, tx, ty, 16));
        // Bound DSV larger than SRI -> NOT eligible (D3D12 validation guard!).
        assert!(!is_foveated_eligible(1, 1920, 1080, 2560, 1440, 1920, 1080, 1, None, tx, ty, 16));
        // MSAA target -> NOT eligible.
        assert!(!is_foveated_eligible(1, 1920, 1080, 1920, 1080, 1920, 1080, 4, None, tx, ty, 16));
        // Sub-viewport draw (e.g. 256x256 corner) -> NOT eligible.
        assert!(!is_foveated_eligible(1, 1920, 1080, 1920, 1080, 1920, 1080, 1, Some((256.0, 256.0)), tx, ty, 16));
    }

    #[test]
    fn velocity_vrs_hysteresis_fast_escalate_slow_decay() {
        let mut t = VelocityTracker::new();
        assert_eq!(t.tier, MotionTier::Still);

        // Staying still never changes tier; NaN/Inf/negative inputs are safely sanitized.
        for &(ang, lin) in &[(0.0, 0.0), (0.004, 0.05), (-1.0, -5.0), (f32::NAN, f32::INFINITY)] {
            assert_eq!(t.update(ang, lin), None);
            assert_eq!(t.tier, MotionTier::Still);
        }

        // Fast escalate Still -> Moving on moderate turn.
        assert_eq!(t.update(ANGULAR_TIER1_ENTER, 0.0), Some(MotionTier::Moving));
        assert_eq!(t.tier, MotionTier::Moving);

        // Hovering inside the Schmitt-trigger deadband sustains Moving without flicker.
        for _ in 0..30 {
            assert_eq!(t.update(ANGULAR_TIER1_EXIT + 0.001, 0.0), None);
            assert_eq!(t.tier, MotionTier::Moving);
        }

        // Fast escalate Moving -> FastPan on high linear driving speed.
        assert_eq!(t.update(0.0, LINEAR_TIER2_ENTER + 0.05), Some(MotionTier::FastPan));
        assert_eq!(t.tier, MotionTier::FastPan);

        // Brief calm pause shorter than HOLD_FRAMES_STEP_DOWN does not step down.
        for _ in 0..(HOLD_FRAMES_STEP_DOWN - 1) {
            assert_eq!(t.update(0.0, 0.0), None);
            assert_eq!(t.tier, MotionTier::FastPan);
        }
        // Renewed motion resets calm hold counter.
        assert_eq!(t.update(ANGULAR_TIER2_EXIT + 0.002, 0.0), None);
        assert_eq!(t.tier, MotionTier::FastPan);

        // Full stop: holds HOLD_FRAMES_STEP_DOWN frames before FastPan -> Moving.
        for _ in 0..(HOLD_FRAMES_STEP_DOWN - 1) {
            assert_eq!(t.update(0.0, 0.0), None);
            assert_eq!(t.tier, MotionTier::FastPan);
        }
        assert_eq!(t.update(0.0, 0.0), Some(MotionTier::Moving));
        assert_eq!(t.tier, MotionTier::Moving);

        // Continues calm: holds another HOLD_FRAMES_STEP_DOWN frames before Moving -> Still.
        for _ in 0..(HOLD_FRAMES_STEP_DOWN - 1) {
            assert_eq!(t.update(0.0, 0.0), None);
            assert_eq!(t.tier, MotionTier::Moving);
        }
        assert_eq!(t.update(0.0, 0.0), Some(MotionTier::Still));
        assert_eq!(t.tier, MotionTier::Still);

        // Direct jump Still -> FastPan on sudden whip pan.
        assert_eq!(t.update(ANGULAR_TIER2_ENTER + 0.02, 0.0), Some(MotionTier::FastPan));
    }

    #[test]
    fn velocity_vrs_tier2_additional_rates_gating() {
        for mode in [Mode::Foveated, Mode::FoveatedAggressive] {
            for &(w, h, tile) in &[(1920, 1080, 16), (2560, 1440, 16), (3840, 2160, 8)] {
                let (tx0, ty0, t0) = build_foveated_tiles_for_tier(mode, MotionTier::Still, w, h, tile, true);
                let (tx1, ty1, t1) = build_foveated_tiles_for_tier(mode, MotionTier::Moving, w, h, tile, true);
                let (tx2_no, ty2_no, t2_no) =
                    build_foveated_tiles_for_tier(mode, MotionTier::FastPan, w, h, tile, false);
                let (tx2_yes, ty2_yes, t2_yes) =
                    build_foveated_tiles_for_tier(mode, MotionTier::FastPan, w, h, tile, true);

                assert_eq!((tx0, ty0), (tx1, ty1));
                assert_eq!((tx0, ty0), (tx2_no, ty2_no));
                assert_eq!((tx0, ty0), (tx2_yes, ty2_yes));

                // Center pixel tile stays strictly 1x1 across all tiers.
                let center = (ty0 / 2) as usize * tx0 as usize + (tx0 / 2) as usize;
                assert_eq!(t0[center], RATE_1X1);
                assert_eq!(t1[center], RATE_1X1);
                assert_eq!(t2_no[center], RATE_1X1);
                assert_eq!(t2_yes[center], RATE_1X1);

                // Tier 0, Tier 1, and Tier 2 (additional_rates=false) MUST NEVER emit 2x4/4x2/4x4.
                for grid in [&t0, &t1, &t2_no] {
                    for &b in grid {
                        assert!(
                            matches!(b, RATE_1X1 | RATE_1X2 | RATE_2X1 | RATE_2X2),
                            "unexpected additional rate {b:#x} without gating"
                        );
                    }
                }

                // Tier 2 with additional_rates=true uses only valid D3D12 rates including 2x4 (0x6) & 4x2 (0x9).
                let mut saw_2x4 = false;
                let mut saw_4x2 = false;
                for &b in &t2_yes {
                    assert!(
                        matches!(b, RATE_1X1 | RATE_1X2 | RATE_2X1 | RATE_2X2 | RATE_2X4 | RATE_4X2),
                        "invalid shading rate byte {b:#x}"
                    );
                    if b == RATE_2X4 {
                        saw_2x4 = true;
                    }
                    if b == RATE_4X2 {
                        saw_4x2 = true;
                    }
                }
                assert!(saw_2x4, "FastPan with additional_rates=true must emit RATE_2X4 (0x6)");
                assert!(saw_4x2, "FastPan with additional_rates=true must emit RATE_4X2 (0x9)");

                // Verify directional extreme periphery placement:
                // Far left/right midline -> RATE_2X4 (0x6); far top/bottom midline -> RATE_4X2 (0x9).
                let mid_y = (ty0 / 2) as usize;
                let mid_x = (tx0 / 2) as usize;
                assert_eq!(t2_yes[mid_y * tx0 as usize], RATE_2X4);
                assert_eq!(t2_yes[mid_y * tx0 as usize + (tx0 - 1) as usize], RATE_2X4);
                assert_eq!(t2_yes[mid_x], RATE_4X2);
                assert_eq!(t2_yes[(ty0 - 1) as usize * tx0 as usize + mid_x], RATE_4X2);

                // Strict monotonic shrinkage of 1x1 focus region as motion tier increases.
                let c0 = t0.iter().filter(|&&r| r == RATE_1X1).count();
                let c1 = t1.iter().filter(|&&r| r == RATE_1X1).count();
                let c2 = t2_no.iter().filter(|&&r| r == RATE_1X1).count();
                assert!(c0 > c1 && c1 > c2, "expected 1x1 tiles Still({c0}) > Moving({c1}) > FastPan({c2})");
            }
        }
    }

    #[test]
    fn velocity_vrs_sri_epoch_stability() {
        // Reset to Still deterministically via calm frames.
        for _ in 0..(HOLD_FRAMES_STEP_DOWN as usize * 3) {
            update_camera_motion(0.0, 0.0);
        }
        assert_eq!(active_tier(), MotionTier::Still);
        let e0 = sri_epoch();
        assert!(e0 >= 1, "sri_epoch must never be 0 (0 is uninitialized sentinel)");

        // Repeated calm frames MUST NOT bump sri_epoch.
        for _ in 0..20 {
            update_camera_motion(0.0, 0.0);
        }
        assert_eq!(sri_epoch(), e0);

        // Escalate Still -> Moving: epoch bumps by exactly 1.
        update_camera_motion(ANGULAR_TIER1_ENTER + 0.005, 0.0);
        assert_eq!(active_tier(), MotionTier::Moving);
        let e1 = sri_epoch();
        assert_eq!(e1, e0 + 1);

        // Sustained Moving frames MUST NOT bump sri_epoch.
        for _ in 0..20 {
            update_camera_motion(ANGULAR_TIER1_ENTER, 0.0);
        }
        assert_eq!(sri_epoch(), e1);

        // Escalate Moving -> FastPan: epoch bumps by exactly 1.
        update_camera_motion(ANGULAR_TIER2_ENTER + 0.01, 0.0);
        assert_eq!(active_tier(), MotionTier::FastPan);
        let e2 = sri_epoch();
        assert_eq!(e2, e1 + 1);

        // Calm decay FastPan -> Moving -> Still bumps epoch exactly twice total.
        for _ in 0..(HOLD_FRAMES_STEP_DOWN as usize - 1) {
            update_camera_motion(0.0, 0.0);
            assert_eq!(sri_epoch(), e2);
        }
        update_camera_motion(0.0, 0.0);
        assert_eq!(active_tier(), MotionTier::Moving);
        let e3 = sri_epoch();
        assert_eq!(e3, e2 + 1);

        for _ in 0..(HOLD_FRAMES_STEP_DOWN as usize - 1) {
            update_camera_motion(0.0, 0.0);
            assert_eq!(sri_epoch(), e3);
        }
        update_camera_motion(0.0, 0.0);
        assert_eq!(active_tier(), MotionTier::Still);
        let e4 = sri_epoch();
        assert_eq!(e4, e3 + 1);

        // Settled back at Still: epoch stays completely stable.
        for _ in 0..20 {
            update_camera_motion(0.0, 0.0);
        }
        assert_eq!(sri_epoch(), e4);
    }
}
