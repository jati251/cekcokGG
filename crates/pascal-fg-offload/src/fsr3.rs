//! FSR 3.1 Pure-FP32 Compute Configuration for Pascal GP107 (540p/600p -> 900p/1080p).

use crate::topology::OffloadMode;

/// 2D pixel resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Resolution {
    pub width: u32,
    pub height: u32,
}

impl Resolution {
    pub const R540P: Self = Self { width: 960, height: 540 };
    pub const R600P: Self = Self { width: 1066, height: 600 };
    pub const R720P: Self = Self { width: 1280, height: 720 };
    pub const R900P: Self = Self { width: 1600, height: 900 };
    pub const R1080P: Self = Self { width: 1920, height: 1080 };

    pub const fn pixel_count(self) -> u64 {
        (self.width as u64) * (self.height as u64)
    }
}

/// Pascal-tuned FSR 3.1 upscaling presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fsr3QualityPreset {
    /// 540p internal -> 1080p output (2.0x linear, 4.0x pixel reduction).
    Performance540pTo1080p,
    /// 600p internal -> 900p output (1.5x linear, 2.25x pixel reduction).
    Balanced600pTo900p,
    /// 600p internal -> 1080p output (1.8x linear, 3.24x pixel reduction).
    Balanced600pTo1080p,
    /// 720p internal -> 1080p output (1.5x linear, 2.25x pixel reduction).
    Quality720pTo1080p,
}

/// FSR 3.1 compute upscaling + frame-generation parameters tailored for GTX 1050 Ti 4GB.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fsr3PascalConfig {
    pub preset: Fsr3QualityPreset,
    pub internal_res: Resolution,
    pub output_res: Resolution,
    /// Strictly enforce FP32 shader path (GP107 executes FP16 at 1/64 throughput!).
    pub fp32_only: bool,
    /// Enable FSR 3.1 RCAS (Robust Contrast Adaptive Sharpening) post-upscale.
    pub enable_rcas: bool,
    /// RCAS sharpness in `[0.0 .. 1.0]` (0.25 - 0.45 recommended for 540p/600p).
    pub rcas_sharpness: f32,
    /// Reactive mask scale for particles/transparencies/rain.
    pub reactive_mask_scale: f32,
    /// Base real-frame rate rendered by Pascal dGPU (typically 30 FPS).
    pub base_fps: u32,
    /// Target displayed frame rate (60 FPS with FG, 30 FPS in NativeLocked30).
    pub target_output_fps: u32,
    /// Offload mode governing where frame interpolation executes.
    pub offload_mode: OffloadMode,
    /// Enable jittered Halton(2,3) camera sub-pixel offsets.
    pub jitter_phase_count: u32,
}

impl Fsr3PascalConfig {
    /// Build a Pascal-safe pure-FP32 FSR 3.1 configuration from a preset and offload mode.
    pub fn from_preset(preset: Fsr3QualityPreset, offload_mode: OffloadMode) -> Self {
        let (internal_res, output_res, rcas_sharpness) = match preset {
            Fsr3QualityPreset::Performance540pTo1080p => {
                (Resolution::R540P, Resolution::R1080P, 0.40)
            }
            Fsr3QualityPreset::Balanced600pTo900p => (Resolution::R600P, Resolution::R900P, 0.30),
            Fsr3QualityPreset::Balanced600pTo1080p => (Resolution::R600P, Resolution::R1080P, 0.35),
            Fsr3QualityPreset::Quality720pTo1080p => (Resolution::R720P, Resolution::R1080P, 0.25),
        };

        let base_fps = 30;
        let target_output_fps = match offload_mode {
            OffloadMode::CrossAdapterIgpu | OffloadMode::ComputeFsr3 => 60,
            OffloadMode::NativeLocked30 => 30,
        };

        // Recommended FSR jitter phase count: ceil(8 * (output_w / internal_w)^2).
        let scale_x = output_res.width as f32 / internal_res.width as f32;
        let jitter_phase_count = (8.0 * scale_x * scale_x).ceil() as u32;

        Self {
            preset,
            internal_res,
            output_res,
            fp32_only: true,
            enable_rcas: true,
            rcas_sharpness,
            reactive_mask_scale: 0.75,
            base_fps,
            target_output_fps,
            offload_mode,
            jitter_phase_count,
        }
    }

    /// Linear horizontal upscale ratio (`output_width / internal_width`).
    pub fn upscale_ratio(&self) -> f32 {
        self.output_res.width as f32 / self.internal_res.width as f32
    }

    /// Frame time budget for the primary Pascal dGPU in milliseconds.
    pub fn dgpu_frame_budget_ms(&self) -> f32 {
        1000.0 / (self.base_fps.max(1) as f32)
    }

    /// Output display frame pacing interval in milliseconds (16.67 ms for 60 FPS, 33.33 ms for 30 FPS).
    pub fn present_interval_ms(&self) -> f32 {
        1000.0 / (self.target_output_fps.max(1) as f32)
    }

    /// Estimated dedicated VRAM footprint (MiB) on the 4GB Pascal GPU for FSR 3.1
    /// history + reactive + optical-flow buffers.
    ///
    /// Note: in `CrossAdapterIgpu` mode, optical-flow & interpolation scratch buffers
    /// live in iGPU shared system RAM instead of the 4GB Pascal VRAM!
    pub fn estimated_dgpu_vram_mib(&self) -> f32 {
        let out_px = self.output_res.pixel_count() as f64;
        let int_px = self.internal_res.pixel_count() as f64;
        // Upscaler temporal history (2x R11G11B10F = 8 B/px) + luma pyramid + reactive mask (~12 B/px output + 6 B/px internal).
        let upscale_bytes = out_px * 12.0 + int_px * 6.0;
        // On-dGPU ComputeFsr3 adds optical flow + interpolated history (~18 B/px output).
        let fg_bytes = match self.offload_mode {
            OffloadMode::ComputeFsr3 => out_px * 18.0,
            OffloadMode::CrossAdapterIgpu | OffloadMode::NativeLocked30 => 0.0,
        };
        ((upscale_bytes + fg_bytes) / (1024.0 * 1024.0)) as f32
    }

    /// Validate that Pascal GP107 invariants hold (pure FP32, valid upscale ratio).
    pub fn is_pascal_safe(&self) -> bool {
        self.fp32_only
            && self.internal_res.width <= self.output_res.width
            && self.internal_res.height <= self.output_res.height
            && self.upscale_ratio() <= 2.5
            && self.jitter_phase_count >= 8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_enforce_fp32_only_and_correct_pacing() {
        let perf = Fsr3PascalConfig::from_preset(
            Fsr3QualityPreset::Performance540pTo1080p,
            OffloadMode::CrossAdapterIgpu,
        );
        assert!(perf.is_pascal_safe());
        assert!(perf.fp32_only);
        assert!((perf.upscale_ratio() - 2.0).abs() < 1e-5);
        assert_eq!(perf.base_fps, 30);
        assert_eq!(perf.target_output_fps, 60);
        assert!((perf.present_interval_ms() - 16.666_666).abs() < 0.01);
        assert_eq!(perf.jitter_phase_count, 32);

        let locked = Fsr3PascalConfig::from_preset(
            Fsr3QualityPreset::Balanced600pTo900p,
            OffloadMode::NativeLocked30,
        );
        assert!(locked.is_pascal_safe());
        assert_eq!(locked.target_output_fps, 30);
        assert!((locked.present_interval_ms() - 33.333_332).abs() < 0.01);
    }

    #[test]
    fn cross_adapter_offload_saves_dgpu_vram_compared_to_compute_fsr3() {
        let igpu = Fsr3PascalConfig::from_preset(
            Fsr3QualityPreset::Balanced600pTo1080p,
            OffloadMode::CrossAdapterIgpu,
        );
        let dgpu = Fsr3PascalConfig::from_preset(
            Fsr3QualityPreset::Balanced600pTo1080p,
            OffloadMode::ComputeFsr3,
        );
        assert!(igpu.estimated_dgpu_vram_mib() < dgpu.estimated_dgpu_vram_mib());
        assert!(dgpu.estimated_dgpu_vram_mib() - igpu.estimated_dgpu_vram_mib() > 30.0);
    }
}
