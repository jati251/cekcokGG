//! RAGE 9 Render Pass Pruner.
//!
//! Strips or replaces expensive RAGE 9 rendering passes (3D froxel volumetric fog,
//! volumetric clouds, hair strands, deep-surface POM, terrain/tree tessellation,
//! grass shadows, water caustics, RT shadows/reflections, heavy post-FX) across
//! Pascal 4 GB and RTX 20/30/40 Lite tiers.

use crate::tiers::GpuTier;

/// Action taken by the RAGE Diet pass pruner for a given RAGE 9 render pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PassAction {
    /// Execute the pass every frame at its configured resolution.
    Keep,
    /// Execute every 2nd frame (reproject/reuse previous frame result on odd frames).
    HalfRate,
    /// Execute every 4th frame (or at quarter resolution / staggered cadence).
    QuarterRate,
    /// Replace the heavy RAGE 9 pass with an ultra-fast analytical HLSL shader.
    AnalyticalReplace,
    /// Completely skip / strip the pass from the command list.
    Strip,
}

impl PassAction {
    /// Returns whether the pass should execute on `frame_index` (0-based).
    pub const fn should_execute(self, frame_index: u64, phase_offset: u64) -> bool {
        match self {
            PassAction::Keep | PassAction::AnalyticalReplace => true,
            PassAction::HalfRate => frame_index.wrapping_add(phase_offset).is_multiple_of(2),
            PassAction::QuarterRate => frame_index.wrapping_add(phase_offset).is_multiple_of(4),
            PassAction::Strip => false,
        }
    }
}

/// RAGE 9 render passes managed by [`PassPruner`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RenderPassKind {
    // --- Core passes (always kept) ---
    GBufferOpaque,
    DirectLighting,
    ShadowCascadesNear,
    TonemapAndHud,

    // --- Volumetric / atmospheric passes (analytically replaced) ---
    VolumetricFog3DFroxel,
    VolumetricClouds,

    // --- Heavy geometry / surface passes (stripped) ---
    HairStrands,
    DeepSurfacePom,
    TerrainTessellation,
    TreeTessellation,
    GrassShadows,
    WaterCaustics,

    // --- Heavy RT passes (stripped in all diet tiers) ---
    RtShadows,
    RtReflections,

    // --- Heavy post-processing passes (stripped for clarity + frametime) ---
    MotionBlur,
    DepthOfField,
    LensFlare,
    ChromaticAberration,
    FilmGrain,

    // --- Scalable GI / lighting / probe passes (tier-dependent) ---
    ChronoRtgi,
    ShadowCascadesFar,
    ScreenSpaceReflections,
    AmbientOcclusion,
    CubemapProbes,
}

impl RenderPassKind {
    /// Complete ordered list of all tracked RAGE 9 render passes.
    pub const ALL: [RenderPassKind; 24] = [
        RenderPassKind::GBufferOpaque,
        RenderPassKind::DirectLighting,
        RenderPassKind::ShadowCascadesNear,
        RenderPassKind::TonemapAndHud,
        RenderPassKind::VolumetricFog3DFroxel,
        RenderPassKind::VolumetricClouds,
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
        RenderPassKind::ChronoRtgi,
        RenderPassKind::ShadowCascadesFar,
        RenderPassKind::ScreenSpaceReflections,
        RenderPassKind::AmbientOcclusion,
        RenderPassKind::CubemapProbes,
    ];

    const fn index(self) -> usize {
        match self {
            RenderPassKind::GBufferOpaque => 0,
            RenderPassKind::DirectLighting => 1,
            RenderPassKind::ShadowCascadesNear => 2,
            RenderPassKind::TonemapAndHud => 3,
            RenderPassKind::VolumetricFog3DFroxel => 4,
            RenderPassKind::VolumetricClouds => 5,
            RenderPassKind::HairStrands => 6,
            RenderPassKind::DeepSurfacePom => 7,
            RenderPassKind::TerrainTessellation => 8,
            RenderPassKind::TreeTessellation => 9,
            RenderPassKind::GrassShadows => 10,
            RenderPassKind::WaterCaustics => 11,
            RenderPassKind::RtShadows => 12,
            RenderPassKind::RtReflections => 13,
            RenderPassKind::MotionBlur => 14,
            RenderPassKind::DepthOfField => 15,
            RenderPassKind::LensFlare => 16,
            RenderPassKind::ChromaticAberration => 17,
            RenderPassKind::FilmGrain => 18,
            RenderPassKind::ChronoRtgi => 19,
            RenderPassKind::ShadowCascadesFar => 20,
            RenderPassKind::ScreenSpaceReflections => 21,
            RenderPassKind::AmbientOcclusion => 22,
            RenderPassKind::CubemapProbes => 23,
        }
    }

    /// Rough baseline GPU cost (in milliseconds at 1080p on mid-range hardware)
    /// used to estimate frametime savings from pruning.
    pub const fn baseline_cost_ms(self) -> f32 {
        match self {
            RenderPassKind::GBufferOpaque => 2.40,
            RenderPassKind::DirectLighting => 1.50,
            RenderPassKind::ShadowCascadesNear => 1.10,
            RenderPassKind::TonemapAndHud => 0.45,
            RenderPassKind::VolumetricFog3DFroxel => 1.85,
            RenderPassKind::VolumetricClouds => 1.60,
            RenderPassKind::HairStrands => 1.25,
            RenderPassKind::DeepSurfacePom => 0.90,
            RenderPassKind::TerrainTessellation => 0.85,
            RenderPassKind::TreeTessellation => 0.75,
            RenderPassKind::GrassShadows => 0.95,
            RenderPassKind::WaterCaustics => 0.65,
            RenderPassKind::RtShadows => 2.20,
            RenderPassKind::RtReflections => 2.60,
            RenderPassKind::MotionBlur => 0.55,
            RenderPassKind::DepthOfField => 0.60,
            RenderPassKind::LensFlare => 0.25,
            RenderPassKind::ChromaticAberration => 0.15,
            RenderPassKind::FilmGrain => 0.12,
            RenderPassKind::ChronoRtgi => 2.80,
            RenderPassKind::ShadowCascadesFar => 1.20,
            RenderPassKind::ScreenSpaceReflections => 1.10,
            RenderPassKind::AmbientOcclusion => 0.85,
            RenderPassKind::CubemapProbes => 0.90,
        }
    }

    /// Default phase offset (0..4) so staggered passes don't collide on frame 0.
    pub const fn default_phase_offset(self) -> u64 {
        match self {
            RenderPassKind::ShadowCascadesFar => 0,
            RenderPassKind::CubemapProbes => 1,
            RenderPassKind::ChronoRtgi => 2,
            RenderPassKind::ScreenSpaceReflections => 3,
            RenderPassKind::AmbientOcclusion => 1,
            _ => 0,
        }
    }
}

/// Summary counts of pass actions in a [`PassPruner`] configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PrunerSummary {
    pub kept: usize,
    pub half_rate: usize,
    pub quarter_rate: usize,
    pub analytical_replaced: usize,
    pub stripped: usize,
}

/// Per-tier RAGE 9 Render Pass Pruner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassPruner {
    tier: GpuTier,
    actions: [PassAction; RenderPassKind::ALL.len()],
}

impl PassPruner {
    /// Creates the default ultra-lightweight [`PassPruner`] for `tier`.
    pub fn for_tier(tier: GpuTier) -> Self {
        let mut actions = [PassAction::Keep; RenderPassKind::ALL.len()];

        // Always keep core rendering passes.
        actions[RenderPassKind::GBufferOpaque.index()] = PassAction::Keep;
        actions[RenderPassKind::DirectLighting.index()] = PassAction::Keep;
        actions[RenderPassKind::ShadowCascadesNear.index()] = PassAction::Keep;
        actions[RenderPassKind::TonemapAndHud.index()] = PassAction::Keep;

        // Always replace heavy 3D volumetrics with analytical 2D height fog & sky gradient.
        actions[RenderPassKind::VolumetricFog3DFroxel.index()] = PassAction::AnalyticalReplace;
        actions[RenderPassKind::VolumetricClouds.index()] = PassAction::AnalyticalReplace;

        // Always strip heavy geometry, caustics, RT shadows/reflections, and distracting post-FX.
        actions[RenderPassKind::HairStrands.index()] = PassAction::Strip;
        actions[RenderPassKind::DeepSurfacePom.index()] = PassAction::Strip;
        actions[RenderPassKind::TerrainTessellation.index()] = PassAction::Strip;
        actions[RenderPassKind::TreeTessellation.index()] = PassAction::Strip;
        actions[RenderPassKind::GrassShadows.index()] = PassAction::Strip;
        actions[RenderPassKind::WaterCaustics.index()] = PassAction::Strip;
        actions[RenderPassKind::RtShadows.index()] = PassAction::Strip;
        actions[RenderPassKind::RtReflections.index()] = PassAction::Strip;
        actions[RenderPassKind::MotionBlur.index()] = PassAction::Strip;
        actions[RenderPassKind::DepthOfField.index()] = PassAction::Strip;
        actions[RenderPassKind::LensFlare.index()] = PassAction::Strip;
        actions[RenderPassKind::ChromaticAberration.index()] = PassAction::Strip;
        actions[RenderPassKind::FilmGrain.index()] = PassAction::Strip;

        // Tier-specific tuning for scalable GI, far shadows, SSR, AO, and probes.
        match tier {
            GpuTier::Pascal4Gb => {
                // Zero-DXR: replace ChronoRTGI with analytical/compute Radiance Cascades.
                actions[RenderPassKind::ChronoRtgi.index()] = PassAction::AnalyticalReplace;
                actions[RenderPassKind::ShadowCascadesFar.index()] = PassAction::QuarterRate;
                actions[RenderPassKind::ScreenSpaceReflections.index()] = PassAction::Strip;
                actions[RenderPassKind::AmbientOcclusion.index()] = PassAction::HalfRate;
                actions[RenderPassKind::CubemapProbes.index()] = PassAction::QuarterRate;
            }
            GpuTier::Rtx20Lite => {
                actions[RenderPassKind::ChronoRtgi.index()] = PassAction::QuarterRate;
                actions[RenderPassKind::ShadowCascadesFar.index()] = PassAction::QuarterRate;
                actions[RenderPassKind::ScreenSpaceReflections.index()] = PassAction::HalfRate;
                actions[RenderPassKind::AmbientOcclusion.index()] = PassAction::HalfRate;
                actions[RenderPassKind::CubemapProbes.index()] = PassAction::QuarterRate;
            }
            GpuTier::Rtx30Lite => {
                actions[RenderPassKind::ChronoRtgi.index()] = PassAction::QuarterRate;
                actions[RenderPassKind::ShadowCascadesFar.index()] = PassAction::HalfRate;
                actions[RenderPassKind::ScreenSpaceReflections.index()] = PassAction::HalfRate;
                actions[RenderPassKind::AmbientOcclusion.index()] = PassAction::HalfRate;
                actions[RenderPassKind::CubemapProbes.index()] = PassAction::QuarterRate;
            }
            GpuTier::Rtx40Lite => {
                actions[RenderPassKind::ChronoRtgi.index()] = PassAction::QuarterRate;
                actions[RenderPassKind::ShadowCascadesFar.index()] = PassAction::HalfRate;
                actions[RenderPassKind::ScreenSpaceReflections.index()] = PassAction::HalfRate;
                actions[RenderPassKind::AmbientOcclusion.index()] = PassAction::Keep;
                actions[RenderPassKind::CubemapProbes.index()] = PassAction::HalfRate;
            }
        }

        Self { tier, actions }
    }

    /// Returns the tier this pruner was initialized for.
    pub const fn tier(&self) -> GpuTier {
        self.tier
    }

    /// Overrides the action for a specific render pass.
    pub fn with_override(mut self, pass: RenderPassKind, action: PassAction) -> Self {
        self.actions[pass.index()] = action;
        self
    }

    /// Returns the configured [`PassAction`] for `pass`.
    pub fn action_for(&self, pass: RenderPassKind) -> PassAction {
        self.actions[pass.index()]
    }

    /// Returns `true` if `pass` is completely stripped.
    pub fn is_stripped(&self, pass: RenderPassKind) -> bool {
        self.action_for(pass) == PassAction::Strip
    }

    /// Returns `true` if `pass` should execute on `frame_index`.
    pub fn should_execute(&self, pass: RenderPassKind, frame_index: u64) -> bool {
        self.action_for(pass)
            .should_execute(frame_index, pass.default_phase_offset())
    }

    /// Returns the replacement HLSL shader path if this pass is replaced or clamped.
    pub fn replacement_shader(&self, pass: RenderPassKind) -> Option<&'static str> {
        let action = self.action_for(pass);
        match (pass, action) {
            (
                RenderPassKind::VolumetricFog3DFroxel | RenderPassKind::VolumetricClouds,
                PassAction::AnalyticalReplace,
            ) => Some("shaders/pascal/rage_diet_sky_fog.hlsl"),
            (
                RenderPassKind::ChronoRtgi,
                PassAction::AnalyticalReplace | PassAction::QuarterRate,
            ) => Some("shaders/pascal/rage_diet_quarter_rtgi_clamp.hlsl"),
            _ => None,
        }
    }

    /// Computes summary counts of all configured pass actions.
    pub fn summary(&self) -> PrunerSummary {
        let mut s = PrunerSummary::default();
        for action in self.actions {
            match action {
                PassAction::Keep => s.kept += 1,
                PassAction::HalfRate => s.half_rate += 1,
                PassAction::QuarterRate => s.quarter_rate += 1,
                PassAction::AnalyticalReplace => s.analytical_replaced += 1,
                PassAction::Strip => s.stripped += 1,
            }
        }
        s
    }

    /// Estimates average per-frame GPU time saved (in milliseconds) compared to
    /// running every RAGE 9 pass at full rate.
    pub fn estimated_gpu_savings_ms(&self) -> f32 {
        let mut saved = 0.0f32;
        for pass in RenderPassKind::ALL {
            let cost = pass.baseline_cost_ms();
            let fraction_saved = match self.action_for(pass) {
                PassAction::Keep => 0.0,
                PassAction::HalfRate => 0.50,
                PassAction::QuarterRate => 0.75,
                PassAction::AnalyticalReplace => 0.88,
                PassAction::Strip => 1.0,
            };
            saved += cost * fraction_saved;
        }
        saved
    }
}
