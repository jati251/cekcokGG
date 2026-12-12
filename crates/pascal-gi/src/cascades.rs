//! Zero-DXR 2.5D Screen-Space Radiance Cascades for Pascal GP107.
//!
//! Approximates diffuse global illumination in pure FP32 compute without hardware
//! ray tracing (DXR) or BLAS/TLAS memory overhead. Uses a 4-cascade hierarchy
//! where finer cascades trade angular resolution for spatial density, and coarser
//! cascades trace longer screen-space intervals with higher angular ray counts.

/// Number of Radiance Cascade hierarchy levels.
pub const CASCADE_COUNT: usize = 4;

/// Bytes per texel for `DXGI_FORMAT_R11G11B10_FLOAT` cascade targets (4 bytes).
pub const CASCADE_TEXEL_BYTES: usize = 4;

/// Configuration for one level of the 4-cascade hierarchy.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CascadeLevelConfig {
    /// Cascade index `0..4` (`0` = finest spatial / shortest ray interval).
    pub level: u32,
    /// Distance in pixels between adjacent probes on this cascade level.
    pub probe_spacing_px: u32,
    /// Number of angular ray directions traced per probe on this level.
    pub angular_rays: u32,
    /// Starting raymarch distance in pixels (contiguous with previous cascade end).
    pub interval_start_px: f32,
    /// Raymarch interval length in pixels for this cascade.
    pub interval_length_px: f32,
    /// Raymarch step size in pixels (larger on coarser cascades to save ALU).
    pub step_size_px: f32,
}

impl CascadeLevelConfig {
    /// Ending distance of this cascade's ray interval in pixels.
    #[inline]
    pub fn interval_end_px(&self) -> f32 {
        self.interval_start_px + self.interval_length_px
    }

    /// Number of raymarch steps per ray for this cascade.
    #[inline]
    pub fn steps_per_ray(&self) -> u32 {
        if self.step_size_px <= 0.0 {
            return 0;
        }
        (self.interval_length_px / self.step_size_px).ceil().max(1.0) as u32
    }
}

/// Complete configuration for the 2.5D Screen-Space Radiance Cascades pass.
#[derive(Debug, Clone, PartialEq)]
pub struct RadianceCascadesConfig {
    /// Internal GI render width in pixels (typically half of internal render res).
    pub render_width: u32,
    /// Internal GI render height in pixels.
    pub render_height: u32,
    /// 4-cascade hierarchy from finest (`0`) to coarsest (`3`).
    pub cascades: [CascadeLevelConfig; CASCADE_COUNT],
    /// Temporal accumulation weight `[0.0, 0.98]` (higher = smoother, slower response).
    pub temporal_hysteresis: f32,
    /// Outdoor maximum radiance luminance clamp.
    pub max_radiance_luminance: f32,
    /// Tighter indoor luminance clamp to prevent firefly/bloom blow-up in
    /// enclosed interiors with bright emissive surfaces.
    pub indoor_max_luminance: f32,
    /// 2.5D depth thickness tolerance (world/view units) for screen-space hits.
    pub depth_thickness_bias: f32,
    /// Multiplier for sky/clipmap fallback when a ray misses screen geometry.
    pub sky_fallback_intensity: f32,
    /// Enforces pure-FP32 shader execution on Pascal GP107 (no FP16 math).
    pub fp32_only: bool,
}

impl Default for RadianceCascadesConfig {
    fn default() -> Self {
        Self::pascal_1050ti_default(480, 270)
    }
}

impl RadianceCascadesConfig {
    /// Returns a 4-cascade configuration tuned for GTX 1050 Ti (112 GB/s GDDR5,
    /// 768 FP32 CUDA cores) at half-resolution (e.g. 480x270 for 540p/1080p FSR).
    pub fn pascal_1050ti_default(render_width: u32, render_height: u32) -> Self {
        let w = render_width.max(16);
        let h = render_height.max(16);

        // Geometric probe spacing (2, 4, 8, 16 px) & angular rays (4, 8, 16, 32)
        // with contiguous non-overlapping ray intervals covering ~160 px at half-res.
        let cascades = [
            CascadeLevelConfig {
                level: 0,
                probe_spacing_px: 2,
                angular_rays: 4,
                interval_start_px: 0.0,
                interval_length_px: 8.0,
                step_size_px: 1.0,
            },
            CascadeLevelConfig {
                level: 1,
                probe_spacing_px: 4,
                angular_rays: 8,
                interval_start_px: 8.0,
                interval_length_px: 20.0,
                step_size_px: 2.0,
            },
            CascadeLevelConfig {
                level: 2,
                probe_spacing_px: 8,
                angular_rays: 16,
                interval_start_px: 28.0,
                interval_length_px: 44.0,
                step_size_px: 4.0,
            },
            CascadeLevelConfig {
                level: 3,
                probe_spacing_px: 16,
                angular_rays: 32,
                interval_start_px: 72.0,
                interval_length_px: 88.0,
                step_size_px: 8.0,
            },
        ];

        Self {
            render_width: w,
            render_height: h,
            cascades,
            temporal_hysteresis: 0.90,
            max_radiance_luminance: 6.0,
            indoor_max_luminance: 2.5,
            depth_thickness_bias: 0.35,
            sky_fallback_intensity: 0.75,
            fp32_only: true,
        }
    }

    /// Returns `(probes_x, probes_y)` for cascade `level`.
    pub fn probe_grid_dimensions(&self, level: usize) -> (u32, u32) {
        let c = &self.cascades[level.min(CASCADE_COUNT - 1)];
        let spacing = c.probe_spacing_px.max(1);
        (
            self.render_width.div_ceil(spacing),
            self.render_height.div_ceil(spacing),
        )
    }

    /// Luminance-preserving energy clamp to prevent indoor bloom/firefly blow-up.
    ///
    /// Preserves chromaticity while scaling RGB down whenever Rec.709 luminance
    /// exceeds the active ceiling (`indoor_max_luminance` when `is_indoors` is
    /// true, otherwise `max_radiance_luminance`).
    pub fn clamp_radiance_energy(&self, rgb: [f32; 3], is_indoors: bool) -> [f32; 3] {
        let r = rgb[0].max(0.0);
        let g = rgb[1].max(0.0);
        let b = rgb[2].max(0.0);

        let limit = if is_indoors {
            self.indoor_max_luminance
        } else {
            self.max_radiance_luminance
        }
        .max(0.01);

        let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        if lum > limit && lum > 1e-6 {
            let scale = limit / lum;
            [r * scale, g * scale, b * scale]
        } else {
            [r, g, b]
        }
    }

    /// Blends previous-frame cascade history with the current frame's radiance.
    ///
    /// `disocclusion_factor` in `[0.0, 1.0]` reduces hysteresis when the pixel
    /// was newly disoccluded (`1.0` = full reset to current frame).
    pub fn blend_temporal(
        &self,
        history: [f32; 3],
        current: [f32; 3],
        disocclusion_factor: f32,
    ) -> [f32; 3] {
        let disocc = disocclusion_factor.clamp(0.0, 1.0);
        let h = self.temporal_hysteresis.clamp(0.0, 0.98) * (1.0 - disocc);
        let cur_w = 1.0 - h;
        [
            history[0] * h + current[0] * cur_w,
            history[1] * h + current[1] * cur_w,
            history[2] * h + current[2] * cur_w,
        ]
    }

    /// Estimates total VRAM required for all 4 cascade textures plus temporal
    /// history buffer (using `R11G11B10_FLOAT`, 4 bytes/texel).
    pub fn estimate_vram_bytes(&self) -> usize {
        let mut total = 0usize;
        for level in 0..CASCADE_COUNT {
            let (px, py) = self.probe_grid_dimensions(level);
            let rays = self.cascades[level].angular_rays as usize;
            // Current + ping-pong merge target
            total += (px as usize) * (py as usize) * rays * CASCADE_TEXEL_BYTES;
        }
        // Final resolved half-res irradiance + temporal history (2 buffers)
        let resolved = (self.render_width as usize)
            * (self.render_height as usize)
            * CASCADE_TEXEL_BYTES
            * 2;
        total + resolved
    }

    /// Validates cascade invariants (monotonic spacing, contiguous intervals,
    /// sane temporal hysteresis and finite luminance clamps).
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.render_width == 0 || self.render_height == 0 {
            return Err("render dimensions must be non-zero");
        }
        if !(0.0..=0.98).contains(&self.temporal_hysteresis) {
            return Err("temporal_hysteresis must be within [0.0, 0.98]");
        }
        if self.max_radiance_luminance <= 0.0
            || self.indoor_max_luminance <= 0.0
            || !self.max_radiance_luminance.is_finite()
            || !self.indoor_max_luminance.is_finite()
        {
            return Err("luminance clamps must be positive finite values");
        }
        if self.indoor_max_luminance > self.max_radiance_luminance {
            return Err("indoor_max_luminance should not exceed max_radiance_luminance");
        }

        let mut prev_end = 0.0f32;
        let mut prev_spacing = 0u32;
        for (i, c) in self.cascades.iter().enumerate() {
            if c.level as usize != i {
                return Err("cascade level index mismatch");
            }
            if c.probe_spacing_px <= prev_spacing {
                return Err("probe_spacing_px must strictly increase per cascade");
            }
            if c.angular_rays == 0 || c.interval_length_px <= 0.0 || c.step_size_px <= 0.0 {
                return Err("cascade rays, interval_length_px, and step_size_px must be positive");
            }
            if (c.interval_start_px - prev_end).abs() > 1e-4 {
                return Err("cascade ray intervals must be contiguous without gaps or overlaps");
            }
            prev_spacing = c.probe_spacing_px;
            prev_end = c.interval_end_px();
        }
        Ok(())
    }
}
