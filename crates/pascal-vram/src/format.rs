//! Bandwidth-First Format Remapper, Zero-BLAS VRAM Policy, and Pascal GP107 FP32-ALU Guards.
//!
//! The GTX 1050 Ti (GP107) has a 128-bit GDDR5 memory bus delivering ~112 GB/s of peak
//! bandwidth and 768 FP32 CUDA cores with 1:64 throttled FP16 throughput and zero RT cores.
//! This module:
//! - Remaps heavy 64/128-bpp render targets (`RGBA16F`, `RGBA32F`, `RGBA16_UNORM`) to
//!   32-bpp packed formats (`R11G11B10_FLOAT`, `R10G10A10A2_UNORM`, `R16G16_FLOAT`) to cut
//!   memory bandwidth and render-target VRAM footprint by 50–75%.
//! - Tracks VRAM saved by skipping DXR BLAS/TLAS/scratch allocations (`ZeroBlasPolicy`).
//! - Exposes GP107 FP32-ALU guard flags (`PascalAluGuardFlags`) to prevent accidental
//!   FP16/SM6.5+ shader regressions.

use crate::budget::MIB;

/// GTX 1050 Ti theoretical peak memory bandwidth (128-bit @ 7 Gbps GDDR5).
pub const GP107_MEMORY_BANDWIDTH_GBPS: f32 = 112.0;

/// Common DXGI surface formats encountered in RAGE 9 / D3D12 render graphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SurfaceFormat {
    Rgba32Float,
    Rgba16Float,
    Rgba16Unorm,
    Rgba8Unorm,
    Rgba8UnormSrgb,
    R11G11B10Float,
    R10G10A10A2Unorm,
    Rg16Float,
    R16Float,
    R8Unorm,
    D32Float,
    D24UnormS8Uint,
    D16Unorm,
    Bc7Unorm,
    Bc7UnormSrgb,
    Bc1Unorm,
    Bc1UnormSrgb,
    Bc5Unorm,
}

impl SurfaceFormat {
    /// Average bits per pixel (exact for uncompressed, nominal for block-compressed).
    pub const fn bits_per_pixel(self) -> u32 {
        match self {
            Self::Rgba32Float => 128,
            Self::Rgba16Float | Self::Rgba16Unorm => 64,
            Self::Rgba8Unorm
            | Self::Rgba8UnormSrgb
            | Self::R11G11B10Float
            | Self::R10G10A10A2Unorm
            | Self::Rg16Float
            | Self::D32Float
            | Self::D24UnormS8Uint => 32,
            Self::R16Float | Self::D16Unorm => 16,
            Self::R8Unorm | Self::Bc7Unorm | Self::Bc7UnormSrgb | Self::Bc5Unorm => 8,
            Self::Bc1Unorm | Self::Bc1UnormSrgb => 4,
        }
    }

    pub const fn bytes_per_pixel(self) -> f32 {
        self.bits_per_pixel() as f32 / 8.0
    }

    pub const fn dxgi_name(self) -> &'static str {
        match self {
            Self::Rgba32Float => "DXGI_FORMAT_R32G32B32A32_FLOAT",
            Self::Rgba16Float => "DXGI_FORMAT_R16G16B16A16_FLOAT",
            Self::Rgba16Unorm => "DXGI_FORMAT_R16G16B16A16_UNORM",
            Self::Rgba8Unorm => "DXGI_FORMAT_R8G8B8A8_UNORM",
            Self::Rgba8UnormSrgb => "DXGI_FORMAT_R8G8B8A8_UNORM_SRGB",
            Self::R11G11B10Float => "DXGI_FORMAT_R11G11B10_FLOAT",
            Self::R10G10A10A2Unorm => "DXGI_FORMAT_R10G10A10A2_UNORM",
            Self::Rg16Float => "DXGI_FORMAT_R16G16_FLOAT",
            Self::R16Float => "DXGI_FORMAT_R16_FLOAT",
            Self::R8Unorm => "DXGI_FORMAT_R8_UNORM",
            Self::D32Float => "DXGI_FORMAT_D32_FLOAT",
            Self::D24UnormS8Uint => "DXGI_FORMAT_D24_UNORM_S8_UINT",
            Self::D16Unorm => "DXGI_FORMAT_D16_UNORM",
            Self::Bc7Unorm => "DXGI_FORMAT_BC7_UNORM",
            Self::Bc7UnormSrgb => "DXGI_FORMAT_BC7_UNORM_SRGB",
            Self::Bc1Unorm => "DXGI_FORMAT_BC1_UNORM",
            Self::Bc1UnormSrgb => "DXGI_FORMAT_BC1_UNORM_SRGB",
            Self::Bc5Unorm => "DXGI_FORMAT_BC5_UNORM",
        }
    }
}

/// Semantic role of a render target or UAV texture in the frame graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RenderTargetRole {
    /// Main HDR scene color buffer (non-negative RGB radiance, alpha unused).
    HdrLighting,
    /// Post-processing / bloom / TAA intermediate HDR color buffer.
    PostProcessTemp,
    /// G-Buffer world/view normal target (needs 10-bit precision + 2-bit material flags).
    GBufferNormal,
    /// G-Buffer albedo / specular / material target requiring alpha or 2-bit tags.
    GBufferMaterial,
    /// 2D screen-space motion vectors (needs signed negative floats).
    MotionVectors,
    /// High-precision color buffer that explicitly requires full alpha blending.
    HdrWithAlpha,
    /// Shadow map depth target.
    ShadowMap,
    /// Single-channel ambient occlusion / bent-normal mask.
    AmbientOcclusion,
    /// Main scene depth-stencil buffer.
    DepthBuffer,
    /// UI / HUD overlay.
    UiOverlay,
}

/// Result of remapping a render target format for the 112 GB/s GDDR5 bus.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FormatRemapResult {
    pub original: SurfaceFormat,
    pub remapped: SurfaceFormat,
    pub was_remapped: bool,
    /// Fraction of bandwidth saved in `[0.0, 1.0)` (e.g., `0.5` = 50% less traffic).
    pub bandwidth_reduction_ratio: f32,
    pub bytes_saved_per_pixel: f32,
    pub reason: &'static str,
}

/// Bandwidth-first render target format remapper tuned for Pascal GP107 (112 GB/s GDDR5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatRemapper {
    /// Remap HDR `RGBA16F` / `RGBA32F` targets without alpha to `R11G11B10_FLOAT`.
    pub pack_hdr_to_r11g11b10f: bool,
    /// Remap G-Buffer `RGBA16F` / `RGBA16_UNORM` targets to `R10G10A10A2_UNORM`.
    pub pack_gbuffer_to_rgb10a2: bool,
    /// Remap `RGBA16F` motion vectors to `RG16F` (drops unused B/A channels).
    pub narrow_motion_vectors_to_rg16f: bool,
    /// Remap `D32_FLOAT` shadow maps to `D16_UNORM` for 50% shadow bandwidth savings.
    pub pack_shadow_maps_to_d16: bool,
}

impl FormatRemapper {
    pub const fn pascal_112gbps() -> Self {
        Self {
            pack_hdr_to_r11g11b10f: true,
            pack_gbuffer_to_rgb10a2: true,
            narrow_motion_vectors_to_rg16f: true,
            pack_shadow_maps_to_d16: true,
        }
    }

    /// Compute the optimal Pascal format for `(format, role)`.
    pub fn remap(&self, format: SurfaceFormat, role: RenderTargetRole) -> FormatRemapResult {
        let (target, reason) = match (role, format) {
            (
                RenderTargetRole::HdrLighting | RenderTargetRole::PostProcessTemp,
                SurfaceFormat::Rgba16Float | SurfaceFormat::Rgba32Float,
            ) if self.pack_hdr_to_r11g11b10f => (
                SurfaceFormat::R11G11B10Float,
                "HDR color target packed to R11G11B10_FLOAT for 112 GB/s GDDR5 bus",
            ),
            (
                RenderTargetRole::GBufferNormal | RenderTargetRole::GBufferMaterial,
                SurfaceFormat::Rgba16Float
                | SurfaceFormat::Rgba32Float
                | SurfaceFormat::Rgba16Unorm,
            ) if self.pack_gbuffer_to_rgb10a2 => (
                SurfaceFormat::R10G10A10A2Unorm,
                "G-Buffer target packed to R10G10A10A2_UNORM (10-bit RGB + 2-bit tag)",
            ),
            (
                RenderTargetRole::MotionVectors,
                SurfaceFormat::Rgba16Float | SurfaceFormat::Rgba32Float,
            ) if self.narrow_motion_vectors_to_rg16f => (
                SurfaceFormat::Rg16Float,
                "2D motion vectors narrowed to RG16_FLOAT (preserves signed velocity)",
            ),
            (RenderTargetRole::ShadowMap, SurfaceFormat::D32Float)
                if self.pack_shadow_maps_to_d16 =>
            {
                (
                    SurfaceFormat::D16Unorm,
                    "Shadow map packed to D16_UNORM (50% depth write/sample bandwidth)",
                )
            }
            (RenderTargetRole::HdrWithAlpha, SurfaceFormat::Rgba32Float) => (
                SurfaceFormat::Rgba16Float,
                "RGBA32F with alpha narrowed to RGBA16F",
            ),
            _ => (format, "Format already optimal or requires full precision"),
        };

        let orig_bpp = format.bytes_per_pixel();
        let new_bpp = target.bytes_per_pixel();
        let saved_bpp = (orig_bpp - new_bpp).max(0.0);
        let ratio = if orig_bpp > 0.0 {
            saved_bpp / orig_bpp
        } else {
            0.0
        };

        FormatRemapResult {
            original: format,
            remapped: target,
            was_remapped: target != format,
            bandwidth_reduction_ratio: ratio,
            bytes_saved_per_pixel: saved_bpp,
            reason,
        }
    }

    /// Estimate bytes of VRAM saved for a 2D render target of `(width, height)` pixels.
    pub fn estimate_target_vram_savings_bytes(
        &self,
        format: SurfaceFormat,
        role: RenderTargetRole,
        width: u32,
        height: u32,
    ) -> u64 {
        let res = self.remap(format, role);
        let pixels = (width as u64) * (height as u64);
        let orig_bytes = (pixels * format.bits_per_pixel() as u64) / 8;
        let new_bytes = (pixels * res.remapped.bits_per_pixel() as u64) / 8;
        orig_bytes.saturating_sub(new_bytes)
    }
}

impl Default for FormatRemapper {
    fn default() -> Self {
        Self::pascal_112gbps()
    }
}

/// Tracks VRAM saved by skipping DXR BLAS/TLAS/scratch allocations on non-RT Pascal GPUs.
#[derive(Debug, Clone)]
pub struct ZeroBlasPolicy {
    enabled: bool,
    skipped_blas_count: u64,
    skipped_tlas_count: u64,
    skipped_blas_bytes: u64,
    skipped_tlas_bytes: u64,
    skipped_scratch_bytes: u64,
}

impl ZeroBlasPolicy {
    pub const fn new(enabled: bool) -> Self {
        Self {
            enabled,
            skipped_blas_count: 0,
            skipped_tlas_count: 0,
            skipped_blas_bytes: 0,
            skipped_tlas_bytes: 0,
            skipped_scratch_bytes: 0,
        }
    }

    /// Default Zero-BLAS policy for GTX 1050 Ti (always enabled; GP107 has no RT cores).
    pub const fn pascal_4gb() -> Self {
        Self::new(true)
    }

    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Returns `true` if the BLAS allocation was skipped and accounted as saved VRAM.
    pub fn intercept_blas_allocation(&mut self, size_bytes: u64) -> bool {
        if !self.enabled {
            return false;
        }
        self.skipped_blas_count += 1;
        self.skipped_blas_bytes = self.skipped_blas_bytes.saturating_add(size_bytes);
        true
    }

    /// Returns `true` if the TLAS allocation was skipped and accounted as saved VRAM.
    pub fn intercept_tlas_allocation(&mut self, size_bytes: u64) -> bool {
        if !self.enabled {
            return false;
        }
        self.skipped_tlas_count += 1;
        self.skipped_tlas_bytes = self.skipped_tlas_bytes.saturating_add(size_bytes);
        true
    }

    /// Returns `true` if the AS build/update scratch buffer was skipped.
    pub fn intercept_scratch_allocation(&mut self, size_bytes: u64) -> bool {
        if !self.enabled {
            return false;
        }
        self.skipped_scratch_bytes = self.skipped_scratch_bytes.saturating_add(size_bytes);
        true
    }

    pub const fn skipped_blas_count(&self) -> u64 {
        self.skipped_blas_count
    }

    pub const fn skipped_tlas_count(&self) -> u64 {
        self.skipped_tlas_count
    }

    pub const fn total_saved_bytes(&self) -> u64 {
        self.skipped_blas_bytes
            .saturating_add(self.skipped_tlas_bytes)
            .saturating_add(self.skipped_scratch_bytes)
    }

    pub fn total_saved_mib(&self) -> f64 {
        self.total_saved_bytes() as f64 / MIB as f64
    }
}

impl Default for ZeroBlasPolicy {
    fn default() -> Self {
        Self::pascal_4gb()
    }
}

/// Violation reported when a shader or pipeline conflicts with Pascal GP107 hardware limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AluGuardViolation {
    /// Shader uses FP16 / `min16float` ALU (runs at 1:64 rate on GP107).
    Fp16AluDetected,
    /// Shader requires a Shader Model higher than SM 6.0 (e.g. SM 6.5 mesh/RT).
    UnsupportedShaderModel { major: u8, minor: u8 },
    /// Pipeline requests hardware Raytracing / DXR Tier 1.0+.
    HardwareDxrRequested,
    /// Pipeline requests hardware Mesh/Amplification shaders.
    HardwareMeshShaderRequested,
}

/// Hardware guard flags for NVIDIA Pascal GP107 (GTX 1050 Ti).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PascalAluGuardFlags {
    /// Enforce pure FP32 ALU math (never emit `min16float` / `-enable-16bit-types`).
    pub force_fp32_alu: bool,
    /// Maximum supported DXIL shader model minor version for SM 6.x (GP107 = SM 6.0).
    pub max_sm6_minor: u8,
    /// Disallow hardware DXR (enforce Zero-BLAS + Radiance Cascades fallback).
    pub disallow_hardware_dxr: bool,
    /// Disallow hardware Mesh Shaders (enforce Compute Meshlet Expander fallback).
    pub disallow_hardware_mesh_shaders: bool,
    /// Fold Async Compute into the Single Direct Queue to avoid GP107 preemption stalls.
    pub single_queue_only: bool,
}

impl PascalAluGuardFlags {
    /// Canonical guard flags for GTX 1050 Ti (GP107).
    pub const fn pascal_gp107() -> Self {
        Self {
            force_fp32_alu: true,
            max_sm6_minor: 0,
            disallow_hardware_dxr: true,
            disallow_hardware_mesh_shaders: true,
            single_queue_only: true,
        }
    }

    /// Validate a shader's declared feature requirements against the GP107 guards.
    pub fn validate_shader(
        &self,
        uses_fp16_alu: bool,
        sm_major: u8,
        sm_minor: u8,
        uses_dxr: bool,
        uses_mesh_shader: bool,
    ) -> Result<(), AluGuardViolation> {
        if self.force_fp32_alu && uses_fp16_alu {
            return Err(AluGuardViolation::Fp16AluDetected);
        }
        if sm_major > 6 || (sm_major == 6 && sm_minor > self.max_sm6_minor) {
            return Err(AluGuardViolation::UnsupportedShaderModel {
                major: sm_major,
                minor: sm_minor,
            });
        }
        if self.disallow_hardware_dxr && uses_dxr {
            return Err(AluGuardViolation::HardwareDxrRequested);
        }
        if self.disallow_hardware_mesh_shaders && uses_mesh_shader {
            return Err(AluGuardViolation::HardwareMeshShaderRequested);
        }
        Ok(())
    }
}

impl Default for PascalAluGuardFlags {
    fn default() -> Self {
        Self::pascal_gp107()
    }
}
