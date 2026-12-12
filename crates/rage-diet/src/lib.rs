//! `rage-diet`: Super-Lightweight RAGE 9 Surgery & Multi-Tier GPU Optimizer.
//!
//! Covers GTX 1050 Ti (Pascal 4 GB) as well as RTX 20 / 30 / 40 series GPUs in
//! extreme lightweight ("RAGE Diet" / `ultra-light`) mode.

pub mod passes;
pub mod rage_surgery;
pub mod stagger;
pub mod tiers;

pub use passes::{PassAction, PassPruner, PrunerSummary, RenderPassKind};
pub use rage_surgery::RageSurgeryConfig;
pub use stagger::{FrameSchedule, PhaseMask, STAGGER_PHASES, StaggerScheduler, StaggeredTask};
pub use tiers::{
    FrameGenDefault, GpuCapabilities, GpuTier, RtMode, ShadingRate, TierProfile, UpscalerDefault,
    VENDOR_AMD, VENDOR_INTEL, VENDOR_NVIDIA, VrsMode,
};

/// All-in-one bundle combining hardware tier profile, RAGE 9 pass pruner,
/// 4-frame staggered phase scheduler, and RAGE 9 engine surgery overrides.
#[derive(Debug, Clone)]
pub struct RageDietBundle {
    pub profile: TierProfile,
    pub pruner: PassPruner,
    pub scheduler: StaggerScheduler,
    pub surgery: RageSurgeryConfig,
}

impl RageDietBundle {
    /// Constructs a complete RAGE Diet bundle for the given [`GpuTier`].
    pub fn for_tier(tier: GpuTier) -> Self {
        Self {
            profile: tier.profile(),
            pruner: PassPruner::for_tier(tier),
            scheduler: StaggerScheduler::for_tier(tier),
            surgery: RageSurgeryConfig::for_tier(tier),
        }
    }

    /// Auto-detects the GPU tier from [`GpuCapabilities`] and builds the full bundle.
    pub fn detect(caps: &GpuCapabilities) -> Self {
        Self::for_tier(GpuTier::detect(caps))
    }

    /// Forces Zero-DXR Radiance Cascades even on RTX tiers (for maximum FPS).
    pub fn with_zero_dxr(mut self) -> Self {
        self.profile = self.profile.with_zero_dxr();
        self.pruner = self
            .pruner
            .with_override(RenderPassKind::ChronoRtgi, PassAction::AnalyticalReplace);
        self.surgery.rtgi_max_distance_m = 0.0;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier_detection_maps_pascal_and_rtx_20_30_40() {
        assert_eq!(GpuTier::detect(&GpuCapabilities::gtx_1050_ti()), GpuTier::Pascal4Gb);
        assert_eq!(GpuTier::detect(&GpuCapabilities::rtx_2060()), GpuTier::Rtx20Lite);
        assert_eq!(GpuTier::detect(&GpuCapabilities::rtx_3060_ti()), GpuTier::Rtx30Lite);
        assert_eq!(GpuTier::detect(&GpuCapabilities::rtx_4060()), GpuTier::Rtx40Lite);
    }

    #[test]
    fn low_vram_or_no_dxr_always_falls_back_to_pascal_4gb() {
        let mut rtx_4gb = GpuCapabilities::rtx_3060_ti();
        rtx_4gb.dedicated_vram_mb = 4096;
        assert_eq!(GpuTier::detect(&rtx_4gb), GpuTier::Pascal4Gb);

        let mut gtx_8gb = GpuCapabilities::gtx_1050_ti();
        gtx_8gb.dedicated_vram_mb = 8192;
        gtx_8gb.device_name = "NVIDIA GeForce GTX 1070".to_string();
        assert_eq!(GpuTier::detect(&gtx_8gb), GpuTier::Pascal4Gb);
    }

    #[test]
    fn tier_parsing_supports_cli_aliases() {
        assert_eq!("pascal-4gb".parse::<GpuTier>().unwrap(), GpuTier::Pascal4Gb);
        assert_eq!("1050ti".parse::<GpuTier>().unwrap(), GpuTier::Pascal4Gb);
        assert_eq!("rtx20-lite".parse::<GpuTier>().unwrap(), GpuTier::Rtx20Lite);
        assert_eq!("rtx30-lite".parse::<GpuTier>().unwrap(), GpuTier::Rtx30Lite);
        assert_eq!("ultra-light".parse::<GpuTier>().unwrap(), GpuTier::Rtx30Lite);
        assert_eq!("rtx40-lite".parse::<GpuTier>().unwrap(), GpuTier::Rtx40Lite);
        assert!("unknown-gpu".parse::<GpuTier>().is_err());
    }

    #[test]
    fn tier_profiles_enforce_hardware_invariants() {
        let pascal = GpuTier::Pascal4Gb.profile();
        assert!(!pascal.async_compute, "Pascal must keep Async Compute OFF");
        assert!(!pascal.mesh_shaders, "Pascal has no hardware Mesh Shaders");
        assert!(!pascal.fp16_math_enabled, "Pascal must use pure FP32");
        assert_eq!(pascal.rt_bvh_budget_mb, 0);
        assert!(pascal.vram_ceiling_mb <= 3600);
        assert!(matches!(pascal.rt_mode, RtMode::ZeroDxrRadianceCascades { .. }));
        assert!(matches!(pascal.vrs_mode, VrsMode::SoftwareStencil { .. }));
        assert!(pascal.render_target_headroom_mb() >= 1000);

        for tier in [GpuTier::Rtx20Lite, GpuTier::Rtx30Lite, GpuTier::Rtx40Lite] {
            let p = tier.profile();
            assert!(p.async_compute, "{tier} should keep Async Compute ON");
            assert!(p.mesh_shaders, "{tier} should keep Mesh Shaders ON");
            assert!(p.fp16_math_enabled);
            assert!(matches!(
                p.rt_mode,
                RtMode::QuarterResChronoRtgi {
                    max_distance_m,
                    max_bounces: 1
                } if (max_distance_m - 90.0).abs() < 0.01
            ));
            assert!(matches!(p.vrs_mode, VrsMode::HardwareTier2Extreme { .. }));
            assert!(p.total_pool_budget_mb() < p.vram_ceiling_mb);
        }

        // RTX 40 Lite enables DLSS MFG (3x default).
        assert_eq!(GpuTier::Rtx40Lite.profile().frame_gen.multiplier(), 3);
    }

    #[test]
    fn pass_pruner_strips_heavy_passes_and_replaces_volumetrics() {
        let must_strip = [
            RenderPassKind::HairStrands,
            RenderPassKind::DeepSurfacePom,
            RenderPassKind::TerrainTessellation,
            RenderPassKind::TreeTessellation,
            RenderPassKind::GrassShadows,
            RenderPassKind::WaterCaustics,
            RenderPassKind::RtShadows,
            RenderPassKind::RtReflections,
            RenderPassKind::MotionBlur,
            RenderPassKind::DepthOfField,
            RenderPassKind::LensFlare,
            RenderPassKind::ChromaticAberration,
            RenderPassKind::FilmGrain,
        ];

        for tier in GpuTier::ALL {
            let pruner = PassPruner::for_tier(tier);
            for pass in must_strip {
                assert!(pruner.is_stripped(pass), "{pass:?} must be stripped on {tier}");
                assert!(!pruner.should_execute(pass, 0));
            }
            assert_eq!(
                pruner.action_for(RenderPassKind::VolumetricFog3DFroxel),
                PassAction::AnalyticalReplace
            );
            assert_eq!(
                pruner.action_for(RenderPassKind::VolumetricClouds),
                PassAction::AnalyticalReplace
            );
            assert_eq!(
                pruner.replacement_shader(RenderPassKind::VolumetricFog3DFroxel),
                Some("shaders/pascal/rage_diet_sky_fog.hlsl")
            );
            assert_eq!(
                pruner.replacement_shader(RenderPassKind::ChronoRtgi),
                Some("shaders/pascal/rage_diet_quarter_rtgi_clamp.hlsl")
            );
            assert!(pruner.estimated_gpu_savings_ms() > 15.0);
        }

        // Pascal strips SSR and replaces ChronoRTGI; RTX keeps QuarterRate ChronoRTGI.
        let pascal_pruner = PassPruner::for_tier(GpuTier::Pascal4Gb);
        assert_eq!(
            pascal_pruner.action_for(RenderPassKind::ChronoRtgi),
            PassAction::AnalyticalReplace
        );
        assert!(pascal_pruner.is_stripped(RenderPassKind::ScreenSpaceReflections));

        let rtx30_pruner = PassPruner::for_tier(GpuTier::Rtx30Lite);
        assert_eq!(
            rtx30_pruner.action_for(RenderPassKind::ChronoRtgi),
            PassAction::QuarterRate
        );
        assert_eq!(
            rtx30_pruner.action_for(RenderPassKind::ScreenSpaceReflections),
            PassAction::HalfRate
        );
    }

    #[test]
    fn stagger_scheduler_balances_4_phases_and_cycles_cleanly() {
        for tier in GpuTier::ALL {
            let mut sched = StaggerScheduler::for_tier(tier);
            assert!(
                sched.max_phase_imbalance_ms() <= 0.50,
                "phase imbalance too high on {tier}: {} ms",
                sched.max_phase_imbalance_ms()
            );

            let mut seen_phases = Vec::new();
            for expected_frame in 0..8u64 {
                let frame = sched.advance();
                assert_eq!(frame.frame_index, expected_frame);
                assert_eq!(frame.phase, (expected_frame % 4) as u8);
                assert!(!frame.active_tasks.is_empty());
                seen_phases.push(frame.phase);
            }
            assert_eq!(seen_phases, vec![0, 1, 2, 3, 0, 1, 2, 3]);
        }

        // Verify RTX 20/30 Lite have ultra-flat <= 0.06 ms phase imbalance.
        let rtx30_sched = StaggerScheduler::for_tier(GpuTier::Rtx30Lite);
        assert!(rtx30_sched.max_phase_imbalance_ms() <= 0.06);

        // Verify Pascal skips ShadowCascade3 entirely.
        let pascal_sched = StaggerScheduler::for_tier(GpuTier::Pascal4Gb);
        for f in 0..4 {
            assert!(!pascal_sched.should_run(StaggeredTask::ShadowCascade3, f));
        }
    }

    #[test]
    fn rage_surgery_configs_validate_and_scale_monotonically() {
        let configs: Vec<RageSurgeryConfig> = GpuTier::ALL
            .into_iter()
            .map(RageSurgeryConfig::for_tier)
            .collect();

        for cfg in &configs {
            assert!(cfg.validate().is_ok(), "invalid config for {}", cfg.tier);
            let cvars = cfg.to_rage_cvar_overrides();
            assert!(cvars.len() >= 25);
            assert!(cvars.iter().any(|(k, v)| *k == "rage.volumetric.fog3d" && v == "0"));
            assert!(cvars.iter().any(|(k, v)| *k == "rage.rt.shadows" && v == "0"));
            assert!(cvars.iter().any(|(k, v)| *k == "rage.hair.strands" && v == "0"));
        }

        // Higher tiers monotonically relax culling & density caps while staying lightweight.
        for pair in configs.windows(2) {
            let low = &pair[0];
            let high = &pair[1];
            assert!(low.ped_density < high.ped_density);
            assert!(low.draw_distance_scale < high.draw_distance_scale);
            assert!(low.lod_bias > high.lod_bias);
            assert!(low.small_feature_cull_px > high.small_feature_cull_px);
            assert!(low.imposter_distance_m < high.imposter_distance_m);
        }
    }

    #[test]
    fn bundle_zero_dxr_override_strips_rtgi_bvh_on_rtx() {
        let bundle = RageDietBundle::detect(&GpuCapabilities::rtx_3060_ti()).with_zero_dxr();
        assert_eq!(bundle.profile.tier, GpuTier::Rtx30Lite);
        assert_eq!(bundle.profile.rt_bvh_budget_mb, 0);
        assert!(matches!(
            bundle.profile.rt_mode,
            RtMode::ZeroDxrRadianceCascades { .. }
        ));
        assert_eq!(
            bundle.pruner.action_for(RenderPassKind::ChronoRtgi),
            PassAction::AnalyticalReplace
        );
        assert_eq!(bundle.surgery.rtgi_max_distance_m, 0.0);
    }

    #[test]
    fn pass_pruner_rate_cadence_and_summary_counts_are_exact() {
        let pruner = PassPruner::for_tier(GpuTier::Rtx20Lite);
        let summary = pruner.summary();
        assert_eq!(
            summary.kept
                + summary.half_rate
                + summary.quarter_rate
                + summary.analytical_replaced
                + summary.stripped,
            RenderPassKind::ALL.len()
        );
        assert_eq!(summary.kept, 4);
        assert_eq!(summary.analytical_replaced, 2);
        assert_eq!(summary.stripped, 13);

        // Half-rate SSR runs exactly 2 times in a 4-frame window.
        let ssr_runs = (0..4)
            .filter(|&f| pruner.should_execute(RenderPassKind::ScreenSpaceReflections, f))
            .count();
        assert_eq!(ssr_runs, 2);

        // Quarter-rate ChronoRTGI runs exactly 1 time in a 4-frame window.
        let rtgi_runs = (0..4)
            .filter(|&f| pruner.should_execute(RenderPassKind::ChronoRtgi, f))
            .count();
        assert_eq!(rtgi_runs, 1);
    }

    #[test]
    fn rage_surgery_validation_rejects_out_of_range_values() {
        let mut cfg = RageSurgeryConfig::for_tier(GpuTier::Pascal4Gb);
        cfg.ped_density = 1.5;
        assert!(cfg.validate().is_err());

        let mut cfg = RageSurgeryConfig::for_tier(GpuTier::Rtx30Lite);
        cfg.anisotropy_cap = 6;
        assert!(cfg.validate().is_err());

        let mut cfg = RageSurgeryConfig::for_tier(GpuTier::Rtx40Lite);
        cfg.shadow_cascade_count = 0;
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn generic_non_nvidia_dxr_gpu_classifies_by_capabilities() {
        let rx_7800_xt = GpuCapabilities {
            vendor_id: VENDOR_AMD,
            device_id: 0x747E,
            device_name: "AMD Radeon RX 7800 XT".to_string(),
            dedicated_vram_mb: 16384,
            supports_dxr: true,
            dxr_tier: 11,
            vrs_tier: 2,
            supports_mesh_shaders: true,
            supports_fp16: true,
            supports_dlss: false,
            supports_mfg: false,
            supports_async_compute: true,
        };
        assert_eq!(GpuTier::detect(&rx_7800_xt), GpuTier::Rtx40Lite);
        assert_eq!(ShadingRate::R4x2.pixels_per_invocation(), 8);
        assert_eq!(ShadingRate::R2x2.pixels_per_invocation(), 4);
    }
}
