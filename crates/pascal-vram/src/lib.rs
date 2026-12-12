//! PascalForge 4GB VRAM Management Stack for NVIDIA GTX 1050 Ti (GP107).
//!
//! Provides:
//! - [`budget`]: 4 GB VRAM budget manager with soft (3200 MiB), hard (3450 MiB),
//!   and critical (3650 MiB) thresholds plus hysteresis state machine.
//! - [`pager`]: Frustum-aware virtual mip pager that demotes Mip 0 & Mip 1 to System RAM
//!   after > 60 unseen frames or under VRAM pressure, and restores cleanly when headroom returns.
//! - [`transcoder`]: BC7 -> BC1/DXT1 live down-transcode policy and CPU reference 4x4 block encoder.
//! - [`format`]: 112 GB/s GDDR5 bandwidth-first render target format remapper,
//!   Zero-BLAS VRAM savings tracker, and Pascal GP107 FP32-ALU guard flags.

pub mod budget;
pub mod format;
pub mod pager;
pub mod transcoder;

pub use budget::{
    AllocationId, BudgetSnapshot, DEFAULT_CRITICAL_CEILING_MIB, DEFAULT_HARD_CEILING_MIB,
    DEFAULT_HYSTERESIS_MIB, DEFAULT_SOFT_LIMIT_MIB, DEFAULT_TOTAL_VRAM_MIB, MIB, PressureState,
    RecommendedAction, ResidencyLocation, ResourceCategory, VramAllocation, VramBudgetConfig,
    VramBudgetManager, VramError,
};
pub use format::{
    AluGuardViolation, FormatRemapResult, FormatRemapper, GP107_MEMORY_BANDWIDTH_GBPS,
    PascalAluGuardFlags, RenderTargetRole, SurfaceFormat, ZeroBlasPolicy,
};
pub use pager::{
    DEFAULT_UNSEEN_EVICT_FRAMES, MipPager, MipPagerConfig, MipPagerStats, MipPriority,
    MipResidency, PagerAction, TextureId, TrackedTexture,
};
pub use transcoder::{
    AlphaUsage, SourceBlockFormat, TextureTranscodeDescriptor, TextureUsageClass,
    TranscodeDecision, TranscodePolicy, TranscodeReason, decode_bc1_block, encode_bc1_block,
    encode_bc1_block_with_alpha, encode_bc1_image, estimate_bc_chain_bytes,
    estimate_bc7_to_bc1_savings_bytes, pack_rgb565, unpack_rgb565,
};

#[cfg(test)]
mod tests {
    use super::*;

    // -------------------------------------------------------------------------
    // 1. VramBudgetManager tests
    // -------------------------------------------------------------------------

    #[test]
    fn budget_hysteresis_state_transitions() {
        let mut mgr = VramBudgetManager::pascal_4gb();
        assert_eq!(mgr.state(), PressureState::Normal);
        assert_eq!(mgr.recommended_action(), RecommendedAction::None);

        // Allocate 3150 MiB -> still Normal.
        let base = mgr.allocate(
            "base_scene",
            ResourceCategory::RenderTarget,
            3150 * MIB,
            ResidencyLocation::DeviceLocalVram,
            false,
            1,
        );
        assert_eq!(mgr.state(), PressureState::Normal);

        // Cross soft limit (3200 MiB): +60 MiB => 3210 MiB -> Pressure.
        let chunk_a = mgr.allocate(
            "tex_chunk_a",
            ResourceCategory::TextureMip,
            60 * MIB,
            ResidencyLocation::DeviceLocalVram,
            true,
            2,
        );
        assert_eq!(mgr.state(), PressureState::Pressure);
        assert_eq!(mgr.recommended_action(), RecommendedAction::TrimUnseenMips);

        // Free 60 MiB back to 3150 MiB -> STILL Pressure due to 96 MiB hysteresis (exit at <= 3104 MiB)!
        mgr.free(chunk_a);
        assert_eq!(mgr.resident_vram_bytes(), 3150 * MIB);
        assert_eq!(mgr.state(), PressureState::Pressure);

        // Cross hard ceiling (3450 MiB): +320 MiB => 3470 MiB -> Pressure + hard_ceiling_exceeded.
        let chunk_b = mgr.allocate(
            "tex_chunk_b",
            ResourceCategory::TextureMip,
            320 * MIB,
            ResidencyLocation::DeviceLocalVram,
            true,
            3,
        );
        assert_eq!(mgr.state(), PressureState::Pressure);
        assert!(mgr.is_hard_ceiling_exceeded());
        assert_eq!(
            mgr.recommended_action(),
            RecommendedAction::EvictAggressively
        );

        // Cross critical ceiling (3650 MiB): +200 MiB => 3670 MiB -> Critical.
        let chunk_c = mgr.allocate(
            "tex_chunk_c",
            ResourceCategory::TextureMip,
            200 * MIB,
            ResidencyLocation::DeviceLocalVram,
            true,
            4,
        );
        assert_eq!(mgr.state(), PressureState::Critical);
        assert_eq!(
            mgr.recommended_action(),
            RecommendedAction::EmergencyDropToSysRam
        );

        // Drop to 3570 MiB (still > 3650 - 96 = 3554 MiB) -> remains Critical.
        let chunk_d = mgr.allocate(
            "small_pad",
            ResourceCategory::Other,
            100 * MIB,
            ResidencyLocation::DeviceLocalVram,
            true,
            4,
        );
        mgr.free(chunk_c); // 3670 + 100 - 200 = 3570 MiB
        assert_eq!(mgr.resident_vram_bytes(), 3570 * MIB);
        assert_eq!(mgr.state(), PressureState::Critical);

        // Free chunk_d -> 3470 MiB (<= 3554 MiB) -> drops to Pressure.
        mgr.free(chunk_d);
        assert_eq!(mgr.state(), PressureState::Pressure);

        // Free chunk_b (3150 MiB) and base (0 MiB) -> drops cleanly to Normal.
        mgr.free(chunk_b);
        assert_eq!(mgr.state(), PressureState::Pressure);
        mgr.free(base);
        assert_eq!(mgr.resident_vram_bytes(), 0);
        assert_eq!(mgr.state(), PressureState::Normal);
        assert_eq!(mgr.peak_vram_bytes(), 3770 * MIB);
    }

    #[test]
    fn budget_demote_and_promote_enforces_hard_ceiling() {
        let mut mgr = VramBudgetManager::pascal_4gb();
        let _rt = mgr.allocate(
            "gbuffer",
            ResourceCategory::RenderTarget,
            3400 * MIB,
            ResidencyLocation::DeviceLocalVram,
            false,
            1,
        );
        let tex = mgr.allocate(
            "prop_mip0",
            ResourceCategory::TextureMip,
            100 * MIB,
            ResidencyLocation::DeviceLocalVram,
            true,
            1,
        );
        assert_eq!(mgr.resident_vram_bytes(), 3500 * MIB);

        // Demote to System RAM.
        assert!(mgr.demote_to_sysram(tex));
        assert_eq!(mgr.resident_vram_bytes(), 3400 * MIB);
        assert_eq!(mgr.sysram_fallback_bytes(), 100 * MIB);

        // Promoting 100 MiB back would reach 3500 MiB >= 3450 MiB hard ceiling -> rejected.
        let err = mgr.promote_to_vram(tex, 2).unwrap_err();
        assert!(matches!(err, VramError::HardCeilingExceeded { .. }));

        // Freeing the RT gives headroom -> promotion succeeds.
        mgr.free(_rt);
        assert_eq!(mgr.promote_to_vram(tex, 3), Ok(true));
        assert_eq!(mgr.resident_vram_bytes(), 100 * MIB);
        assert_eq!(mgr.sysram_fallback_bytes(), 0);
    }

    // -------------------------------------------------------------------------
    // 2. MipPager tests
    // -------------------------------------------------------------------------

    #[test]
    fn pager_evicts_after_60_unseen_frames_and_restores_when_visible() {
        let mut budget = VramBudgetManager::pascal_4gb();
        let mut pager = MipPager::pascal_4gb();

        let tex = pager.register_texture(
            "vice_city_billboard",
            MipPriority::Prop,
            16 * MIB,
            4 * MIB,
            MIB,
            10,
            &mut budget,
        );
        assert_eq!(budget.resident_vram_bytes(), 21 * MIB);

        // At frame 70 (delta == 60, NOT strictly > 60): must still be resident.
        pager.begin_frame();
        let actions_70 = pager.step(70, &mut budget);
        assert!(actions_70.is_empty());
        assert_eq!(pager.get(tex).unwrap().residency, MipResidency::FullResident);

        // At frame 71 (delta == 61 > 60): Mip 0 & Mip 1 evicted to System RAM; tail stays in VRAM.
        pager.begin_frame();
        let actions_71 = pager.step(71, &mut budget);
        assert_eq!(actions_71.len(), 1);
        assert_eq!(
            actions_71[0],
            PagerAction::EvictTopMips {
                texture_id: tex,
                freed_vram_bytes: 20 * MIB,
                new_residency: MipResidency::Mip0And1Evicted,
            }
        );
        assert_eq!(budget.resident_vram_bytes(), MIB);
        assert_eq!(budget.sysram_fallback_bytes(), 20 * MIB);

        // Texture re-enters frustum on frame 72 with ample headroom -> restores Mip 1 and Mip 0.
        pager.begin_frame();
        assert!(pager.mark_visible(tex, 72, 0.35));
        let actions_72 = pager.step(72, &mut budget);
        assert_eq!(
            actions_72,
            vec![
                PagerAction::RestoreMip1 {
                    texture_id: tex,
                    uploaded_bytes: 4 * MIB,
                },
                PagerAction::RestoreMip0 {
                    texture_id: tex,
                    uploaded_bytes: 16 * MIB,
                },
            ]
        );
        assert_eq!(pager.get(tex).unwrap().residency, MipResidency::FullResident);
        assert_eq!(budget.resident_vram_bytes(), 21 * MIB);
        assert_eq!(budget.sysram_fallback_bytes(), 0);
    }

    #[test]
    fn pager_evicts_under_vram_pressure_respecting_priority() {
        let mut budget = VramBudgetManager::pascal_4gb();
        let mut pager = MipPager::pascal_4gb();

        // Fill VRAM near soft limit with non-evictable render targets.
        let _rt = budget.allocate(
            "frame_rts",
            ResourceCategory::RenderTarget,
            3180 * MIB,
            ResidencyLocation::DeviceLocalVram,
            false,
            1,
        );

        let hero = pager.register_texture(
            "hero_jacket",
            MipPriority::Hero,
            24 * MIB,
            6 * MIB,
            2 * MIB,
            1,
            &mut budget,
        );
        let decal = pager.register_texture(
            "road_crack_decal",
            MipPriority::Decal,
            24 * MIB,
            6 * MIB,
            2 * MIB,
            1,
            &mut budget,
        );
        let ui = pager.register_texture(
            "minimap_ui",
            MipPriority::Ui,
            8 * MIB,
            2 * MIB,
            MIB,
            1,
            &mut budget,
        );

        // Total VRAM = 3180 + 32 + 32 + 11 = 3255 MiB (>= 3200 MiB soft limit -> Pressure).
        assert_eq!(budget.state(), PressureState::Pressure);

        pager.begin_frame();
        pager.mark_visible(hero, 2, 0.4);
        pager.mark_visible(decal, 2, 0.1);
        pager.mark_visible(ui, 2, 0.2);

        let actions = pager.step(2, &mut budget);
        // Decal must be evicted first; hero next to get below 3200 MiB; UI is never evicted.
        assert!(actions.iter().any(|a| matches!(
            a,
            PagerAction::EvictTopMips { texture_id, .. } if *texture_id == decal
        )));
        assert_eq!(pager.get(decal).unwrap().residency, MipResidency::Mip0And1Evicted);
        assert_eq!(pager.get(ui).unwrap().residency, MipResidency::FullResident);
        assert!(budget.resident_vram_bytes() <= 3200 * MIB);
    }

    // -------------------------------------------------------------------------
    // 3. BC7 -> BC1 TranscodePolicy & CPU BC1 encoder tests
    // -------------------------------------------------------------------------

    #[test]
    fn transcode_policy_protects_hero_ui_normals_and_transcodes_props() {
        let policy = TranscodePolicy::pascal_4gb();

        let hero = TextureTranscodeDescriptor {
            width: 2048,
            height: 2048,
            mip_count: 11,
            format: SourceBlockFormat::Bc7UnormSrgb,
            usage: TextureUsageClass::HeroCharacter,
            alpha: AlphaUsage::Opaque,
            distance_meters: 5.0,
        };
        assert_eq!(
            policy.evaluate(&hero, PressureState::Critical),
            TranscodeDecision::KeepOriginal
        );

        let ui = TextureTranscodeDescriptor {
            usage: TextureUsageClass::UiElement,
            ..hero
        };
        assert_eq!(
            policy.evaluate(&ui, PressureState::Critical),
            TranscodeDecision::KeepOriginal
        );

        let normal = TextureTranscodeDescriptor {
            format: SourceBlockFormat::Bc7Unorm,
            usage: TextureUsageClass::NormalMap,
            ..hero
        };
        assert_eq!(
            policy.evaluate(&normal, PressureState::Critical),
            TranscodeDecision::KeepOriginal
        );

        let prop = TextureTranscodeDescriptor {
            width: 1024,
            height: 1024,
            mip_count: 1,
            format: SourceBlockFormat::Bc7UnormSrgb,
            usage: TextureUsageClass::StaticProp,
            alpha: AlphaUsage::Opaque,
            distance_meters: 12.0,
        };
        let decision = policy.evaluate(&prop, PressureState::Normal);
        assert_eq!(
            decision,
            TranscodeDecision::TranscodeToBc1Opaque {
                estimated_savings_bytes: 512 * 1024, // 1024*1024 BC7 = 1 MiB -> BC1 = 512 KiB
                reason: TranscodeReason::PropOrDecalDiet,
            }
        );

        let foliage = TextureTranscodeDescriptor {
            usage: TextureUsageClass::Foliage,
            alpha: AlphaUsage::PunchThrough,
            ..prop
        };
        assert!(matches!(
            policy.evaluate(&foliage, PressureState::Normal),
            TranscodeDecision::TranscodeToBc1PunchThrough { .. }
        ));

        let smooth_alpha_decal = TextureTranscodeDescriptor {
            usage: TextureUsageClass::Decal,
            alpha: AlphaUsage::SmoothGradient,
            ..prop
        };
        assert_eq!(
            policy.evaluate(&smooth_alpha_decal, PressureState::Normal),
            TranscodeDecision::KeepOriginal
        );
    }

    #[test]
    fn bc1_encoder_roundtrip_solid_gradient_and_alpha() {
        // 1. Solid color block.
        let solid_px = [[200u8, 120u8, 40u8, 255u8]; 16];
        let solid_bc1 = encode_bc1_block(&solid_px);
        assert_eq!(solid_bc1.len(), 8);
        let decoded_solid = decode_bc1_block(&solid_bc1);
        for px in decoded_solid {
            assert!((px[0] as i32 - 200).abs() <= 8);
            assert!((px[1] as i32 - 120).abs() <= 4);
            assert!((px[2] as i32 - 40).abs() <= 8);
            assert_eq!(px[3], 255);
        }

        // 2. Smooth 16-step grayscale gradient block (verifies 4-color interpolation & index packing).
        let mut grad_px = [[0u8; 4]; 16];
        for (i, px) in grad_px.iter_mut().enumerate() {
            let v = (i * 17) as u8;
            *px = [v, v, v, 255];
        }
        let grad_bc1 = encode_bc1_block(&grad_px);
        let c0 = u16::from_le_bytes([grad_bc1[0], grad_bc1[1]]);
        let c1 = u16::from_le_bytes([grad_bc1[2], grad_bc1[3]]);
        assert!(c0 > c1, "opaque gradient must encode in 4-color mode (c0 > c1)");
        let decoded_grad = decode_bc1_block(&grad_bc1);
        // Decoded values must remain monotonically non-decreasing across the gradient.
        for i in 1..16 {
            assert!(decoded_grad[i][0] >= decoded_grad[i - 1][0]);
        }

        // 3. Punch-through 1-bit alpha block.
        let mut alpha_px = [[40u8, 180u8, 60u8, 255u8]; 16];
        alpha_px[0][3] = 0;
        alpha_px[15][3] = 10;
        let alpha_bc1 = encode_bc1_block_with_alpha(&alpha_px, 128);
        let ac0 = u16::from_le_bytes([alpha_bc1[0], alpha_bc1[1]]);
        let ac1 = u16::from_le_bytes([alpha_bc1[2], alpha_bc1[3]]);
        assert!(ac0 <= ac1, "punch-through block must encode with c0 <= c1");
        let decoded_alpha = decode_bc1_block(&alpha_bc1);
        assert_eq!(decoded_alpha[0][3], 0);
        assert_eq!(decoded_alpha[15][3], 0);
        assert_eq!(decoded_alpha[5][3], 255);

        // 4. Image helper with non-multiple-of-4 dimensions (6x5 => 2x2 = 4 blocks = 32 bytes).
        let rgba = vec![128u8; 6 * 5 * 4];
        let encoded_img = encode_bc1_image(&rgba, 6, 5);
        assert_eq!(encoded_img.len(), 4 * 8);
    }

    // -------------------------------------------------------------------------
    // 4. FormatRemapper, ZeroBlasPolicy & PascalAluGuardFlags tests
    // -------------------------------------------------------------------------

    #[test]
    fn format_remapper_reduces_112gbps_bandwidth() {
        let remapper = FormatRemapper::pascal_112gbps();

        let hdr16 = remapper.remap(SurfaceFormat::Rgba16Float, RenderTargetRole::HdrLighting);
        assert_eq!(hdr16.remapped, SurfaceFormat::R11G11B10Float);
        assert!(hdr16.was_remapped);
        assert!((hdr16.bandwidth_reduction_ratio - 0.5).abs() < 1e-6);

        let hdr32 = remapper.remap(SurfaceFormat::Rgba32Float, RenderTargetRole::PostProcessTemp);
        assert_eq!(hdr32.remapped, SurfaceFormat::R11G11B10Float);
        assert!((hdr32.bandwidth_reduction_ratio - 0.75).abs() < 1e-6);

        let gbuf = remapper.remap(SurfaceFormat::Rgba16Float, RenderTargetRole::GBufferNormal);
        assert_eq!(gbuf.remapped, SurfaceFormat::R10G10A10A2Unorm);
        assert!((gbuf.bandwidth_reduction_ratio - 0.5).abs() < 1e-6);

        let mv = remapper.remap(SurfaceFormat::Rgba16Float, RenderTargetRole::MotionVectors);
        assert_eq!(mv.remapped, SurfaceFormat::Rg16Float);

        let shadow = remapper.remap(SurfaceFormat::D32Float, RenderTargetRole::ShadowMap);
        assert_eq!(shadow.remapped, SurfaceFormat::D16Unorm);

        // 1920x1080 RGBA16F (16.59 MB) -> R11G11B10F (8.29 MB) saves 8,294,400 bytes.
        let saved = remapper.estimate_target_vram_savings_bytes(
            SurfaceFormat::Rgba16Float,
            RenderTargetRole::HdrLighting,
            1920,
            1080,
        );
        assert_eq!(saved, 1920 * 1080 * 4);
    }

    #[test]
    fn zero_blas_policy_and_alu_guards() {
        let mut blas = ZeroBlasPolicy::pascal_4gb();
        assert!(blas.is_enabled());
        assert!(blas.intercept_blas_allocation(256 * MIB));
        assert!(blas.intercept_blas_allocation(128 * MIB));
        assert!(blas.intercept_tlas_allocation(32 * MIB));
        assert!(blas.intercept_scratch_allocation(64 * MIB));
        assert_eq!(blas.skipped_blas_count(), 2);
        assert_eq!(blas.skipped_tlas_count(), 1);
        assert_eq!(blas.total_saved_bytes(), 480 * MIB);
        assert!((blas.total_saved_mib() - 480.0).abs() < 1e-6);

        let guards = PascalAluGuardFlags::pascal_gp107();
        assert_eq!(guards.validate_shader(false, 6, 0, false, false), Ok(()));
        assert_eq!(
            guards.validate_shader(true, 6, 0, false, false),
            Err(AluGuardViolation::Fp16AluDetected)
        );
        assert_eq!(
            guards.validate_shader(false, 6, 5, false, false),
            Err(AluGuardViolation::UnsupportedShaderModel { major: 6, minor: 5 })
        );
        assert_eq!(
            guards.validate_shader(false, 6, 0, true, false),
            Err(AluGuardViolation::HardwareDxrRequested)
        );
        assert_eq!(
            guards.validate_shader(false, 6, 0, false, true),
            Err(AluGuardViolation::HardwareMeshShaderRequested)
        );
    }

    #[test]
    fn hlsl_shader_is_present_and_fp32_safe() {
        let shader_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../shaders/pascal/bc7_to_bc1.hlsl");
        let src = std::fs::read_to_string(&shader_path)
            .expect("shaders/pascal/bc7_to_bc1.hlsl should exist");
        assert!(src.contains("CSMain"));
        assert!(src.contains("PackRgb565"));
        assert!(src.contains("RWTexture2D<uint2>"));
        let code_only: String = src
            .lines()
            .map(|l| l.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !code_only.contains("min16float"),
            "GP107 shader must not use FP16"
        );
        assert!(
            !code_only.contains("float16_t"),
            "GP107 shader must not use FP16"
        );
    }
}
