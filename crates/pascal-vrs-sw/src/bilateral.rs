//! Bilateral depth-aware reconstruction parameters and CPU reference implementation.

use crate::profile::{ShadingRateTier, VelocityVrsProfile};

/// Constant-buffer parameters consumed by `shaders/pascal/bilateral_reconstruct.hlsl`.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct BilateralReconstructParams {
    pub width: u32,
    pub height: u32,
    pub inv_width: f32,
    pub inv_height: f32,
    /// Depth difference sigma controlling silhouette edge preservation.
    pub depth_sigma: f32,
    /// Precomputed `1.0 / (2.0 * depth_sigma^2)` for pure-FP32 Gaussian weight.
    pub inv_two_depth_sigma_sq: f32,
    /// Luminance difference sigma preventing color bleeding across hard albedo edges.
    pub luma_sigma: f32,
    /// Precomputed `1.0 / (2.0 * luma_sigma^2)`.
    pub inv_two_luma_sigma_sq: f32,
    /// Frame parity (`frame_index & 3`) matching the checkerboard stencil pattern.
    pub frame_phase: u32,
    /// Maximum depth delta above which a neighbor tap is completely rejected.
    pub hard_depth_reject: f32,
    /// Temporal history blend factor `[0.0 .. 0.5]` when motion is low.
    pub temporal_blend: f32,
    /// Padding to 16-byte HLSL cbuffer alignment.
    pub _pad0: u32,
}

impl BilateralReconstructParams {
    pub fn from_profile(
        width: u32,
        height: u32,
        frame_index: u32,
        profile: &VelocityVrsProfile,
        angular_speed_rad_per_sec: f32,
    ) -> Self {
        let depth_sigma = profile.bilateral_depth_sigma.max(1e-5);
        let luma_sigma = profile.bilateral_luma_sigma.max(1e-5);
        // Reduce temporal blend under high camera angular velocity to avoid ghosting.
        let vel_scale = profile.velocity_radius_scale(angular_speed_rad_per_sec);
        let temporal_blend = (0.35 * vel_scale).clamp(0.0, 0.35);
        Self {
            width,
            height,
            inv_width: if width > 0 { 1.0 / width as f32 } else { 0.0 },
            inv_height: if height > 0 { 1.0 / height as f32 } else { 0.0 },
            depth_sigma,
            inv_two_depth_sigma_sq: 1.0 / (2.0 * depth_sigma * depth_sigma),
            luma_sigma,
            inv_two_luma_sigma_sq: 1.0 / (2.0 * luma_sigma * luma_sigma),
            frame_phase: frame_index & 3,
            hard_depth_reject: depth_sigma * 4.0,
            temporal_blend,
            _pad0: 0,
        }
    }
}

/// Minimal G-buffer pixel sample for CPU reference bilateral reconstruction tests.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GBufferSample {
    pub rgb: [f32; 3],
    pub depth: f32,
    pub tier: ShadingRateTier,
}

impl GBufferSample {
    #[inline]
    pub fn luma(&self) -> f32 {
        0.2126 * self.rgb[0] + 0.7152 * self.rgb[1] + 0.0722 * self.rgb[2]
    }
}

/// CPU reference implementation of the 4-tap cross + 4-tap diagonal bilateral
/// depth-aware reconstruction matching `shaders/pascal/bilateral_reconstruct.hlsl`.
pub fn reconstruct_checkerboard_cpu(
    input: &[GBufferSample],
    params: &BilateralReconstructParams,
) -> Vec<[f32; 3]> {
    let w = params.width as usize;
    let h = params.height as usize;
    assert_eq!(input.len(), w * h, "input buffer must match width * height");

    let mut out = vec![[0.0f32; 3]; w * h];
    let offsets_cardinal: [(i32, i32); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];
    let offsets_diagonal: [(i32, i32); 4] = [(-1, -1), (1, -1), (-1, 1), (1, 1)];

    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            let center = input[idx];

            // Active pixels (or 1x1 full-rate pixels) pass straight through.
            if center.tier.is_pixel_active(x as u32, y as u32, params.frame_phase) {
                out[idx] = center.rgb;
                continue;
            }

            let mut accum = [0.0f32; 3];
            let mut weight_sum = 0.0f32;

            // Evaluate cardinal neighbors first (distance 1), then diagonal (distance sqrt(2))
            // which is required when reconstructing 2x2 tiles where cardinal neighbors may also be holes.
            for (pass, offsets) in [
                (1.0f32, &offsets_cardinal[..]),
                (0.70710677f32, &offsets_diagonal[..]),
            ] {
                for &(dx, dy) in offsets {
                    let nx = x as i32 + dx;
                    let ny = y as i32 + dy;
                    if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                        continue;
                    }
                    let n_idx = (ny as usize) * w + (nx as usize);
                    let neighbor = input[n_idx];
                    if !neighbor.tier.is_pixel_active(nx as u32, ny as u32, params.frame_phase) {
                        continue;
                    }

                    let dz = (neighbor.depth - center.depth).abs();
                    if dz > params.hard_depth_reject {
                        continue;
                    }

                    let w_depth = (-dz * dz * params.inv_two_depth_sigma_sq).exp();
                    let w_total = pass * w_depth;

                    accum[0] += neighbor.rgb[0] * w_total;
                    accum[1] += neighbor.rgb[1] * w_total;
                    accum[2] += neighbor.rgb[2] * w_total;
                    weight_sum += w_total;
                }
            }

            if weight_sum > 1e-6 {
                let inv_w = 1.0 / weight_sum;
                out[idx] = [accum[0] * inv_w, accum[1] * inv_w, accum[2] * inv_w];
            } else {
                // Depth-closest active neighbor fallback if every neighbor exceeded hard_depth_reject.
                let mut best_dz = f32::MAX;
                let mut best_rgb = center.rgb;
                for &(dx, dy) in offsets_cardinal.iter().chain(offsets_diagonal.iter()) {
                    let nx = x as i32 + dx;
                    let ny = y as i32 + dy;
                    if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                        continue;
                    }
                    let n_idx = (ny as usize) * w + (nx as usize);
                    let neighbor = input[n_idx];
                    if !neighbor.tier.is_pixel_active(nx as u32, ny as u32, params.frame_phase) {
                        continue;
                    }
                    let dz = (neighbor.depth - center.depth).abs();
                    if dz < best_dz {
                        best_dz = dz;
                        best_rgb = neighbor.rgb;
                    }
                }
                out[idx] = best_rgb;
            }
        }
    }

    out
}
