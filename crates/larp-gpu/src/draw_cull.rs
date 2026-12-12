//! Safe micro-geometry draw culling (`LARP_MICRO_DRAW_CULL`) and Two-Phase Hi-Z
//! occlusion culling integration for `larp-gpu`.
//!
//! Filters out degenerate zero-primitive draws and tiny opaque micro-clutter
//! draws (e.g. distant debris, tiny bolts/pebbles with `1..=threshold` indices)
//! while strictly preserving fullscreen passes, UI/HUD quads, post-FX,
//! transparent/glass passes, instanced draws, and large geometry.
//!
//! Configuration (`LARP_MICRO_DRAW_CULL`):
//! - Unset / `"auto"`:
//!   - Default ON under `Console::Pascal4Gb` (`18` indices).
//!   - Default ON under `Console::UltraLight` (`12` indices).
//!   - Default OFF on other profiles.
//! - `"0"` / `"off"` / `"false"` / `"no"`: disabled (only degenerate 0-index /
//!   0-instance draws are skipped).
//! - `"on"` / `"true"` / `"yes"`: enabled using the profile's default threshold
//!   (or `12` indices on profiles that default off).
//! - Integer `1..=60`: custom maximum index-count threshold.
//! - Malformed, negative, or out-of-range values safely fall back to the
//!   profile default.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

pub use pascal_mesh::{
    CullDecision, CullPassResult, CullPhase, FrustumPlanes, HiZPyramid, MESHLET_FLAG_DOUBLE_SIDED,
    MeshletBounds, MeshletCuller,
};

/// Environment variable controlling micro-geometry draw culling.
pub const ENV_VAR: &str = "LARP_MICRO_DRAW_CULL";

/// Default micro-draw index threshold under `Console::Pascal4Gb` (6 triangles).
pub const PASCAL_DEFAULT_THRESHOLD: u32 = 18;

/// Default micro-draw index threshold under `Console::UltraLight` (4 triangles).
pub const ULTRA_LIGHT_DEFAULT_THRESHOLD: u32 = 12;

/// Minimum allowed custom threshold via `LARP_MICRO_DRAW_CULL`.
pub const MIN_CUSTOM_THRESHOLD: u32 = 1;

/// Maximum allowed custom threshold via `LARP_MICRO_DRAW_CULL`.
pub const MAX_CUSTOM_THRESHOLD: u32 = 60;

static CULLED_TOTAL: AtomicU64 = AtomicU64::new(0);

/// Resolved micro-geometry draw culling configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MicroDrawCullConfig {
    /// Maximum index count (`1..=60`) eligible for opaque micro-clutter culling,
    /// or `0` when micro-draw culling is disabled.
    pub max_index_threshold: u32,
}

impl MicroDrawCullConfig {
    /// Creates a disabled configuration (only degenerate draws are skipped).
    #[inline]
    pub const fn disabled() -> Self {
        Self {
            max_index_threshold: 0,
        }
    }

    /// Creates an enabled configuration with the given index-count threshold.
    #[inline]
    pub const fn enabled(max_index_threshold: u32) -> Self {
        Self {
            max_index_threshold,
        }
    }

    /// Returns `true` when micro-geometry draw culling is enabled.
    #[inline]
    pub const fn is_enabled(self) -> bool {
        self.max_index_threshold > 0
    }

    /// Returns the active index-count threshold (`0` when disabled).
    #[inline]
    pub const fn threshold(self) -> u32 {
        self.max_index_threshold
    }
}

/// Pure helper resolving [`MicroDrawCullConfig`] from an optional
/// `LARP_MICRO_DRAW_CULL` value and active console profile flags.
pub fn parse_config(
    raw: Option<&str>,
    is_pascal_4gb: bool,
    is_ultra_light: bool,
) -> MicroDrawCullConfig {
    let default_cfg = if is_pascal_4gb {
        MicroDrawCullConfig::enabled(PASCAL_DEFAULT_THRESHOLD)
    } else if is_ultra_light {
        MicroDrawCullConfig::enabled(ULTRA_LIGHT_DEFAULT_THRESHOLD)
    } else {
        MicroDrawCullConfig::disabled()
    };

    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return default_cfg;
    };

    match s.to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => MicroDrawCullConfig::disabled(),
        "auto" => default_cfg,
        "on" | "true" | "yes" => {
            if default_cfg.is_enabled() {
                default_cfg
            } else {
                MicroDrawCullConfig::enabled(ULTRA_LIGHT_DEFAULT_THRESHOLD)
            }
        }
        _ => match s.parse::<u32>() {
            Ok(n) if (MIN_CUSTOM_THRESHOLD..=MAX_CUSTOM_THRESHOLD).contains(&n) => {
                MicroDrawCullConfig::enabled(n)
            }
            _ => default_cfg,
        },
    }
}

/// Returns the process-wide cached [`MicroDrawCullConfig`] parsed from
/// `LARP_MICRO_DRAW_CULL` and the active console profile.
#[inline]
pub fn config() -> MicroDrawCullConfig {
    static CONFIG: OnceLock<MicroDrawCullConfig> = OnceLock::new();
    *CONFIG.get_or_init(|| {
        let raw = std::env::var(ENV_VAR).ok();
        let pascal = crate::console::is_pascal_4gb();
        let ultra = crate::console::is_ultra_light();
        let cfg = parse_config(raw.as_deref(), pascal, ultra);
        if cfg.is_enabled() {
            tracing::info!(
                max_index_threshold = cfg.max_index_threshold,
                pascal_4gb = pascal,
                ultra_light = ultra,
                "draw_cull: micro-geometry draw culling enabled (LARP_MICRO_DRAW_CULL)"
            );
        }
        cfg
    })
}

/// Pure culling predicate evaluated against an explicit [`MicroDrawCullConfig`]
/// without mutating global telemetry counters.
#[inline]
pub const fn should_cull_with_config(
    cfg: MicroDrawCullConfig,
    index_count: u32,
    instance_count: u32,
    is_depth_tested_geometry: bool,
    is_transparent_or_ui: bool,
) -> bool {
    // ALWAYS skip degenerate draws that emit zero primitives.
    if index_count == 0 || instance_count == 0 {
        return true;
    }

    // NEVER cull fullscreen passes, UI/HUD, post-FX, or transparent/glass passes.
    if !is_depth_tested_geometry || is_transparent_or_ui {
        return false;
    }

    // NEVER cull instanced draws or geometry larger than the configured threshold.
    if instance_count > 1 || !cfg.is_enabled() || index_count > cfg.max_index_threshold {
        return false;
    }

    true
}

/// Decides whether a draw call should be culled/skipped:
/// - ALWAYS returns `true` for degenerate draws (`index_count == 0 || instance_count == 0`).
/// - NEVER culls fullscreen passes, UI/HUD, post-FX, or transparent/glass passes
///   (`!is_depth_tested_geometry || is_transparent_or_ui` -> `false` for non-degenerate draws).
/// - NEVER culls instanced draws (`instance_count > 1`) or draws above the active
///   index-count threshold (`index_count > threshold`).
/// - Culls tiny opaque micro-clutter draws (`1..=threshold`, `instance_count == 1`,
///   `is_depth_tested_geometry && !is_transparent_or_ui`) and increments [`culled_total`].
#[inline]
pub fn should_cull_micro_draw(
    index_count: u32,
    instance_count: u32,
    is_depth_tested_geometry: bool,
    is_transparent_or_ui: bool,
) -> bool {
    let cull = should_cull_with_config(
        config(),
        index_count,
        instance_count,
        is_depth_tested_geometry,
        is_transparent_or_ui,
    );
    if cull {
        CULLED_TOTAL.fetch_add(1, Ordering::Relaxed);
    }
    cull
}

/// Total draws culled/skipped by [`should_cull_micro_draw`] since process start.
#[inline]
pub fn culled_total() -> u64 {
    CULLED_TOTAL.load(Ordering::Relaxed)
}

/// Thin convenience wrapper over [`MeshletCuller`], [`FrustumPlanes`], and
/// [`HiZPyramid`] for Two-Phase Hi-Z occlusion culling integration.
#[derive(Debug, Clone)]
pub struct TwoPhaseHiZCuller {
    culler: MeshletCuller,
    prev_hiz: Option<HiZPyramid>,
}

impl Default for TwoPhaseHiZCuller {
    fn default() -> Self {
        Self::new()
    }
}

impl TwoPhaseHiZCuller {
    /// Creates a new two-phase Hi-Z culler configured with [`MeshletCuller::pascal_default`].
    pub fn new() -> Self {
        Self {
            culler: MeshletCuller::pascal_default(),
            prev_hiz: None,
        }
    }

    /// Creates a two-phase Hi-Z culler wrapping a custom [`MeshletCuller`].
    pub fn with_culler(culler: MeshletCuller) -> Self {
        Self {
            culler,
            prev_hiz: None,
        }
    }

    /// Returns a shared reference to the underlying [`MeshletCuller`].
    #[inline]
    pub fn culler(&self) -> &MeshletCuller {
        &self.culler
    }

    /// Returns a mutable reference to the underlying [`MeshletCuller`].
    #[inline]
    pub fn culler_mut(&mut self) -> &mut MeshletCuller {
        &mut self.culler
    }

    /// Returns the previous frame's [`HiZPyramid`], if available.
    #[inline]
    pub fn prev_hiz(&self) -> Option<&HiZPyramid> {
        self.prev_hiz.as_ref()
    }

    /// Phase 1: culls `meshlets` against the frustum extracted from `view_proj`,
    /// backface normal cones, and the previous frame's Hi-Z pyramid (if committed).
    pub fn phase1(
        &self,
        meshlets: &[MeshletBounds],
        view_proj: [[f32; 4]; 4],
        camera_pos: [f32; 3],
    ) -> CullPassResult {
        let frustum = FrustumPlanes::from_view_proj(view_proj);
        self.culler
            .cull_phase1(meshlets, &frustum, view_proj, camera_pos, self.prev_hiz.as_ref())
    }

    /// Phase 2: re-tests Phase-1 Hi-Z-occluded `candidates` against `current_hiz`
    /// to recover newly disoccluded geometry in the same frame, then commits
    /// `current_hiz` as next frame's previous Hi-Z pyramid.
    pub fn phase2_and_commit(
        &mut self,
        meshlets: &[MeshletBounds],
        candidates: &[u32],
        view_proj: [[f32; 4]; 4],
        camera_pos: [f32; 3],
        current_hiz: HiZPyramid,
    ) -> CullPassResult {
        let frustum = FrustumPlanes::from_view_proj(view_proj);
        let result = self.culler.cull_phase2(
            meshlets,
            candidates,
            &frustum,
            view_proj,
            camera_pos,
            &current_hiz,
        );
        self.prev_hiz = Some(current_hiz);
        result
    }

    /// Stores `current_hiz` for next frame's Phase 1 without running Phase 2.
    pub fn commit_hiz(&mut self, current_hiz: HiZPyramid) {
        self.prev_hiz = Some(current_hiz);
    }

    /// Drops the previous frame's Hi-Z pyramid (e.g. on camera cut or resize).
    pub fn reset_history(&mut self) {
        self.prev_hiz = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_reversed_z_proj(fov_y_rad: f32, aspect: f32, near: f32, far: f32) -> [[f32; 4]; 4] {
        let f = 1.0 / (fov_y_rad * 0.5).tan();
        let a = -near / (far - near);
        let b = (far * near) / (far - near);
        [
            [f / aspect, 0.0, 0.0, 0.0],
            [0.0, f, 0.0, 0.0],
            [0.0, 0.0, a, b],
            [0.0, 0.0, 1.0, 0.0],
        ]
    }

    #[test]
    fn parse_config_profile_defaults_and_opt_out() {
        // Pascal 4GB defaults to 18 indices.
        assert_eq!(
            parse_config(None, true, false),
            MicroDrawCullConfig::enabled(PASCAL_DEFAULT_THRESHOLD)
        );
        // Pascal 4GB takes precedence if both flags are true.
        assert_eq!(
            parse_config(None, true, true),
            MicroDrawCullConfig::enabled(PASCAL_DEFAULT_THRESHOLD)
        );
        // Ultra-Light defaults to 12 indices.
        assert_eq!(
            parse_config(None, false, true),
            MicroDrawCullConfig::enabled(ULTRA_LIGHT_DEFAULT_THRESHOLD)
        );
        // Other profiles default OFF.
        assert_eq!(
            parse_config(None, false, false),
            MicroDrawCullConfig::disabled()
        );

        // Explicit opt-out values disable culling even on Pascal 4GB / Ultra-Light.
        for off in ["0", "off", "OFF", "false", "False", "no", " NO ", " 0 "] {
            assert_eq!(
                parse_config(Some(off), true, false),
                MicroDrawCullConfig::disabled(),
                "expected disabled for {off:?}"
            );
            assert_eq!(
                parse_config(Some(off), false, true),
                MicroDrawCullConfig::disabled(),
                "expected disabled for {off:?}"
            );
        }

        // Explicit "auto" / "on" / "true" / "yes".
        assert_eq!(
            parse_config(Some("auto"), true, false),
            MicroDrawCullConfig::enabled(PASCAL_DEFAULT_THRESHOLD)
        );
        assert_eq!(
            parse_config(Some("on"), false, false),
            MicroDrawCullConfig::enabled(ULTRA_LIGHT_DEFAULT_THRESHOLD)
        );
        assert_eq!(
            parse_config(Some("true"), true, false),
            MicroDrawCullConfig::enabled(PASCAL_DEFAULT_THRESHOLD)
        );
    }

    #[test]
    fn parse_config_custom_thresholds_and_malformed_env_fallback() {
        // Valid custom range 1..=60.
        assert_eq!(
            parse_config(Some("1"), false, false),
            MicroDrawCullConfig::enabled(1)
        );
        assert_eq!(
            parse_config(Some("24"), false, true),
            MicroDrawCullConfig::enabled(24)
        );
        assert_eq!(
            parse_config(Some(" 60 "), true, false),
            MicroDrawCullConfig::enabled(60)
        );

        // Malformed, negative, empty, or out-of-range values safely fall back to profile default.
        let bad_values = [
            "",
            "   ",
            "-1",
            "-18",
            "61",
            "999999",
            "12.5",
            "NaN",
            "inf",
            "garbage",
            "0x12",
        ];
        for bad in bad_values {
            assert_eq!(
                parse_config(Some(bad), true, false),
                MicroDrawCullConfig::enabled(PASCAL_DEFAULT_THRESHOLD),
                "pascal default fallback failed for {bad:?}"
            );
            assert_eq!(
                parse_config(Some(bad), false, true),
                MicroDrawCullConfig::enabled(ULTRA_LIGHT_DEFAULT_THRESHOLD),
                "ultra-light default fallback failed for {bad:?}"
            );
            assert_eq!(
                parse_config(Some(bad), false, false),
                MicroDrawCullConfig::disabled(),
                "non-default profile fallback failed for {bad:?}"
            );
        }
    }

    #[test]
    fn normal_opaque_micro_geometry_culling_and_large_geometry_safety() {
        let cfg = MicroDrawCullConfig::enabled(18);

        // Tiny opaque depth-tested single-instance draws within 1..=18 are culled.
        assert!(should_cull_with_config(cfg, 1, 1, true, false));
        assert!(should_cull_with_config(cfg, 3, 1, true, false));
        assert!(should_cull_with_config(cfg, 12, 1, true, false));
        assert!(should_cull_with_config(cfg, 18, 1, true, false));

        // Geometry larger than threshold is NEVER culled.
        assert!(!should_cull_with_config(cfg, 19, 1, true, false));
        assert!(!should_cull_with_config(cfg, 300, 1, true, false));
        assert!(!should_cull_with_config(cfg, 100_000, 1, true, false));

        // When disabled, non-degenerate micro-geometry is NEVER culled.
        let off = MicroDrawCullConfig::disabled();
        assert!(!should_cull_with_config(off, 3, 1, true, false));
        assert!(!should_cull_with_config(off, 12, 1, true, false));
    }

    #[test]
    fn fullscreen_triangle_and_postfx_passes_are_never_culled() {
        let cfg = MicroDrawCullConfig::enabled(60);

        // Fullscreen triangle (3 indices, non-depth-tested) must NEVER be culled.
        assert!(!should_cull_with_config(cfg, 3, 1, false, false));
        // Fullscreen quad (4 or 6 indices, non-depth-tested) must NEVER be culled.
        assert!(!should_cull_with_config(cfg, 4, 1, false, false));
        assert!(!should_cull_with_config(cfg, 6, 1, false, false));
        // Post-FX strip (non-depth-tested, transparent flag) must NEVER be culled.
        assert!(!should_cull_with_config(cfg, 3, 1, false, true));
    }

    #[test]
    fn ui_quad_and_transparent_glass_are_never_culled() {
        let cfg = MicroDrawCullConfig::enabled(60);

        // UI/HUD quad (6 indices) with either non-depth or UI flag must NEVER be culled.
        assert!(!should_cull_with_config(cfg, 6, 1, false, true));
        assert!(!should_cull_with_config(cfg, 6, 1, true, true));

        // Transparent/glass depth-tested geometry (e.g. window pane with 6 or 12 indices)
        // must NEVER be culled.
        assert!(!should_cull_with_config(cfg, 6, 1, true, true));
        assert!(!should_cull_with_config(cfg, 12, 1, true, true));
    }

    #[test]
    fn instanced_draws_are_never_culled() {
        let cfg = MicroDrawCullConfig::enabled(60);

        // Even tiny 3- or 6-index meshes drawn with multiple instances (foliage/grass/particles)
        // must NEVER be culled.
        assert!(!should_cull_with_config(cfg, 3, 2, true, false));
        assert!(!should_cull_with_config(cfg, 6, 256, true, false));
        assert!(!should_cull_with_config(cfg, 12, 10_000, true, false));
    }

    #[test]
    fn degenerate_zero_index_and_zero_instance_draws_are_always_skipped() {
        for cfg in [
            MicroDrawCullConfig::disabled(),
            MicroDrawCullConfig::enabled(12),
            MicroDrawCullConfig::enabled(18),
        ] {
            for depth in [false, true] {
                for trans_or_ui in [false, true] {
                    assert!(
                        should_cull_with_config(cfg, 0, 1, depth, trans_or_ui),
                        "0 indices must always be skipped"
                    );
                    assert!(
                        should_cull_with_config(cfg, 6, 0, depth, trans_or_ui),
                        "0 instances must always be skipped"
                    );
                    assert!(
                        should_cull_with_config(cfg, 0, 0, depth, trans_or_ui),
                        "0 indices & 0 instances must always be skipped"
                    );
                }
            }
        }
    }

    #[test]
    fn public_entry_point_increments_culled_total_and_preserves_safety() {
        let before = culled_total();

        // Fullscreen triangle (3 indices, non-depth) is never culled.
        assert!(!should_cull_micro_draw(3, 1, false, false));
        // UI quad (6 indices, UI) is never culled.
        assert!(!should_cull_micro_draw(6, 1, true, true));
        // Instanced draw is never culled.
        assert!(!should_cull_micro_draw(6, 8, true, false));
        assert_eq!(culled_total(), before);

        // Degenerate draw is always skipped and increments the counter.
        assert!(should_cull_micro_draw(0, 1, false, true));
        assert_eq!(culled_total(), before + 1);

        // If the active process config is enabled (default UltraLight/Pascal4Gb),
        // a 3-index opaque depth-tested single-instance draw is also culled.
        if config().is_enabled() {
            assert!(should_cull_micro_draw(3, 1, true, false));
            assert_eq!(culled_total(), before + 2);
        }
    }

    #[test]
    fn two_phase_hiz_wrapper_culls_and_recovers_disoccluded_meshlets() {
        let vp = make_reversed_z_proj(core::f32::consts::FRAC_PI_2, 1.0, 0.1, 100.0);
        let cam = [0.0, 0.0, 0.0];
        let meshlets = vec![
            MeshletBounds::sphere_only([0.0, 0.0, 2.0], 0.5),
            MeshletBounds::sphere_only([0.0, 0.0, 20.0], 0.5),
            MeshletBounds::sphere_only([0.0, 0.0, -5.0], 0.5),
        ];

        let mut hiz_culler = TwoPhaseHiZCuller::new();
        hiz_culler.commit_hiz(HiZPyramid::filled(16, 16, 0.02, true));
        assert!(hiz_culler.prev_hiz().is_some());

        let p1 = hiz_culler.phase1(&meshlets, vp, cam);
        assert_eq!(p1.visible_indices, vec![0]);
        assert_eq!(p1.frustum_culled, 1);
        assert_eq!(p1.hiz_culled, 1);
        assert_eq!(p1.phase2_candidates, vec![1]);

        let cur_hiz = HiZPyramid::filled(16, 16, 0.0, true);
        let p2 = hiz_culler.phase2_and_commit(&meshlets, &p1.phase2_candidates, vp, cam, cur_hiz);
        assert_eq!(p2.visible_indices, vec![1]);
        assert_eq!(p2.hiz_culled, 0);

        hiz_culler.reset_history();
        assert!(hiz_culler.prev_hiz().is_none());
    }
}
