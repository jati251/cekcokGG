//! Stencil mask tile grid, HUD/UI exclusion regions, and shading-rate statistics.

use crate::profile::ShadingRateTier;

/// Normalized `[0..1]` screen-space rectangle forced to full `1x1` shading
/// (e.g. minimap, subtitles, crosshair, HUD widgets).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExclusionRect {
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

impl ExclusionRect {
    pub const fn new(min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> Self {
        Self {
            min_x,
            min_y,
            max_x,
            max_y,
        }
    }

    #[inline]
    pub fn contains(&self, uv_x: f32, uv_y: f32) -> bool {
        uv_x >= self.min_x && uv_x <= self.max_x && uv_y >= self.min_y && uv_y <= self.max_y
    }
}

/// Summary statistics for a generated VRS stencil mask.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileVrsStats {
    pub total_tiles: u32,
    pub tiles_1x1: u32,
    pub tiles_2x1: u32,
    pub tiles_2x2: u32,
    /// Weighted average fraction of pixels shaded in this frame `[0.25 .. 1.0]`.
    pub effective_pixel_ratio: f32,
    /// Estimated fragment-shader throughput savings `1.0 - effective_pixel_ratio`.
    pub estimated_shader_savings: f32,
}

/// CPU-side coarse tile stencil mask matching `stencil_vrs_mask.hlsl`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StencilMaskGrid {
    pub tiles_x: u32,
    pub tiles_y: u32,
    pub tile_size: u32,
    /// Row-major `tiles_x * tiles_y` stencil values (`0 = 1x1`, `1 = 2x1`, `2 = 2x2`).
    pub stencil_values: Vec<u8>,
}

impl StencilMaskGrid {
    pub fn new(tiles_x: u32, tiles_y: u32, tile_size: u32) -> Self {
        Self {
            tiles_x,
            tiles_y,
            tile_size,
            stencil_values: vec![0; (tiles_x as usize) * (tiles_y as usize)],
        }
    }

    #[inline]
    pub fn get_tile(&self, tx: u32, ty: u32) -> ShadingRateTier {
        let idx = (ty as usize) * (self.tiles_x as usize) + (tx as usize);
        ShadingRateTier::from_stencil_value(self.stencil_values[idx])
    }

    #[inline]
    pub fn set_tile(&mut self, tx: u32, ty: u32, tier: ShadingRateTier) {
        let idx = (ty as usize) * (self.tiles_x as usize) + (tx as usize);
        self.stencil_values[idx] = tier.stencil_value();
    }

    /// Look up the shading rate tier for a pixel coordinate `(px, py)`.
    #[inline]
    pub fn tier_at_pixel(&self, px: u32, py: u32) -> ShadingRateTier {
        let tx = (px / self.tile_size).min(self.tiles_x.saturating_sub(1));
        let ty = (py / self.tile_size).min(self.tiles_y.saturating_sub(1));
        self.get_tile(tx, ty)
    }

    /// Compute coverage and fragment-shader savings statistics.
    pub fn stats(&self) -> TileVrsStats {
        let mut t1 = 0u32;
        let mut t2 = 0u32;
        let mut t4 = 0u32;
        for &val in &self.stencil_values {
            match ShadingRateTier::from_stencil_value(val) {
                ShadingRateTier::Rate1x1 => t1 += 1,
                ShadingRateTier::Rate2x1 => t2 += 1,
                ShadingRateTier::Rate2x2 => t4 += 1,
            }
        }
        let total = t1 + t2 + t4;
        let ratio = if total == 0 {
            1.0
        } else {
            (t1 as f32 * 1.0 + t2 as f32 * 0.5 + t4 as f32 * 0.25) / (total as f32)
        };
        TileVrsStats {
            total_tiles: total,
            tiles_1x1: t1,
            tiles_2x1: t2,
            tiles_2x2: t4,
            effective_pixel_ratio: ratio,
            estimated_shader_savings: (1.0 - ratio).max(0.0),
        }
    }
}
