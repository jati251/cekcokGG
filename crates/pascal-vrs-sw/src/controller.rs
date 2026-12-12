//! Per-frame Software Velocity-Stencil VRS controller and GPU constant builder.

use crate::bilateral::BilateralReconstructParams;
use crate::profile::{ShadingRateTier, VelocityVrsProfile};
use crate::stencil::{ExclusionRect, StencilMaskGrid, TileVrsStats};

/// Camera angular motion state for the current frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraMotionState {
    /// Yaw angular velocity in radians/second.
    pub yaw_rad_per_sec: f32,
    /// Pitch angular velocity in radians/second.
    pub pitch_rad_per_sec: f32,
    /// Roll angular velocity in radians/second.
    pub roll_rad_per_sec: f32,
    /// Optional fovea focus center in normalized UV coordinates (default `[0.5, 0.5]`).
    pub gaze_uv: [f32; 2],
}

impl CameraMotionState {
    pub const fn stationary() -> Self {
        Self {
            yaw_rad_per_sec: 0.0,
            pitch_rad_per_sec: 0.0,
            roll_rad_per_sec: 0.0,
            gaze_uv: [0.5, 0.5],
        }
    }

    /// Compute angular velocity from previous/current yaw-pitch-roll deltas and frame dt.
    pub fn from_deltas(
        delta_yaw_rad: f32,
        delta_pitch_rad: f32,
        delta_roll_rad: f32,
        delta_time_sec: f32,
    ) -> Self {
        let inv_dt = if delta_time_sec > 1e-6 {
            1.0 / delta_time_sec
        } else {
            0.0
        };
        Self {
            yaw_rad_per_sec: delta_yaw_rad * inv_dt,
            pitch_rad_per_sec: delta_pitch_rad * inv_dt,
            roll_rad_per_sec: delta_roll_rad * inv_dt,
            gaze_uv: [0.5, 0.5],
        }
    }

    /// Total scalar angular speed in radians/second.
    #[inline]
    pub fn angular_speed(&self) -> f32 {
        (self.yaw_rad_per_sec * self.yaw_rad_per_sec
            + self.pitch_rad_per_sec * self.pitch_rad_per_sec
            + self.roll_rad_per_sec * self.roll_rad_per_sec)
            .sqrt()
    }
}

impl Default for CameraMotionState {
    fn default() -> Self {
        Self::stationary()
    }
}

/// GPU constant buffer uploaded to `shaders/pascal/stencil_vrs_mask.hlsl`.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct VrsGpuConstants {
    pub width: u32,
    pub height: u32,
    pub tile_size: u32,
    pub frame_phase: u32,
    pub gaze_uv_x: f32,
    pub gaze_uv_y: f32,
    /// Dynamic (velocity-modulated) inner ellipse radii in normalized UV space `[0..1]`.
    pub effective_inner_rx: f32,
    pub effective_inner_ry: f32,
    /// Dynamic (velocity-modulated) outer ellipse radii in normalized UV space `[0..1]`.
    pub effective_outer_rx: f32,
    pub effective_outer_ry: f32,
    /// Per-tile pixel velocity threshold for coarsening by one tier.
    pub tile_motion_promote_px: f32,
    /// Maximum allowed shading rate tier (`0=1x1`, `1=2x1`, `2=2x2`).
    pub max_tier_u32: u32,
}

/// Complete per-frame VRS plan containing GPU constants, bilateral parameters,
/// and effective ellipse radii.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameVrsPlan {
    pub frame_index: u32,
    pub angular_speed_rad_per_sec: f32,
    pub velocity_scale: f32,
    pub gpu_constants: VrsGpuConstants,
    pub bilateral: BilateralReconstructParams,
}

/// Software Velocity-Stencil Checkerboard VRS Controller.
#[derive(Debug, Clone)]
pub struct SoftwareVrsController {
    profile: VelocityVrsProfile,
    width: u32,
    height: u32,
    frame_index: u32,
    smoothed_angular_speed: f32,
    exclusion_rects: Vec<ExclusionRect>,
}

impl SoftwareVrsController {
    pub fn new(width: u32, height: u32, profile: VelocityVrsProfile) -> Self {
        assert!(width > 0 && height > 0, "render dimensions must be non-zero");
        assert!(profile.is_valid(), "invalid VelocityVrsProfile");
        Self {
            profile,
            width,
            height,
            frame_index: 0,
            smoothed_angular_speed: 0.0,
            exclusion_rects: Vec::new(),
        }
    }

    pub fn profile(&self) -> &VelocityVrsProfile {
        &self.profile
    }

    pub fn set_profile(&mut self, profile: VelocityVrsProfile) {
        assert!(profile.is_valid(), "invalid VelocityVrsProfile");
        self.profile = profile;
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        assert!(width > 0 && height > 0, "render dimensions must be non-zero");
        self.width = width;
        self.height = height;
    }

    pub fn add_exclusion_rect(&mut self, rect: ExclusionRect) {
        self.exclusion_rects.push(rect);
    }

    pub fn clear_exclusion_rects(&mut self) {
        self.exclusion_rects.clear();
    }

    pub fn frame_index(&self) -> u32 {
        self.frame_index
    }

    /// Advance one frame, smoothing angular velocity to prevent fovea jitter,
    /// and produce the GPU constants + bilateral reconstruction parameters.
    pub fn begin_frame(&mut self, motion: CameraMotionState) -> FrameVrsPlan {
        let raw_speed = motion.angular_speed();
        // Fast attack (0.65) when camera starts whipping, slower decay (0.25) when settling.
        let alpha = if raw_speed > self.smoothed_angular_speed {
            0.65
        } else {
            0.25
        };
        self.smoothed_angular_speed =
            self.smoothed_angular_speed + alpha * (raw_speed - self.smoothed_angular_speed);

        let velocity_scale = self.profile.velocity_radius_scale(self.smoothed_angular_speed);
        let effective_inner_rx = self.profile.inner_radius_x * velocity_scale;
        let effective_inner_ry = self.profile.inner_radius_y * velocity_scale;
        let effective_outer_rx =
            (self.profile.outer_radius_x * velocity_scale).max(effective_inner_rx + 0.05);
        let effective_outer_ry =
            (self.profile.outer_radius_y * velocity_scale).max(effective_inner_ry + 0.05);

        let gpu_constants = VrsGpuConstants {
            width: self.width,
            height: self.height,
            tile_size: self.profile.tile_size,
            frame_phase: self.frame_index & 3,
            gaze_uv_x: motion.gaze_uv[0].clamp(0.0, 1.0),
            gaze_uv_y: motion.gaze_uv[1].clamp(0.0, 1.0),
            effective_inner_rx,
            effective_inner_ry,
            effective_outer_rx,
            effective_outer_ry,
            tile_motion_promote_px: self.profile.tile_motion_promote_px,
            max_tier_u32: self.profile.max_tier as u32,
        };

        let bilateral = BilateralReconstructParams::from_profile(
            self.width,
            self.height,
            self.frame_index,
            &self.profile,
            self.smoothed_angular_speed,
        );

        let plan = FrameVrsPlan {
            frame_index: self.frame_index,
            angular_speed_rad_per_sec: self.smoothed_angular_speed,
            velocity_scale,
            gpu_constants,
            bilateral,
        };
        self.frame_index = self.frame_index.wrapping_add(1);
        plan
    }

    /// Generate the CPU reference coarse tile stencil mask for a `FrameVrsPlan`.
    /// Optional `tile_motion_px` slice (length `tiles_x * tiles_y`) provides per-tile
    /// screen-space motion magnitudes in pixels/frame.
    pub fn generate_stencil_mask(
        &self,
        plan: &FrameVrsPlan,
        tile_motion_px: Option<&[f32]>,
    ) -> StencilMaskGrid {
        let ts = plan.gpu_constants.tile_size;
        let tiles_x = self.width.div_ceil(ts);
        let tiles_y = self.height.div_ceil(ts);
        let mut grid = StencilMaskGrid::new(tiles_x, tiles_y, ts);

        let c = &plan.gpu_constants;
        let max_tier = ShadingRateTier::from_stencil_value(c.max_tier_u32 as u8);

        for ty in 0..tiles_y {
            let center_y = ((ty * ts) as f32 + 0.5 * ts as f32) / self.height as f32;
            let dy = (center_y - c.gaze_uv_y) * 2.0; // [-1..1] half-screen normalized
            for tx in 0..tiles_x {
                let center_x = ((tx * ts) as f32 + 0.5 * ts as f32) / self.width as f32;
                let dx = (center_x - c.gaze_uv_x) * 2.0;

                // UI/HUD exclusion rects always get full 1x1 shading.
                if self.exclusion_rects.iter().any(|r| r.contains(center_x, center_y)) {
                    grid.set_tile(tx, ty, ShadingRateTier::Rate1x1);
                    continue;
                }

                // Normalized ellipse distance: <= 1.0 means inside ellipse.
                let inner_d2 = (dx / c.effective_inner_rx).powi(2)
                    + (dy / c.effective_inner_ry).powi(2);
                let outer_d2 = (dx / c.effective_outer_rx).powi(2)
                    + (dy / c.effective_outer_ry).powi(2);

                let mut tier = if inner_d2 <= 1.0 {
                    ShadingRateTier::Rate1x1
                } else if outer_d2 <= 1.0 {
                    ShadingRateTier::Rate2x1
                } else {
                    ShadingRateTier::Rate2x2
                };

                if let Some(motions) = tile_motion_px {
                    let idx = (ty as usize) * (tiles_x as usize) + (tx as usize);
                    if let Some(&mv_px) = motions.get(idx)
                        && mv_px >= c.tile_motion_promote_px
                    {
                        tier = tier.coarsen(max_tier);
                    }
                }

                if (tier as u8) > (max_tier as u8) {
                    tier = max_tier;
                }
                grid.set_tile(tx, ty, tier);
            }
        }

        grid
    }

    /// Convenience helper returning both the stencil grid and its coverage stats.
    pub fn evaluate_frame(
        &mut self,
        motion: CameraMotionState,
        tile_motion_px: Option<&[f32]>,
    ) -> (FrameVrsPlan, StencilMaskGrid, TileVrsStats) {
        let plan = self.begin_frame(motion);
        let grid = self.generate_stencil_mask(&plan, tile_motion_px);
        let stats = grid.stats();
        (plan, grid, stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bilateral::{GBufferSample, reconstruct_checkerboard_cpu};

    #[test]
    fn stationary_camera_preserves_fovea_and_saves_pixels() {
        let mut ctrl = SoftwareVrsController::new(1920, 1080, VelocityVrsProfile::pascal_balanced());
        let (_plan, grid, stats) = ctrl.evaluate_frame(CameraMotionState::stationary(), None);

        // Center pixel must be full 1x1.
        assert_eq!(grid.tier_at_pixel(960, 540), ShadingRateTier::Rate1x1);
        // Corners must be coarse 2x2.
        assert_eq!(grid.tier_at_pixel(0, 0), ShadingRateTier::Rate2x2);
        assert_eq!(grid.tier_at_pixel(1919, 1079), ShadingRateTier::Rate2x2);
        // Should save meaningful fragment shader work (> 30%).
        assert!(
            stats.estimated_shader_savings > 0.30,
            "expected >30% savings, got {}",
            stats.estimated_shader_savings
        );
        assert!(stats.tiles_1x1 > 0 && stats.tiles_2x1 > 0 && stats.tiles_2x2 > 0);
    }

    #[test]
    fn fast_camera_pan_shrinks_fovea_and_increases_savings() {
        let mut ctrl_still =
            SoftwareVrsController::new(1600, 900, VelocityVrsProfile::pascal_balanced());
        let (plan_still, _, stats_still) =
            ctrl_still.evaluate_frame(CameraMotionState::stationary(), None);

        let mut ctrl_fast =
            SoftwareVrsController::new(1600, 900, VelocityVrsProfile::pascal_balanced());
        let fast_motion = CameraMotionState::from_deltas(0.12, 0.04, 0.0, 1.0 / 30.0);
        // Run 3 frames so smoothed angular velocity ramps up.
        let mut plan_fast = plan_still;
        let mut stats_fast = stats_still;
        for _ in 0..3 {
            let (p, _, s) = ctrl_fast.evaluate_frame(fast_motion, None);
            plan_fast = p;
            stats_fast = s;
        }

        assert!(plan_fast.velocity_scale < plan_still.velocity_scale);
        assert!(
            plan_fast.gpu_constants.effective_inner_rx
                < plan_still.gpu_constants.effective_inner_rx
        );
        assert!(stats_fast.estimated_shader_savings > stats_still.estimated_shader_savings);
        // High velocity should also dial back temporal blend to avoid ghosting.
        assert!(plan_fast.bilateral.temporal_blend < plan_still.bilateral.temporal_blend);
    }

    #[test]
    fn exclusion_rect_forces_hud_to_1x1() {
        let mut ctrl = SoftwareVrsController::new(1280, 720, VelocityVrsProfile::pascal_performance());
        // Bottom-left minimap exclusion rect.
        ctrl.add_exclusion_rect(ExclusionRect::new(0.0, 0.75, 0.25, 1.0));
        let (_plan, grid, _) = ctrl.evaluate_frame(CameraMotionState::stationary(), None);

        // Bottom-left corner is inside minimap -> must be 1x1 despite being far from center.
        assert_eq!(grid.tier_at_pixel(16, 700), ShadingRateTier::Rate1x1);
        // Top-right corner is outside minimap -> 2x2.
        assert_eq!(grid.tier_at_pixel(1270, 8), ShadingRateTier::Rate2x2);
    }

    #[test]
    fn tile_motion_promotes_tier_up_to_profile_cap() {
        let mut ctrl = SoftwareVrsController::new(64, 64, VelocityVrsProfile::pascal_quality());
        let plan = ctrl.begin_frame(CameraMotionState::stationary());
        let tiles = (64 / 8) * (64 / 8);
        let high_motion = vec![20.0f32; tiles];
        let grid = ctrl.generate_stencil_mask(&plan, Some(&high_motion));

        // Center tile promoted from 1x1 -> 2x1, and capped at Rate2x1 by pascal_quality().
        assert_eq!(grid.tier_at_pixel(32, 32), ShadingRateTier::Rate2x1);
        assert_eq!(grid.tier_at_pixel(0, 0), ShadingRateTier::Rate2x1);
    }

    #[test]
    fn checkerboard_pixel_activation_covers_all_pixels_over_cycle() {
        // 2x1 covers every pixel in 2 frames.
        for y in 0..4 {
            for x in 0..4 {
                let active_frames: u32 = (0..2)
                    .map(|f| u32::from(ShadingRateTier::Rate2x1.is_pixel_active(x, y, f)))
                    .sum();
                assert_eq!(active_frames, 1);
            }
        }
        // 2x2 covers every pixel exactly once in 4 frames.
        for y in 0..4 {
            for x in 0..4 {
                let active_frames: u32 = (0..4)
                    .map(|f| u32::from(ShadingRateTier::Rate2x2.is_pixel_active(x, y, f)))
                    .sum();
                assert_eq!(active_frames, 1);
            }
        }
    }

    #[test]
    fn bilateral_reconstruction_preserves_depth_silhouette_edge() {
        // 6x4 image: left half (x < 3) is foreground (depth=0.2, red),
        // right half (x >= 3) is background (depth=0.9, blue). All pixels at Rate2x1.
        let w = 6u32;
        let h = 4u32;
        let profile = VelocityVrsProfile::pascal_balanced();
        let params = BilateralReconstructParams::from_profile(w, h, 0, &profile, 0.0);

        let mut samples = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let is_fg = x < 3;
                let depth = if is_fg { 0.2 } else { 0.9 };
                let active = ShadingRateTier::Rate2x1.is_pixel_active(x, y, 0);
                let rgb = if active {
                    if is_fg {
                        [1.0, 0.0, 0.0]
                    } else {
                        [0.0, 0.0, 1.0]
                    }
                } else {
                    [0.0, 0.0, 0.0] // Unshaded hole
                };
                samples.push(GBufferSample {
                    rgb,
                    depth,
                    tier: ShadingRateTier::Rate2x1,
                });
            }
        }

        let reconstructed = reconstruct_checkerboard_cpu(&samples, &params);
        // Hole at (2, 1) is foreground next to background edge x=3.
        // Depth-aware bilateral filter MUST reject blue background and reconstruct pure red.
        let fg_edge_hole = reconstructed[(w + 2) as usize];
        assert!(fg_edge_hole[0] > 0.99, "expected red foreground, got {fg_edge_hole:?}");
        assert!(fg_edge_hole[2] < 0.01, "blue leaked across depth edge: {fg_edge_hole:?}");

        // Hole at (3, 2) is background next to foreground edge x=2 -> must reconstruct pure blue.
        let bg_edge_hole = reconstructed[(2 * w + 3) as usize];
        assert!(bg_edge_hole[2] > 0.99, "expected blue background, got {bg_edge_hole:?}");
        assert!(bg_edge_hole[0] < 0.01, "red leaked across depth edge: {bg_edge_hole:?}");
    }
}
