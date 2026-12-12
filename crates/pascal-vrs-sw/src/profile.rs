//! Shading rate tiers and velocity-driven VRS configuration profiles.

/// Effective software shading rate encoded into the VRS stencil buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum ShadingRateTier {
    /// Full 1x1 shading (every pixel shaded). Used in fovea center, UI, and
    /// near-zero-velocity fine detail zones.
    Rate1x1 = 0,
    /// Horizontal 2x1 checkerboard shading (50% of pixels shaded per frame).
    Rate2x1 = 1,
    /// Coarse 2x2 quarter-rate shading (25% of pixels shaded per frame).
    /// Used in outer periphery and during rapid camera panning.
    Rate2x2 = 2,
}

impl ShadingRateTier {
    /// Stencil reference value written into the 8-bit stencil buffer.
    #[inline]
    pub const fn stencil_value(self) -> u8 {
        self as u8
    }

    /// Decode a stencil value back into a shading rate tier.
    #[inline]
    pub const fn from_stencil_value(value: u8) -> Self {
        match value {
            0 => Self::Rate1x1,
            1 => Self::Rate2x1,
            _ => Self::Rate2x2,
        }
    }

    /// Fraction of pixels actually shaded in a single frame (1.0, 0.5, 0.25).
    #[inline]
    pub const fn pixel_cost_ratio(self) -> f32 {
        match self {
            Self::Rate1x1 => 1.0,
            Self::Rate2x1 => 0.5,
            Self::Rate2x2 => 0.25,
        }
    }

    /// Returns whether a pixel at `(x, y)` is active (shaded) for the given
    /// temporal frame index.
    #[inline]
    pub const fn is_pixel_active(self, x: u32, y: u32, frame_index: u32) -> bool {
        let phase = frame_index & 1;
        match self {
            Self::Rate1x1 => true,
            Self::Rate2x1 => ((x ^ y) & 1) == phase,
            Self::Rate2x2 => {
                // Rotate through all 4 sub-pixels over 4 frames (2x2 Bayer cycle).
                let sub = frame_index & 3;
                let target_x = sub & 1;
                let target_y = (sub >> 1) & 1;
                (x & 1) == target_x && (y & 1) == target_y
            }
        }
    }

    /// Promote this tier by one coarseness step, clamped to `max_tier`.
    #[inline]
    pub const fn coarsen(self, max_tier: Self) -> Self {
        let next = match self {
            Self::Rate1x1 => Self::Rate2x1,
            Self::Rate2x1 => Self::Rate2x2,
            Self::Rate2x2 => Self::Rate2x2,
        };
        if (next as u8) > (max_tier as u8) {
            max_tier
        } else {
            next
        }
    }
}

/// Tuning profile for Software Velocity-Stencil Checkerboard VRS on Pascal GP107.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VelocityVrsProfile {
    /// Horizontal normalized radius `[0..1]` of the full-rate 1x1 fovea ellipse
    /// when the camera is stationary.
    pub inner_radius_x: f32,
    /// Vertical normalized radius `[0..1]` of the full-rate 1x1 fovea ellipse
    /// when the camera is stationary.
    pub inner_radius_y: f32,
    /// Horizontal normalized radius `[0..1]` where 2x1 transitions to 2x2.
    pub outer_radius_x: f32,
    /// Vertical normalized radius `[0..1]` where 2x1 transitions to 2x2.
    pub outer_radius_y: f32,
    /// Angular camera speed (radians/sec) above which the fovea begins shrinking.
    pub velocity_low_rad_per_sec: f32,
    /// Angular camera speed (radians/sec) at which maximum velocity shrink is reached.
    pub velocity_high_rad_per_sec: f32,
    /// Minimum scale factor applied to ellipse radii at maximum camera velocity
    /// (e.g. `0.45` shrinks the 1x1 fovea to 45% during rapid whip-pans).
    pub min_velocity_radius_scale: f32,
    /// Screen-space pixel velocity (pixels/frame) above which a tile is promoted
    /// one shading rate tier coarser.
    pub tile_motion_promote_px: f32,
    /// Hard ceiling on shading rate coarseness (can be capped to `Rate2x1` for quality).
    pub max_tier: ShadingRateTier,
    /// Tile size in pixels for coarse stencil classification (typically 8 or 16).
    pub tile_size: u32,
    /// Depth edge sensitivity for bilateral reconstruction (linearized or NDC depth delta).
    pub bilateral_depth_sigma: f32,
    /// Luminance edge sensitivity for bilateral reconstruction.
    pub bilateral_luma_sigma: f32,
    /// Whether to force FP32-only math in reconstruction (always true on Pascal GP107).
    pub fp32_only: bool,
}

impl VelocityVrsProfile {
    /// Balanced GTX 1050 Ti 4GB profile targeting 900p/1080p @ 30-40 FPS.
    pub const fn pascal_balanced() -> Self {
        Self {
            inner_radius_x: 0.42,
            inner_radius_y: 0.48,
            outer_radius_x: 0.78,
            outer_radius_y: 0.84,
            velocity_low_rad_per_sec: 0.35,
            velocity_high_rad_per_sec: 2.50,
            min_velocity_radius_scale: 0.45,
            tile_motion_promote_px: 6.0,
            max_tier: ShadingRateTier::Rate2x2,
            tile_size: 8,
            bilateral_depth_sigma: 0.015,
            bilateral_luma_sigma: 0.12,
            fp32_only: true,
        }
    }

    /// Aggressive performance profile for heavy city/foliage scenes on 4GB GP107.
    pub const fn pascal_performance() -> Self {
        Self {
            inner_radius_x: 0.32,
            inner_radius_y: 0.38,
            outer_radius_x: 0.65,
            outer_radius_y: 0.72,
            velocity_low_rad_per_sec: 0.20,
            velocity_high_rad_per_sec: 1.80,
            min_velocity_radius_scale: 0.35,
            tile_motion_promote_px: 4.0,
            max_tier: ShadingRateTier::Rate2x2,
            tile_size: 8,
            bilateral_depth_sigma: 0.02,
            bilateral_luma_sigma: 0.15,
            fp32_only: true,
        }
    }

    /// Conservative quality profile that caps coarseness at 2x1 checkerboard.
    pub const fn pascal_quality() -> Self {
        Self {
            inner_radius_x: 0.55,
            inner_radius_y: 0.60,
            outer_radius_x: 0.90,
            outer_radius_y: 0.95,
            velocity_low_rad_per_sec: 0.60,
            velocity_high_rad_per_sec: 3.00,
            min_velocity_radius_scale: 0.60,
            tile_motion_promote_px: 10.0,
            max_tier: ShadingRateTier::Rate2x1,
            tile_size: 8,
            bilateral_depth_sigma: 0.01,
            bilateral_luma_sigma: 0.08,
            fp32_only: true,
        }
    }

    /// Compute the velocity shrink factor in `[min_velocity_radius_scale, 1.0]`.
    pub fn velocity_radius_scale(&self, angular_speed_rad_per_sec: f32) -> f32 {
        let speed = angular_speed_rad_per_sec.abs();
        if speed <= self.velocity_low_rad_per_sec {
            return 1.0;
        }
        let span = (self.velocity_high_rad_per_sec - self.velocity_low_rad_per_sec).max(1e-5);
        let t = ((speed - self.velocity_low_rad_per_sec) / span).clamp(0.0, 1.0);
        // Smoothstep interpolation for flicker-free fovea contraction.
        let smooth = t * t * (3.0 - 2.0 * t);
        1.0 - smooth * (1.0 - self.min_velocity_radius_scale.clamp(0.1, 1.0))
    }

    /// Validate profile invariants.
    pub fn is_valid(&self) -> bool {
        self.inner_radius_x > 0.0
            && self.inner_radius_y > 0.0
            && self.outer_radius_x >= self.inner_radius_x
            && self.outer_radius_y >= self.inner_radius_y
            && self.velocity_high_rad_per_sec > self.velocity_low_rad_per_sec
            && self.min_velocity_radius_scale > 0.0
            && self.min_velocity_radius_scale <= 1.0
            && self.tile_size >= 4
            && self.bilateral_depth_sigma > 0.0
            && self.bilateral_luma_sigma > 0.0
    }
}

impl Default for VelocityVrsProfile {
    fn default() -> Self {
        Self::pascal_balanced()
    }
}
