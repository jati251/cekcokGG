//! Zero-DXR Lighting Bridge coordinating 2.5D Screen-Space Radiance Cascades,
//! the 32x16x32 World-Space SH L1 Irradiance Clipmap, and RAGE native CSM/SSR
//! fallback flags for Pascal GP107 (GTX 1050 Ti 4 GB).

use crate::cascades::RadianceCascadesConfig;
use crate::clipmap::{IrradianceClipmap, SliceUpdateBatch};

/// RAGE 9 lighting fallback flags active when hardware DXR is absent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RageLightingFallbackFlags {
    /// Disable hardware ray-traced shadows (force RAGE native CSM).
    pub disable_rt_shadows: bool,
    /// Disable hardware ray-traced reflections (force RAGE native SSR + cubemaps).
    pub disable_rt_reflections: bool,
    /// Disable hardware ray-traced GI (replaced by Radiance Cascades + SH Clipmap).
    pub disable_rt_gi: bool,
    /// Enable RAGE native Cascaded Shadow Maps.
    pub use_rage_csm: bool,
    /// Number of CSM cascades (`3` for Pascal 4 GB VRAM & bandwidth savings).
    pub csm_cascade_count: u32,
    /// Enable RAGE native Screen-Space Reflections.
    pub use_rage_ssr: bool,
    /// Run SSR at half resolution to fit within 112 GB/s GDDR5 bandwidth.
    pub ssr_half_res: bool,
    /// Skip BLAS/TLAS acceleration structure allocation completely.
    pub zero_blas_mode: bool,
    /// Blend weight for world-space SH clipmap when screen-space rays miss `[0.0, 1.0]`.
    pub clipmap_fallback_weight: f32,
}

impl Default for RageLightingFallbackFlags {
    fn default() -> Self {
        Self::pascal_zero_dxr()
    }
}

impl RageLightingFallbackFlags {
    /// Standard Zero-DXR fallback profile for GTX 1050 Ti 4 GB.
    pub fn pascal_zero_dxr() -> Self {
        Self {
            disable_rt_shadows: true,
            disable_rt_reflections: true,
            disable_rt_gi: true,
            use_rage_csm: true,
            csm_cascade_count: 3,
            use_rage_ssr: true,
            ssr_half_res: true,
            zero_blas_mode: true,
            clipmap_fallback_weight: 1.0,
        }
    }

    /// Returns `true` if all hardware ray-tracing passes are disabled and no
    /// acceleration structures are allocated.
    #[inline]
    pub fn is_fully_zero_dxr(&self) -> bool {
        self.disable_rt_shadows
            && self.disable_rt_reflections
            && self.disable_rt_gi
            && self.zero_blas_mode
    }
}

/// Per-frame scheduling plan emitted by [`ZeroDxrLightingBridge`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightingFramePlan {
    pub frame_index: u64,
    /// Whether the 4-cascade screen-space GI pass runs this frame.
    pub run_radiance_cascades: bool,
    /// Amortized 1/8-slice clipmap update batch for `sh_clipmap_update.hlsl`.
    pub clipmap_slice: SliceUpdateBatch,
    /// Integer cell delta moved by the clipmap this frame (`[0, 0, 0]` if stationary).
    pub clipmap_recenter_delta: [i32; 3],
    /// Active luminance ceiling for Radiance Cascades (tighter indoors).
    pub active_luminance_clamp: f32,
    /// Active RAGE CSM/SSR fallback flags.
    pub rage_flags: RageLightingFallbackFlags,
}

/// Top-level Zero-DXR global illumination coordinator for PascalForge.
#[derive(Debug, Clone)]
pub struct ZeroDxrLightingBridge {
    pub cascades: RadianceCascadesConfig,
    pub clipmap: IrradianceClipmap,
    pub rage_flags: RageLightingFallbackFlags,
    /// Optional cadence divider for Radiance Cascades (`1` = every frame, `2` = every other frame).
    pub cascades_cadence: u32,
}

impl Default for ZeroDxrLightingBridge {
    fn default() -> Self {
        Self::pascal_1050ti(480, 270)
    }
}

impl ZeroDxrLightingBridge {
    /// Creates a complete Zero-DXR lighting bridge tuned for GTX 1050 Ti 4 GB.
    pub fn pascal_1050ti(gi_width: u32, gi_height: u32) -> Self {
        Self {
            cascades: RadianceCascadesConfig::pascal_1050ti_default(gi_width, gi_height),
            clipmap: IrradianceClipmap::new(2.0),
            rage_flags: RageLightingFallbackFlags::pascal_zero_dxr(),
            cascades_cadence: 1,
        }
    }

    /// Prepares the per-frame GI schedule: recenters the toroidal clipmap around
    /// `camera_world_pos`, advances the amortized 1/8-slice update cursor, and
    /// selects the appropriate indoor/outdoor energy clamp.
    pub fn prepare_frame(
        &mut self,
        frame_index: u64,
        camera_world_pos: [f32; 3],
        is_indoors: bool,
    ) -> LightingFramePlan {
        let recenter_delta = self.clipmap.recenter(camera_world_pos);
        let clipmap_slice = self.clipmap.next_amortized_slice();
        let cadence = self.cascades_cadence.max(1) as u64;
        let run_radiance_cascades = frame_index.is_multiple_of(cadence);
        let active_luminance_clamp = if is_indoors {
            self.cascades.indoor_max_luminance
        } else {
            self.cascades.max_radiance_luminance
        };

        LightingFramePlan {
            frame_index,
            run_radiance_cascades,
            clipmap_slice,
            clipmap_recenter_delta: recenter_delta,
            active_luminance_clamp,
            rage_flags: self.rage_flags,
        }
    }

    /// Combines screen-space Radiance Cascades output with world-space SH
    /// clipmap irradiance based on `screen_confidence` (`0.0` = full clipmap
    /// fallback, `1.0` = full screen-space hit), applying energy clamping.
    pub fn evaluate_combined_gi(
        &self,
        screen_radiance: [f32; 3],
        screen_confidence: f32,
        world_pos: [f32; 3],
        normal: [f32; 3],
        is_indoors: bool,
    ) -> [f32; 3] {
        let conf = screen_confidence.clamp(0.0, 1.0);
        let clipmap_irr = self.clipmap.sample_trilinear(world_pos, normal);
        let fallback_w = (1.0 - conf) * self.rage_flags.clipmap_fallback_weight.clamp(0.0, 1.0);

        let combined = [
            screen_radiance[0].max(0.0) * conf + clipmap_irr[0] * fallback_w,
            screen_radiance[1].max(0.0) * conf + clipmap_irr[1] * fallback_w,
            screen_radiance[2].max(0.0) * conf + clipmap_irr[2] * fallback_w,
        ];

        self.cascades.clamp_radiance_energy(combined, is_indoors)
    }

    /// Total estimated VRAM footprint of the Zero-DXR GI stack (Radiance Cascades
    /// textures + 32x16x32 SH L1 clipmap) in bytes.
    pub fn total_vram_bytes(&self) -> usize {
        self.cascades.estimate_vram_bytes() + self.clipmap.vram_footprint_bytes()
    }
}
