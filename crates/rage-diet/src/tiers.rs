//! Hardware-aware lightweight GPU tier detection and capability profiling.
//!
//! Covers GTX 1050 Ti (Pascal 4 GB) as well as RTX 20 / 30 / 40 series GPUs
//! running in Super-Lightweight ("RAGE Diet" / `ultra-light`) mode.

use std::fmt;
use std::str::FromStr;

/// PCI vendor IDs used for hardware classification.
pub const VENDOR_NVIDIA: u32 = 0x10DE;
pub const VENDOR_AMD: u32 = 0x1002;
pub const VENDOR_INTEL: u32 = 0x8086;

/// Target lightweight optimization tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GpuTier {
    /// NVIDIA Pascal (e.g. GTX 1050 Ti 4 GB) and legacy non-DXR / <= 4 GB GPUs.
    /// Zero-DXR, FP32-only, software stencil VRS, async compute OFF.
    Pascal4Gb,
    /// NVIDIA RTX 20-series (Turing, e.g. RTX 2060/2070/2080) in ultra-light mode.
    Rtx20Lite,
    /// NVIDIA RTX 30-series (Ampere, e.g. RTX 3060/3070/3080) in ultra-light mode.
    Rtx30Lite,
    /// NVIDIA RTX 40-series (Ada Lovelace, e.g. RTX 4060/4070/4080/4090) in ultra-light mode.
    Rtx40Lite,
}

impl GpuTier {
    /// Returns all supported tiers ordered from lowest to highest capability.
    pub const ALL: [GpuTier; 4] = [
        GpuTier::Pascal4Gb,
        GpuTier::Rtx20Lite,
        GpuTier::Rtx30Lite,
        GpuTier::Rtx40Lite,
    ];

    /// Detects the optimal lightweight tier from probed GPU capabilities.
    pub fn detect(caps: &GpuCapabilities) -> Self {
        // Any GPU with <= 4.5 GB VRAM or lacking DXR falls back to Pascal4Gb
        // (Zero-DXR, strict 4 GB VRAM ceiling, software VRS).
        if caps.dedicated_vram_mb <= 4608 || !caps.supports_dxr {
            return GpuTier::Pascal4Gb;
        }

        let name_upper = caps.device_name.to_ascii_uppercase();

        if caps.vendor_id == VENDOR_NVIDIA {
            if caps.supports_mfg
                || name_upper.contains("RTX 40")
                || name_upper.contains("RTX 50")
                || name_upper.contains("ADA")
            {
                return GpuTier::Rtx40Lite;
            }
            if name_upper.contains("RTX 30") || name_upper.contains("AMPERE") {
                return GpuTier::Rtx30Lite;
            }
            if name_upper.contains("RTX 20") || name_upper.contains("TURING") {
                return GpuTier::Rtx20Lite;
            }
            if name_upper.contains("GTX 10")
                || name_upper.contains("GTX 16")
                || name_upper.contains("PASCAL")
            {
                return GpuTier::Pascal4Gb;
            }
        }

        // Generic capability-based classification for unrecognized or non-NVIDIA DXR GPUs.
        if caps.supports_mfg || (caps.vrs_tier >= 2 && caps.supports_mesh_shaders && caps.dedicated_vram_mb >= 10240) {
            GpuTier::Rtx40Lite
        } else if caps.vrs_tier >= 2 && caps.supports_mesh_shaders && caps.dedicated_vram_mb >= 7680 {
            GpuTier::Rtx30Lite
        } else if caps.supports_dxr && caps.dedicated_vram_mb > 4608 {
            GpuTier::Rtx20Lite
        } else {
            GpuTier::Pascal4Gb
        }
    }

    /// Returns whether this tier is an RTX-class hardware-accelerated tier.
    pub const fn is_rtx(self) -> bool {
        matches!(
            self,
            GpuTier::Rtx20Lite | GpuTier::Rtx30Lite | GpuTier::Rtx40Lite
        )
    }

    /// Returns the canonical CLI / config identifier for this tier.
    pub const fn as_str(self) -> &'static str {
        match self {
            GpuTier::Pascal4Gb => "pascal-4gb",
            GpuTier::Rtx20Lite => "rtx20-lite",
            GpuTier::Rtx30Lite => "rtx30-lite",
            GpuTier::Rtx40Lite => "rtx40-lite",
        }
    }

    /// Builds the full hardware-tuned [`TierProfile`] for this tier.
    pub const fn profile(self) -> TierProfile {
        match self {
            GpuTier::Pascal4Gb => TierProfile {
                tier: GpuTier::Pascal4Gb,
                rt_mode: RtMode::ZeroDxrRadianceCascades {
                    cascade_levels: 4,
                    probe_spacing_px: 4,
                },
                vrs_mode: VrsMode::SoftwareStencil {
                    coarse_rate: ShadingRate::R2x2,
                    edge_threshold: 0.12,
                },
                // Pascal lacks fine-grained compute preemption; async compute hurts 1% lows.
                async_compute: false,
                // Pascal has no DX12 Mesh Shader pipeline; use compute meshlet culling.
                mesh_shaders: false,
                // Pascal GP107/GP106 runs FP16 at 1:64 rate — force pure FP32!
                fp16_math_enabled: false,
                upscaler: UpscalerDefault::Fsr2Performance,
                frame_gen: FrameGenDefault::SoftwareOpticalFlow2x,
                vram_ceiling_mb: 3600,
                texture_pool_mb: 1600,
                geometry_pool_mb: 640,
                rt_bvh_budget_mb: 0,
                target_render_scale: 0.50,
            },
            GpuTier::Rtx20Lite => TierProfile {
                tier: GpuTier::Rtx20Lite,
                rt_mode: RtMode::QuarterResChronoRtgi {
                    max_distance_m: 90.0,
                    max_bounces: 1,
                },
                vrs_mode: VrsMode::HardwareTier2Extreme {
                    inner_rate: ShadingRate::R1x1,
                    mid_rate: ShadingRate::R2x2,
                    outer_rate: ShadingRate::R4x2,
                    motion_rate: ShadingRate::R4x2,
                },
                async_compute: true,
                mesh_shaders: true,
                fp16_math_enabled: true,
                upscaler: UpscalerDefault::DlssPerformance,
                frame_gen: FrameGenDefault::Fsr3FrameGen2x,
                vram_ceiling_mb: 5400,
                texture_pool_mb: 2400,
                geometry_pool_mb: 960,
                rt_bvh_budget_mb: 384,
                target_render_scale: 0.58,
            },
            GpuTier::Rtx30Lite => TierProfile {
                tier: GpuTier::Rtx30Lite,
                rt_mode: RtMode::QuarterResChronoRtgi {
                    max_distance_m: 90.0,
                    max_bounces: 1,
                },
                vrs_mode: VrsMode::HardwareTier2Extreme {
                    inner_rate: ShadingRate::R1x1,
                    mid_rate: ShadingRate::R2x2,
                    outer_rate: ShadingRate::R4x2,
                    motion_rate: ShadingRate::R4x2,
                },
                async_compute: true,
                mesh_shaders: true,
                fp16_math_enabled: true,
                upscaler: UpscalerDefault::DlssBalanced,
                frame_gen: FrameGenDefault::Fsr3FrameGen2x,
                vram_ceiling_mb: 7200,
                texture_pool_mb: 3200,
                geometry_pool_mb: 1280,
                rt_bvh_budget_mb: 512,
                target_render_scale: 0.67,
            },
            GpuTier::Rtx40Lite => TierProfile {
                tier: GpuTier::Rtx40Lite,
                rt_mode: RtMode::QuarterResChronoRtgi {
                    max_distance_m: 90.0,
                    max_bounces: 1,
                },
                vrs_mode: VrsMode::HardwareTier2Extreme {
                    inner_rate: ShadingRate::R1x1,
                    mid_rate: ShadingRate::R2x2,
                    outer_rate: ShadingRate::R4x2,
                    motion_rate: ShadingRate::R2x2,
                },
                async_compute: true,
                mesh_shaders: true,
                fp16_math_enabled: true,
                upscaler: UpscalerDefault::DlssQuality,
                frame_gen: FrameGenDefault::DlssMfg3x,
                vram_ceiling_mb: 7600,
                texture_pool_mb: 3600,
                geometry_pool_mb: 1536,
                rt_bvh_budget_mb: 640,
                target_render_scale: 0.75,
            },
        }
    }
}

impl fmt::Display for GpuTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for GpuTier {
    type Err = &'static str;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pascal" | "pascal-4gb" | "1050ti" | "gtx1050ti" => Ok(GpuTier::Pascal4Gb),
            "rtx20" | "rtx20-lite" | "turing" => Ok(GpuTier::Rtx20Lite),
            "rtx30" | "rtx30-lite" | "ampere" | "ultra-light" => Ok(GpuTier::Rtx30Lite),
            "rtx40" | "rtx40-lite" | "ada" => Ok(GpuTier::Rtx40Lite),
            _ => Err("unknown gpu tier; expected pascal-4gb, rtx20-lite, rtx30-lite, or rtx40-lite"),
        }
    }
}

/// Probed DXGI / D3D12 adapter capabilities fed into [`GpuTier::detect`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuCapabilities {
    pub vendor_id: u32,
    pub device_id: u32,
    pub device_name: String,
    pub dedicated_vram_mb: u32,
    pub supports_dxr: bool,
    /// DXR tier (0 = unsupported, 10 = 1.0, 11 = 1.1).
    pub dxr_tier: u8,
    /// D3D12 Variable Rate Shading tier (0 = none, 1 = per-draw, 2 = screen-space image).
    pub vrs_tier: u8,
    pub supports_mesh_shaders: bool,
    pub supports_fp16: bool,
    pub supports_dlss: bool,
    /// Supports DLSS Frame Generation / Multi-Frame Generation (Ada / Blackwell optical flow).
    pub supports_mfg: bool,
    pub supports_async_compute: bool,
}

impl GpuCapabilities {
    /// Reference capability preset for an NVIDIA GeForce GTX 1050 Ti (4 GB, Pascal GP107).
    pub fn gtx_1050_ti() -> Self {
        Self {
            vendor_id: VENDOR_NVIDIA,
            device_id: 0x1C82,
            device_name: "NVIDIA GeForce GTX 1050 Ti".to_string(),
            dedicated_vram_mb: 4096,
            supports_dxr: false,
            dxr_tier: 0,
            vrs_tier: 0,
            supports_mesh_shaders: false,
            supports_fp16: false,
            supports_dlss: false,
            supports_mfg: false,
            supports_async_compute: false,
        }
    }

    /// Reference capability preset for an NVIDIA GeForce RTX 2060 (6 GB, Turing).
    pub fn rtx_2060() -> Self {
        Self {
            vendor_id: VENDOR_NVIDIA,
            device_id: 0x1F08,
            device_name: "NVIDIA GeForce RTX 2060".to_string(),
            dedicated_vram_mb: 6144,
            supports_dxr: true,
            dxr_tier: 10,
            vrs_tier: 2,
            supports_mesh_shaders: true,
            supports_fp16: true,
            supports_dlss: true,
            supports_mfg: false,
            supports_async_compute: true,
        }
    }

    /// Reference capability preset for an NVIDIA GeForce RTX 3060 Ti (8 GB, Ampere).
    pub fn rtx_3060_ti() -> Self {
        Self {
            vendor_id: VENDOR_NVIDIA,
            device_id: 0x2486,
            device_name: "NVIDIA GeForce RTX 3060 Ti".to_string(),
            dedicated_vram_mb: 8192,
            supports_dxr: true,
            dxr_tier: 11,
            vrs_tier: 2,
            supports_mesh_shaders: true,
            supports_fp16: true,
            supports_dlss: true,
            supports_mfg: false,
            supports_async_compute: true,
        }
    }

    /// Reference capability preset for an NVIDIA GeForce RTX 4060 (8 GB, Ada Lovelace).
    pub fn rtx_4060() -> Self {
        Self {
            vendor_id: VENDOR_NVIDIA,
            device_id: 0x2882,
            device_name: "NVIDIA GeForce RTX 4060".to_string(),
            dedicated_vram_mb: 8192,
            supports_dxr: true,
            dxr_tier: 11,
            vrs_tier: 2,
            supports_mesh_shaders: true,
            supports_fp16: true,
            supports_dlss: true,
            supports_mfg: true,
            supports_async_compute: true,
        }
    }
}

/// Global Illumination / Ray Tracing execution mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RtMode {
    /// Zero-DXR pure-compute 2D/3D Radiance Cascades (no BLAS/TLAS memory overhead).
    ZeroDxrRadianceCascades {
        cascade_levels: u8,
        probe_spacing_px: u8,
    },
    /// Quarter-resolution 1-bounce ChronoRTGI clamped to a tight distance (default 90 m).
    QuarterResChronoRtgi {
        max_distance_m: f32,
        max_bounces: u8,
    },
}

/// Variable Rate Shading block size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShadingRate {
    R1x1,
    R1x2,
    R2x1,
    R2x2,
    R2x4,
    R4x2,
    R4x4,
}

impl ShadingRate {
    /// Number of pixels shaded per single pixel shader invocation.
    pub const fn pixels_per_invocation(self) -> u8 {
        match self {
            ShadingRate::R1x1 => 1,
            ShadingRate::R1x2 | ShadingRate::R2x1 => 2,
            ShadingRate::R2x2 => 4,
            ShadingRate::R2x4 | ShadingRate::R4x2 => 8,
            ShadingRate::R4x4 => 16,
        }
    }
}

/// Variable Rate Shading strategy for a GPU tier.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VrsMode {
    /// Software checkerboard / stencil-based coarse shading for GPUs without hardware VRS.
    SoftwareStencil {
        coarse_rate: ShadingRate,
        edge_threshold: f32,
    },
    /// Aggressive Hardware VRS Tier 2 screen-space shading rate image (2x2 / 4x2 outer & motion).
    HardwareTier2Extreme {
        inner_rate: ShadingRate,
        mid_rate: ShadingRate,
        outer_rate: ShadingRate,
        motion_rate: ShadingRate,
    },
}

/// Default spatial/temporal upscaler per tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpscalerDefault {
    Fsr2Performance,
    Fsr3Performance,
    DlssPerformance,
    DlssBalanced,
    DlssQuality,
}

/// Default frame generation policy per tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameGenDefault {
    Disabled,
    SoftwareOpticalFlow2x,
    Fsr3FrameGen2x,
    DlssMfg2x,
    DlssMfg3x,
    DlssMfg4x,
}

impl FrameGenDefault {
    /// Multiplier applied to base rendered framerate.
    pub const fn multiplier(self) -> u8 {
        match self {
            FrameGenDefault::Disabled => 1,
            FrameGenDefault::SoftwareOpticalFlow2x
            | FrameGenDefault::Fsr3FrameGen2x
            | FrameGenDefault::DlssMfg2x => 2,
            FrameGenDefault::DlssMfg3x => 3,
            FrameGenDefault::DlssMfg4x => 4,
        }
    }
}

/// Complete hardware-tuned profile for a [`GpuTier`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TierProfile {
    pub tier: GpuTier,
    pub rt_mode: RtMode,
    pub vrs_mode: VrsMode,
    pub async_compute: bool,
    pub mesh_shaders: bool,
    pub fp16_math_enabled: bool,
    pub upscaler: UpscalerDefault,
    pub frame_gen: FrameGenDefault,
    pub vram_ceiling_mb: u32,
    pub texture_pool_mb: u32,
    pub geometry_pool_mb: u32,
    pub rt_bvh_budget_mb: u32,
    pub target_render_scale: f32,
}

impl TierProfile {
    /// Returns a copy of this profile with Zero-DXR Radiance Cascades forced
    /// (useful for RTX users who want maximum FPS with zero ray-tracing overhead).
    pub const fn with_zero_dxr(mut self) -> Self {
        self.rt_mode = RtMode::ZeroDxrRadianceCascades {
            cascade_levels: 4,
            probe_spacing_px: 4,
        };
        self.rt_bvh_budget_mb = 0;
        self
    }

    /// Total budgeted memory across texture, geometry, and RT BVH pools.
    pub const fn total_pool_budget_mb(&self) -> u32 {
        self.texture_pool_mb + self.geometry_pool_mb + self.rt_bvh_budget_mb
    }

    /// Remaining VRAM headroom (in MB) reserved for render targets, swapchain, and driver overhead.
    pub const fn render_target_headroom_mb(&self) -> u32 {
        self.vram_ceiling_mb.saturating_sub(self.total_pool_budget_mb())
    }
}
