//! BC7 -> BC1 (DXT1) Live Down-Transcoder Policy & CPU Reference Encoder.
//!
//! On the 4 GB GTX 1050 Ti (GP107), BC7 textures consume 16 bytes per 4x4 block (8 bpp),
//! whereas BC1/DXT1 consumes 8 bytes per 4x4 block (4 bpp) — an immediate 50% VRAM and
//! GDDR5 bandwidth reduction for distant/prop/decal/foliage albedo textures.
//!
//! Hero characters, UI, and tangent-space normal maps are preserved at full fidelity.

use crate::budget::PressureState;

/// Source texture compression format for transcode policy evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceBlockFormat {
    Bc7Unorm,
    Bc7UnormSrgb,
    Bc1Unorm,
    Bc1UnormSrgb,
    Bc3Unorm,
    Bc5Unorm,
    Rgba8Unorm,
    Other,
}

impl SourceBlockFormat {
    pub fn is_bc7(self) -> bool {
        matches!(self, Self::Bc7Unorm | Self::Bc7UnormSrgb)
    }

    pub fn is_srgb(self) -> bool {
        matches!(self, Self::Bc7UnormSrgb | Self::Bc1UnormSrgb)
    }
}

/// Semantic usage class of a texture, used to protect Hero/UI/Normal assets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextureUsageClass {
    HeroCharacter,
    HeroWeapon,
    UiElement,
    NormalMap,
    EnvironmentAlbedo,
    DistantLod,
    StaticProp,
    Decal,
    Foliage,
}

/// Alpha channel characteristics of the source BC7 texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlphaUsage {
    /// Fully opaque (alpha unused or constant 255).
    Opaque,
    /// Binary cutout alpha (e.g. leaves, grates, fences) — compatible with BC1 1-bit alpha.
    PunchThrough,
    /// Smooth multi-level gradient alpha — incompatible with BC1 without banding.
    SmoothGradient,
}

/// Descriptor passed to [`TranscodePolicy::evaluate`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextureTranscodeDescriptor {
    pub width: u32,
    pub height: u32,
    pub mip_count: u32,
    pub format: SourceBlockFormat,
    pub usage: TextureUsageClass,
    pub alpha: AlphaUsage,
    pub distance_meters: f32,
}

/// Why a texture was selected for BC7 -> BC1 down-transcoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TranscodeReason {
    DistantLodAsset,
    PropOrDecalDiet,
    FoliagePunchThroughDiet,
    EnvironmentDistanceThreshold,
    VramPressureOverride,
}

/// Decision emitted by [`TranscodePolicy::evaluate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscodeDecision {
    /// Keep the original BC7 (or non-BC7) texture untouched.
    KeepOriginal,
    /// Transcode BC7 -> BC1 4-color opaque mode (50% VRAM savings).
    TranscodeToBc1Opaque {
        estimated_savings_bytes: u64,
        reason: TranscodeReason,
    },
    /// Transcode BC7 -> BC1 3-color + 1-bit punch-through alpha mode (50% VRAM savings).
    TranscodeToBc1PunchThrough {
        estimated_savings_bytes: u64,
        reason: TranscodeReason,
    },
}

impl TranscodeDecision {
    pub fn should_transcode(self) -> bool {
        !matches!(self, Self::KeepOriginal)
    }

    pub fn estimated_savings_bytes(self) -> u64 {
        match self {
            Self::KeepOriginal => 0,
            Self::TranscodeToBc1Opaque {
                estimated_savings_bytes,
                ..
            }
            | Self::TranscodeToBc1PunchThrough {
                estimated_savings_bytes,
                ..
            } => estimated_savings_bytes,
        }
    }
}

/// Policy deciding which BC7 textures are down-transcoded to BC1 on Pascal 4 GB.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TranscodePolicy {
    /// Minimum texture dimension (max of width/height) worth transcoding.
    pub min_dimension: u32,
    /// Distance in meters beyond which `EnvironmentAlbedo` BC7 textures transcode to BC1.
    pub environment_distance_threshold_m: f32,
    /// Always transcode `StaticProp`, `Decal`, `DistantLod`, and `Foliage` BC7 textures.
    pub transcode_props_and_decals: bool,
    /// Allow `EnvironmentAlbedo` transcoding at any distance when under VRAM Pressure/Critical.
    pub aggressive_under_pressure: bool,
}

impl TranscodePolicy {
    pub const fn pascal_4gb() -> Self {
        Self {
            min_dimension: 256,
            environment_distance_threshold_m: 35.0,
            transcode_props_and_decals: true,
            aggressive_under_pressure: true,
        }
    }

    /// Evaluate whether `desc` should be transcoded from BC7 to BC1 under `pressure`.
    pub fn evaluate(
        &self,
        desc: &TextureTranscodeDescriptor,
        pressure: PressureState,
    ) -> TranscodeDecision {
        if !desc.format.is_bc7() {
            return TranscodeDecision::KeepOriginal;
        }
        if desc.width.max(desc.height) < self.min_dimension {
            return TranscodeDecision::KeepOriginal;
        }

        // Never degrade hero characters, hero weapons, UI, or tangent-space normal maps.
        match desc.usage {
            TextureUsageClass::HeroCharacter
            | TextureUsageClass::HeroWeapon
            | TextureUsageClass::UiElement
            | TextureUsageClass::NormalMap => return TranscodeDecision::KeepOriginal,
            _ => {}
        }

        // Smooth alpha gradients cannot be faithfully represented in BC1.
        if desc.alpha == AlphaUsage::SmoothGradient {
            return TranscodeDecision::KeepOriginal;
        }

        let savings = estimate_bc7_to_bc1_savings_bytes(desc.width, desc.height, desc.mip_count);

        let reason = match desc.usage {
            TextureUsageClass::DistantLod => Some(TranscodeReason::DistantLodAsset),
            TextureUsageClass::StaticProp | TextureUsageClass::Decal
                if self.transcode_props_and_decals =>
            {
                Some(TranscodeReason::PropOrDecalDiet)
            }
            TextureUsageClass::Foliage if self.transcode_props_and_decals => {
                Some(TranscodeReason::FoliagePunchThroughDiet)
            }
            TextureUsageClass::EnvironmentAlbedo => {
                if desc.distance_meters >= self.environment_distance_threshold_m {
                    Some(TranscodeReason::EnvironmentDistanceThreshold)
                } else if self.aggressive_under_pressure && pressure >= PressureState::Pressure {
                    Some(TranscodeReason::VramPressureOverride)
                } else {
                    None
                }
            }
            _ if self.aggressive_under_pressure && pressure == PressureState::Critical => {
                Some(TranscodeReason::VramPressureOverride)
            }
            _ => None,
        };

        let Some(reason) = reason else {
            return TranscodeDecision::KeepOriginal;
        };

        match desc.alpha {
            AlphaUsage::Opaque => TranscodeDecision::TranscodeToBc1Opaque {
                estimated_savings_bytes: savings,
                reason,
            },
            AlphaUsage::PunchThrough => TranscodeDecision::TranscodeToBc1PunchThrough {
                estimated_savings_bytes: savings,
                reason,
            },
            AlphaUsage::SmoothGradient => TranscodeDecision::KeepOriginal,
        }
    }
}

impl Default for TranscodePolicy {
    fn default() -> Self {
        Self::pascal_4gb()
    }
}

/// Compute total byte size of a block-compressed mip chain (16 bytes/block for BC7, 8 for BC1).
pub fn estimate_bc_chain_bytes(width: u32, height: u32, mip_count: u32, bytes_per_block: u64) -> u64 {
    let mips = mip_count.max(1);
    let mut w = width.max(1);
    let mut h = height.max(1);
    let mut total = 0u64;

    for _ in 0..mips {
        let bx = (w as u64).div_ceil(4);
        let by = (h as u64).div_ceil(4);
        total += bx * by * bytes_per_block;
        if w == 1 && h == 1 {
            break;
        }
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }
    total
}

/// Estimate bytes saved when transcoding a BC7 mip chain (16 B/block) to BC1 (8 B/block).
pub fn estimate_bc7_to_bc1_savings_bytes(width: u32, height: u32, mip_count: u32) -> u64 {
    let bc7 = estimate_bc_chain_bytes(width, height, mip_count, 16);
    let bc1 = estimate_bc_chain_bytes(width, height, mip_count, 8);
    bc7.saturating_sub(bc1)
}

/// Pack an 8-bit RGB triple into RGB565 with rounding.
#[inline]
pub fn pack_rgb565(r: u8, g: u8, b: u8) -> u16 {
    let r5 = ((r as u32 * 31 + 127) / 255) as u16;
    let g6 = ((g as u32 * 63 + 127) / 255) as u16;
    let b5 = ((b as u32 * 31 + 127) / 255) as u16;
    (r5 << 11) | (g6 << 5) | b5
}

/// Unpack an RGB565 value back to 8-bit RGB using the standard bit-replication formula.
#[inline]
pub fn unpack_rgb565(c: u16) -> [u8; 3] {
    let r5 = ((c >> 11) & 0x1F) as u8;
    let g6 = ((c >> 5) & 0x3F) as u8;
    let b5 = (c & 0x1F) as u8;
    let r = (r5 << 3) | (r5 >> 2);
    let g = (g6 << 2) | (g6 >> 4);
    let b = (b5 << 3) | (b5 >> 2);
    [r, g, b]
}

#[inline]
fn color_dist_sq(a: [u8; 3], b: [u8; 3]) -> u32 {
    let dr = a[0] as i32 - b[0] as i32;
    let dg = a[1] as i32 - b[1] as i32;
    let db = a[2] as i32 - b[2] as i32;
    (dr * dr + dg * dg + db * db) as u32
}

/// Encode a 4x4 RGBA8 pixel block into an 8-byte BC1/DXT1 opaque block.
///
/// Uses bounding-box endpoint selection with 1/16th inset refinement, RGB565
/// quantization, 4-color palette reconstruction (`c0 > c1`), and 2-bit index packing.
pub fn encode_bc1_block(pixels: &[[u8; 4]; 16]) -> [u8; 8] {
    let mut min_rgb = [255u8; 3];
    let mut max_rgb = [0u8; 3];

    for px in pixels {
        for ch in 0..3 {
            if px[ch] < min_rgb[ch] {
                min_rgb[ch] = px[ch];
            }
            if px[ch] > max_rgb[ch] {
                max_rgb[ch] = px[ch];
            }
        }
    }

    // 1/16th bounding-box inset reduces outlier distortion on gradients.
    let mut c0_rgb = [0u8; 3];
    let mut c1_rgb = [0u8; 3];
    for ch in 0..3 {
        let inset = (max_rgb[ch] - min_rgb[ch]) >> 4;
        c0_rgb[ch] = max_rgb[ch].saturating_sub(inset);
        c1_rgb[ch] = min_rgb[ch].saturating_add(inset);
    }

    let mut c0 = pack_rgb565(c0_rgb[0], c0_rgb[1], c0_rgb[2]);
    let mut c1 = pack_rgb565(c1_rgb[0], c1_rgb[1], c1_rgb[2]);

    // Solid-color fast path: c0 == c1, all indices = 0 (decoded palette[0] == c0).
    if c0 == c1 {
        let lo = c0.to_le_bytes();
        return [lo[0], lo[1], lo[0], lo[1], 0, 0, 0, 0];
    }

    // Enforce c0 > c1 for 4-color opaque BC1 mode.
    if c0 < c1 {
        std::mem::swap(&mut c0, &mut c1);
    }

    let p0 = unpack_rgb565(c0);
    let p1 = unpack_rgb565(c1);
    let p2 = [
        ((2 * p0[0] as u16 + p1[0] as u16 + 1) / 3) as u8,
        ((2 * p0[1] as u16 + p1[1] as u16 + 1) / 3) as u8,
        ((2 * p0[2] as u16 + p1[2] as u16 + 1) / 3) as u8,
    ];
    let p3 = [
        ((p0[0] as u16 + 2 * p1[0] as u16 + 1) / 3) as u8,
        ((p0[1] as u16 + 2 * p1[1] as u16 + 1) / 3) as u8,
        ((p0[2] as u16 + 2 * p1[2] as u16 + 1) / 3) as u8,
    ];
    let palette = [p0, p1, p2, p3];

    let mut indices = 0u32;
    for (i, px) in pixels.iter().enumerate() {
        let rgb = [px[0], px[1], px[2]];
        let mut best_idx = 0u32;
        let mut best_err = u32::MAX;
        for (idx, &pal) in palette.iter().enumerate() {
            let err = color_dist_sq(rgb, pal);
            if err < best_err {
                best_err = err;
                best_idx = idx as u32;
            }
        }
        indices |= best_idx << (2 * i);
    }

    let c0_bytes = c0.to_le_bytes();
    let c1_bytes = c1.to_le_bytes();
    let idx_bytes = indices.to_le_bytes();
    [
        c0_bytes[0],
        c0_bytes[1],
        c1_bytes[0],
        c1_bytes[1],
        idx_bytes[0],
        idx_bytes[1],
        idx_bytes[2],
        idx_bytes[3],
    ]
}

/// Encode a 4x4 RGBA8 block using BC1 punch-through 1-bit alpha mode when any texel
/// has `alpha < alpha_threshold`, otherwise falling back to 4-color opaque mode.
pub fn encode_bc1_block_with_alpha(pixels: &[[u8; 4]; 16], alpha_threshold: u8) -> [u8; 8] {
    let has_transparent = pixels.iter().any(|p| p[3] < alpha_threshold);
    if !has_transparent {
        return encode_bc1_block(pixels);
    }

    let mut min_rgb = [255u8; 3];
    let mut max_rgb = [0u8; 3];
    let mut opaque_count = 0usize;

    for px in pixels {
        if px[3] >= alpha_threshold {
            opaque_count += 1;
            for ch in 0..3 {
                if px[ch] < min_rgb[ch] {
                    min_rgb[ch] = px[ch];
                }
                if px[ch] > max_rgb[ch] {
                    max_rgb[ch] = px[ch];
                }
            }
        }
    }

    if opaque_count == 0 {
        // Fully transparent block: c0 = 0, c1 = 0 (c0 <= c1), all indices = 3.
        return [0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF];
    }

    let mut c0 = pack_rgb565(min_rgb[0], min_rgb[1], min_rgb[2]);
    let mut c1 = pack_rgb565(max_rgb[0], max_rgb[1], max_rgb[2]);

    // Enforce c0 <= c1 for 3-color + transparent BC1 mode.
    if c0 > c1 {
        std::mem::swap(&mut c0, &mut c1);
    }

    let p0 = unpack_rgb565(c0);
    let p1 = unpack_rgb565(c1);
    let p2 = [
        ((p0[0] as u16 + p1[0] as u16) / 2) as u8,
        ((p0[1] as u16 + p1[1] as u16) / 2) as u8,
        ((p0[2] as u16 + p1[2] as u16) / 2) as u8,
    ];
    let palette = [p0, p1, p2];

    let mut indices = 0u32;
    for (i, px) in pixels.iter().enumerate() {
        let best_idx = if px[3] < alpha_threshold {
            3u32
        } else {
            let rgb = [px[0], px[1], px[2]];
            let mut best = 0u32;
            let mut best_err = u32::MAX;
            for (idx, &pal) in palette.iter().enumerate() {
                let err = color_dist_sq(rgb, pal);
                if err < best_err {
                    best_err = err;
                    best = idx as u32;
                }
            }
            best
        };
        indices |= best_idx << (2 * i);
    }

    let c0_bytes = c0.to_le_bytes();
    let c1_bytes = c1.to_le_bytes();
    let idx_bytes = indices.to_le_bytes();
    [
        c0_bytes[0],
        c0_bytes[1],
        c1_bytes[0],
        c1_bytes[1],
        idx_bytes[0],
        idx_bytes[1],
        idx_bytes[2],
        idx_bytes[3],
    ]
}

/// Decode an 8-byte BC1/DXT1 block back into 16 RGBA8 pixels (both opaque and punch-through modes).
pub fn decode_bc1_block(block: &[u8; 8]) -> [[u8; 4]; 16] {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let indices = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);

    let p0 = unpack_rgb565(c0);
    let p1 = unpack_rgb565(c1);

    let palette: [[u8; 4]; 4] = if c0 > c1 {
        let p2 = [
            ((2 * p0[0] as u16 + p1[0] as u16 + 1) / 3) as u8,
            ((2 * p0[1] as u16 + p1[1] as u16 + 1) / 3) as u8,
            ((2 * p0[2] as u16 + p1[2] as u16 + 1) / 3) as u8,
            255,
        ];
        let p3 = [
            ((p0[0] as u16 + 2 * p1[0] as u16 + 1) / 3) as u8,
            ((p0[1] as u16 + 2 * p1[1] as u16 + 1) / 3) as u8,
            ((p0[2] as u16 + 2 * p1[2] as u16 + 1) / 3) as u8,
            255,
        ];
        [
            [p0[0], p0[1], p0[2], 255],
            [p1[0], p1[1], p1[2], 255],
            p2,
            p3,
        ]
    } else {
        let p2 = [
            ((p0[0] as u16 + p1[0] as u16) / 2) as u8,
            ((p0[1] as u16 + p1[1] as u16) / 2) as u8,
            ((p0[2] as u16 + p1[2] as u16) / 2) as u8,
            255,
        ];
        [
            [p0[0], p0[1], p0[2], 255],
            [p1[0], p1[1], p1[2], 255],
            p2,
            [0, 0, 0, 0],
        ]
    };

    let mut out = [[0u8; 4]; 16];
    for (i, slot) in out.iter_mut().enumerate() {
        let idx = ((indices >> (2 * i)) & 0x3) as usize;
        *slot = palette[idx];
    }
    out
}

/// Encode an arbitrary-dimension RGBA8 image (`width * height * 4` bytes) into BC1 blocks.
/// Non-multiple-of-4 edges are clamped to the image boundary.
pub fn encode_bc1_image(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    assert!(
        width > 0 && height > 0,
        "encode_bc1_image requires non-zero dimensions"
    );
    assert_eq!(
        rgba.len(),
        (width as usize) * (height as usize) * 4,
        "RGBA buffer length mismatch"
    );

    let blocks_x = width.div_ceil(4);
    let blocks_y = height.div_ceil(4);
    let mut out = Vec::with_capacity((blocks_x as usize) * (blocks_y as usize) * 8);

    for by in 0..blocks_y {
        for bx in 0..blocks_x {
            let mut block_px = [[0u8; 4]; 16];
            for ty in 0..4u32 {
                let y = (by * 4 + ty).min(height - 1);
                for tx in 0..4u32 {
                    let x = (bx * 4 + tx).min(width - 1);
                    let offset = ((y * width + x) as usize) * 4;
                    block_px[(ty * 4 + tx) as usize] = [
                        rgba[offset],
                        rgba[offset + 1],
                        rgba[offset + 2],
                        rgba[offset + 3],
                    ];
                }
            }
            out.extend_from_slice(&encode_bc1_block(&block_px));
        }
    }

    out
}
