//! `pascal-gi`: PascalForge (GTX 1050 Ti / GP107) Zero-DXR Global Illumination.
//!
//! Combines three lightweight, pure-FP32 components that require zero hardware
//! ray tracing and zero BLAS/TLAS memory:
//! - [`RadianceCascadesConfig`]: 4-cascade 2.5D Screen-Space Radiance Cascades
//!   with temporal hysteresis and indoor bloom-prevention energy clamp.
//! - [`IrradianceClipmap`]: 32x16x32 toroidal world-space Spherical Harmonics L1
//!   probe volume updated 1/8-slice per frame with trilinear SH evaluation.
//! - [`ZeroDxrLightingBridge`]: Coordinates both GI layers alongside RAGE native
//!   CSM shadows and half-res SSR fallback flags.

pub mod cascades;
pub mod clipmap;
pub mod fallback;

pub use cascades::{
    CASCADE_COUNT, CASCADE_TEXEL_BYTES, CascadeLevelConfig, RadianceCascadesConfig,
};
pub use clipmap::{
    CLIPMAP_GRID_X, CLIPMAP_GRID_Y, CLIPMAP_GRID_Z, CLIPMAP_PROBE_COUNT, CLIPMAP_UPDATE_SLICES,
    IrradianceClipmap, ShL1Rgb, SliceUpdateBatch,
};
pub use fallback::{LightingFramePlan, RageLightingFallbackFlags, ZeroDxrLightingBridge};

/// Relative path to the SM 6.0 pure-FP32 Radiance Cascades compute shader.
pub const RADIANCE_CASCADES_SHADER_PATH: &str = "shaders/pascal/radiance_cascades.hlsl";
/// Relative path to the SM 6.0 pure-FP32 SH L1 Clipmap update compute shader.
pub const SH_CLIPMAP_UPDATE_SHADER_PATH: &str = "shaders/pascal/sh_clipmap_update.hlsl";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radiance_cascades_default_validates_and_fits_vram_budget() {
        let cfg = RadianceCascadesConfig::pascal_1050ti_default(480, 270);
        assert!(cfg.validate().is_ok());
        assert!(cfg.fp32_only);
        assert_eq!(cfg.cascades.len(), 4);

        // Verify contiguous non-overlapping intervals & strictly increasing probe spacing
        for i in 1..CASCADE_COUNT {
            assert!(cfg.cascades[i].probe_spacing_px > cfg.cascades[i - 1].probe_spacing_px);
            assert!(
                (cfg.cascades[i].interval_start_px - cfg.cascades[i - 1].interval_end_px()).abs()
                    < 1e-4
            );
        }

        // Half-res 480x270 4-cascade R11G11B10F must stay well under 8 MiB
        assert!(cfg.estimate_vram_bytes() < 8 * 1024 * 1024);
    }

    #[test]
    fn indoor_energy_clamp_preserves_chromaticity_and_caps_luminance() {
        let cfg = RadianceCascadesConfig::pascal_1050ti_default(480, 270);
        let bright_indoor = [20.0, 10.0, 4.0];
        let clamped = cfg.clamp_radiance_energy(bright_indoor, true);

        let lum = 0.2126 * clamped[0] + 0.7152 * clamped[1] + 0.0722 * clamped[2];
        assert!((lum - cfg.indoor_max_luminance).abs() < 1e-3);
        // Chromaticity ratio R:G (2:1) is preserved
        assert!((clamped[0] / clamped[1] - 2.0).abs() < 1e-4);

        // Outdoor clamp allows higher luminance than indoor clamp
        let outdoor = cfg.clamp_radiance_energy(bright_indoor, false);
        let lum_out = 0.2126 * outdoor[0] + 0.7152 * outdoor[1] + 0.0722 * outdoor[2];
        assert!(lum_out > lum);
    }

    #[test]
    fn temporal_hysteresis_resets_on_disocclusion() {
        let cfg = RadianceCascadesConfig::pascal_1050ti_default(480, 270);
        let hist = [0.0, 0.0, 0.0];
        let cur = [1.0, 1.0, 1.0];

        // Stable pixel uses 90% history -> 0.1
        let stable = cfg.blend_temporal(hist, cur, 0.0);
        assert!((stable[0] - 0.1).abs() < 1e-5);

        // Fully disoccluded pixel resets immediately to current -> 1.0
        let reset = cfg.blend_temporal(hist, cur, 1.0);
        assert!((reset[0] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn sh_l1_ambient_and_directional_evaluation() {
        assert_eq!(core::mem::size_of::<ShL1Rgb>(), 48);

        // Uniform ambient radiance evaluates back to itself for any normal
        let amb = ShL1Rgb::from_ambient([0.5, 0.25, 0.75]);
        let eval_up = amb.evaluate_irradiance([0.0, 1.0, 0.0]);
        let eval_side = amb.evaluate_irradiance([1.0, 0.0, 0.0]);
        assert!((eval_up[0] - 0.5).abs() < 1e-4);
        assert!((eval_up[1] - 0.25).abs() < 1e-4);
        assert!((eval_up[2] - 0.75).abs() < 1e-4);
        assert!((eval_side[0] - 0.5).abs() < 1e-4);

        // Directional light from +Y gives stronger irradiance on +Y normal than -Y normal
        let sun = ShL1Rgb::from_directional_light([0.0, 1.0, 0.0], [1.0, 0.9, 0.8]);
        let top = sun.evaluate_irradiance([0.0, 1.0, 0.0]);
        let bottom = sun.evaluate_irradiance([0.0, -1.0, 0.0]);
        assert!(top[0] > bottom[0]);
        assert!(bottom[0] >= 0.0);
    }

    #[test]
    fn clipmap_toroidal_recenter_amortized_slices_and_trilinear_sample() {
        let mut clipmap = IrradianceClipmap::new(2.0);
        assert_eq!(clipmap.vram_footprint_bytes(), 32 * 16 * 32 * 48);

        // Fill with constant ambient and verify trilinear evaluation inside bounds
        clipmap.fill(ShL1Rgb::from_ambient([0.4, 0.6, 0.8]));
        let sample = clipmap.sample_trilinear([10.5, 5.25, 11.75], [0.0, 1.0, 0.0]);
        assert!((sample[0] - 0.4).abs() < 1e-4);
        assert!((sample[1] - 0.6).abs() < 1e-4);
        assert!((sample[2] - 0.8).abs() < 1e-4);

        // Amortized 1/8-slice scheduler covers all 32 Z-layers in 8 frames
        let mut total_z = 0u32;
        for expected_slice in 0..CLIPMAP_UPDATE_SLICES {
            let batch = clipmap.next_amortized_slice();
            assert_eq!(batch.slice_index, expected_slice);
            assert_eq!(batch.z_count, 4);
            assert_eq!(batch.probe_count, 2048);
            total_z += batch.z_count;
        }
        assert_eq!(total_z, CLIPMAP_GRID_Z as u32);
        // Wraps back to slice 0 on frame 8
        assert_eq!(clipmap.next_amortized_slice().slice_index, 0);

        // Recenter by +1 cell along X: old interior remains warm, new boundary clears to zero
        clipmap.recenter([32.0, 16.0, 32.0]); // origin = [0, 0, 0]
        clipmap.fill(ShL1Rgb::from_ambient([1.0, 1.0, 1.0]));
        let delta = clipmap.recenter([34.0, 16.0, 32.0]); // origin = [1, 0, 0]
        assert_eq!(delta, [1, 0, 0]);
        // Interior cell [10, 5, 10] stays warm
        assert!(clipmap.get_probe([10, 5, 10]).r[0] > 0.0);
        // Newly exposed X slice at cell x = 32 was cleared to ZERO
        assert_eq!(clipmap.get_probe([32, 5, 10]), ShL1Rgb::ZERO);
    }

    #[test]
    fn zero_dxr_bridge_coordinates_cascades_clipmap_and_rage_flags() {
        let mut bridge = ZeroDxrLightingBridge::pascal_1050ti(480, 270);
        assert!(bridge.rage_flags.is_fully_zero_dxr());
        assert!(bridge.rage_flags.use_rage_csm);
        assert!(bridge.rage_flags.use_rage_ssr);
        assert!(bridge.total_vram_bytes() < 10 * 1024 * 1024);

        let plan = bridge.prepare_frame(0, [32.0, 16.0, 32.0], true);
        assert!(plan.run_radiance_cascades);
        assert_eq!(plan.clipmap_slice.slice_index, 0);
        assert!((plan.active_luminance_clamp - bridge.cascades.indoor_max_luminance).abs() < 1e-6);

        // Fill clipmap and verify smooth fallback when screen-space confidence = 0
        bridge.clipmap.fill(ShL1Rgb::from_ambient([0.3, 0.4, 0.5]));
        let gi_miss = bridge.evaluate_combined_gi(
            [0.0, 0.0, 0.0],
            0.0,
            [32.0, 16.0, 32.0],
            [0.0, 1.0, 0.0],
            false,
        );
        assert!((gi_miss[0] - 0.3).abs() < 1e-4);
        assert!((gi_miss[1] - 0.4).abs() < 1e-4);
        assert!((gi_miss[2] - 0.5).abs() < 1e-4);
    }
}
