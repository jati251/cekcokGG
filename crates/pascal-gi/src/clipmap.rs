//! Sparse World-Space 3D Irradiance Clipmap (32x16x32 toroidal grid) with
//! Spherical Harmonics L1 RGB coefficients and amortized 1/8-slice updates.
//!
//! Supplies off-screen and far-field diffuse bounce lighting when 2.5D
//! Screen-Space Radiance Cascades miss screen geometry or hit backfaces.
//! Total probe storage is `32 * 16 * 32 = 16,384` probes x 48 bytes = **768 KiB**
//! of VRAM, fitting effortlessly within the GTX 1050 Ti 4 GB budget.

use core::f32::consts::PI;

/// Horizontal X probe resolution (must be power of two for toroidal wrapping).
pub const CLIPMAP_GRID_X: usize = 32;
/// Vertical Y probe resolution (must be power of two for toroidal wrapping).
pub const CLIPMAP_GRID_Y: usize = 16;
/// Horizontal Z probe resolution (must be power of two for toroidal wrapping).
pub const CLIPMAP_GRID_Z: usize = 32;
/// Total number of probes in the clipmap (`32 * 16 * 32 = 16,384`).
pub const CLIPMAP_PROBE_COUNT: usize = CLIPMAP_GRID_X * CLIPMAP_GRID_Y * CLIPMAP_GRID_Z;
/// Amortized update divisor (1/8 of the Z slices updated per frame = 4 Z-layers).
pub const CLIPMAP_UPDATE_SLICES: u32 = 8;

/// Real Spherical Harmonics L0/L1 basis constants.
const SH_C0: f32 = 0.282_094_8; // 1 / (2 * sqrt(pi))
const SH_C1: f32 = 0.488_602_5; // sqrt(3 / (4 * pi))
/// Lambertian cosine lobe convolution factors (`A0 = pi`, `A1 = 2*pi/3`).
const COSINE_A0: f32 = PI;
const COSINE_A1: f32 = (2.0 * PI) / 3.0;

/// GPU-aligned Spherical Harmonics L1 RGB coefficients for one irradiance probe (48 bytes).
///
/// Channel layout `[L0, L1y, L1z, L1x]` matches `struct ShL1Rgb` in
/// `shaders/pascal/sh_clipmap_update.hlsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ShL1Rgb {
    pub r: [f32; 4],
    pub g: [f32; 4],
    pub b: [f32; 4],
}

impl ShL1Rgb {
    /// Zero irradiance probe.
    pub const ZERO: Self = Self {
        r: [0.0; 4],
        g: [0.0; 4],
        b: [0.0; 4],
    };

    /// Creates an isotropic (ambient-only) L0 probe for uniform radiance `rgb`.
    pub fn from_ambient(rgb: [f32; 3]) -> Self {
        // Constant radiance L over sphere integrates to L * 4*pi * SH_C0 = L / SH_C0 * ...
        // Specifically: c0 = L * 2 * sqrt(pi) = L / SH_C0? Wait:
        // Integral over sphere of L * Y00 dOmega = L * SH_C0 * 4*pi.
        // Evaluating irradiance: A0 * c0 * Y00 = pi * (L * SH_C0 * 4*pi) * SH_C0 = pi * L.
        // So storing `c0 = L / SH_C0` gives irradiance = `A0 * (L / SH_C0) * SH_C0 = pi * L`,
        // or normalized diffuse irradiance `L` when dividing by `pi`.
        // We store radiance-normalized SH where `evaluate_irradiance` returns diffuse
        // irradiance / pi (i.e. outgoing Lambertian factor directly), so constant L
        // evaluates to `L`: c0 = L / SH_C0.
        let inv_c0 = 1.0 / SH_C0;
        Self {
            r: [rgb[0].max(0.0) * inv_c0, 0.0, 0.0, 0.0],
            g: [rgb[1].max(0.0) * inv_c0, 0.0, 0.0, 0.0],
            b: [rgb[2].max(0.0) * inv_c0, 0.0, 0.0, 0.0],
        }
    }

    /// Projects a directional light arriving from unit vector `dir` with
    /// radiance `rgb` into L1 Spherical Harmonics.
    pub fn from_directional_light(dir: [f32; 3], rgb: [f32; 3]) -> Self {
        let d = normalize3(dir);
        let basis = [SH_C0, SH_C1 * d[1], SH_C1 * d[2], SH_C1 * d[0]];
        let scale = 4.0 * PI;
        Self {
            r: [
                rgb[0].max(0.0) * basis[0] * scale,
                rgb[0].max(0.0) * basis[1] * scale,
                rgb[0].max(0.0) * basis[2] * scale,
                rgb[0].max(0.0) * basis[3] * scale,
            ],
            g: [
                rgb[1].max(0.0) * basis[0] * scale,
                rgb[1].max(0.0) * basis[1] * scale,
                rgb[1].max(0.0) * basis[2] * scale,
                rgb[1].max(0.0) * basis[3] * scale,
            ],
            b: [
                rgb[2].max(0.0) * basis[0] * scale,
                rgb[2].max(0.0) * basis[1] * scale,
                rgb[2].max(0.0) * basis[2] * scale,
                rgb[2].max(0.0) * basis[3] * scale,
            ],
        }
    }

    /// Linearly interpolates between two L1 SH probes.
    #[inline]
    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        let w1 = t.clamp(0.0, 1.0);
        let w0 = 1.0 - w1;
        let mix = |a: [f32; 4], b: [f32; 4]| {
            [
                a[0] * w0 + b[0] * w1,
                a[1] * w0 + b[1] * w1,
                a[2] * w0 + b[2] * w1,
                a[3] * w0 + b[3] * w1,
            ]
        };
        Self {
            r: mix(self.r, other.r),
            g: mix(self.g, other.g),
            b: mix(self.b, other.b),
        }
    }

    /// Adds `other * scale` into `self`.
    #[inline]
    pub fn add_scaled(&mut self, other: &Self, scale: f32) {
        for i in 0..4 {
            self.r[i] += other.r[i] * scale;
            self.g[i] += other.g[i] * scale;
            self.b[i] += other.b[i] * scale;
        }
    }

    /// Evaluates Lambertian diffuse irradiance (divided by `pi`) along `normal`,
    /// clamped non-negative to avoid L1 ringing artifacts.
    #[inline]
    pub fn evaluate_irradiance(&self, normal: [f32; 3]) -> [f32; 3] {
        let n = normalize3(normal);
        let k0 = (COSINE_A0 / PI) * SH_C0;
        let k1 = (COSINE_A1 / PI) * SH_C1;
        let w = [k0, k1 * n[1], k1 * n[2], k1 * n[0]];

        let eval = |c: [f32; 4]| (c[0] * w[0] + c[1] * w[1] + c[2] * w[2] + c[3] * w[3]).max(0.0);
        [eval(self.r), eval(self.g), eval(self.b)]
    }
}

/// Amortized per-frame 1/8-slice update descriptor for `sh_clipmap_update.hlsl`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SliceUpdateBatch {
    /// Active slice index in `0..8`.
    pub slice_index: u32,
    /// Starting local Z index inside `[0, 32)`.
    pub z_start: u32,
    /// Number of Z layers to update this frame (`4` for 32 / 8).
    pub z_count: u32,
    /// Total probes updated in this batch (`32 * 16 * 4 = 2048`).
    pub probe_count: u32,
    /// World-space integer origin cell of the clipmap for this frame.
    pub origin_cell: [i32; 3],
}

/// Sparse world-space 3D toroidal irradiance clipmap (`32 x 16 x 32` SH L1 probes).
#[derive(Debug, Clone)]
pub struct IrradianceClipmap {
    voxel_size: f32,
    origin_cell: [i32; 3],
    probes: Vec<ShL1Rgb>,
    amortized_slice_cursor: u32,
    fallback_ambient: [f32; 3],
}

impl Default for IrradianceClipmap {
    fn default() -> Self {
        Self::new(2.0)
    }
}

impl IrradianceClipmap {
    /// Creates a new `32 x 16 x 32` clipmap with `voxel_size` meters per cell.
    /// Default `2.0 m` covers a `64 m x 32 m x 64 m` volume around the camera.
    pub fn new(voxel_size: f32) -> Self {
        Self {
            voxel_size: voxel_size.max(0.25),
            origin_cell: [0, 0, 0],
            probes: vec![ShL1Rgb::ZERO; CLIPMAP_PROBE_COUNT],
            amortized_slice_cursor: 0,
            fallback_ambient: [0.08, 0.09, 0.11],
        }
    }

    /// Cell spacing in world meters.
    #[inline]
    pub fn voxel_size(&self) -> f32 {
        self.voxel_size
    }

    /// Integer world-cell coordinate of the clipmap's minimum corner `(0, 0, 0)`.
    #[inline]
    pub fn origin_cell(&self) -> [i32; 3] {
        self.origin_cell
    }

    /// Sets the out-of-bounds ambient fallback radiance.
    pub fn set_fallback_ambient(&mut self, rgb: [f32; 3]) {
        self.fallback_ambient = [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)];
    }

    /// VRAM footprint of the probe buffer in bytes (`16,384 * 48 = 786,432` bytes).
    #[inline]
    pub fn vram_footprint_bytes(&self) -> usize {
        self.probes.len() * core::mem::size_of::<ShL1Rgb>()
    }

    /// Maps an integer world cell `(cx, cy, cz)` to its toroidal flat buffer index.
    #[inline]
    pub fn world_to_toroidal_index(cell: [i32; 3]) -> usize {
        let tx = cell[0].rem_euclid(CLIPMAP_GRID_X as i32) as usize;
        let ty = cell[1].rem_euclid(CLIPMAP_GRID_Y as i32) as usize;
        let tz = cell[2].rem_euclid(CLIPMAP_GRID_Z as i32) as usize;
        (tz * CLIPMAP_GRID_Y + ty) * CLIPMAP_GRID_X + tx
    }

    /// Converts a world-space cell coordinate to its world-space probe center.
    #[inline]
    pub fn cell_to_world_pos(&self, cell: [i32; 3]) -> [f32; 3] {
        [
            (cell[0] as f32 + 0.5) * self.voxel_size,
            (cell[1] as f32 + 0.5) * self.voxel_size,
            (cell[2] as f32 + 0.5) * self.voxel_size,
        ]
    }

    /// Recenters the clipmap around `camera_world_pos` in integer cell steps,
    /// invalidating only the newly exposed toroidal boundary slices so existing
    /// interior probes remain warm with zero reallocation or copying.
    ///
    /// Returns the integer cell delta `(dx, dy, dz)` moved.
    pub fn recenter(&mut self, camera_world_pos: [f32; 3]) -> [i32; 3] {
        let target_origin = [
            (camera_world_pos[0] / self.voxel_size).floor() as i32 - (CLIPMAP_GRID_X as i32 / 2),
            (camera_world_pos[1] / self.voxel_size).floor() as i32 - (CLIPMAP_GRID_Y as i32 / 2),
            (camera_world_pos[2] / self.voxel_size).floor() as i32 - (CLIPMAP_GRID_Z as i32 / 2),
        ];

        let delta = [
            target_origin[0] - self.origin_cell[0],
            target_origin[1] - self.origin_cell[1],
            target_origin[2] - self.origin_cell[2],
        ];
        if delta == [0, 0, 0] {
            return delta;
        }

        // If camera teleported farther than the entire clipmap, clear everything.
        if (delta[0].unsigned_abs() as usize) >= CLIPMAP_GRID_X
            || (delta[1].unsigned_abs() as usize) >= CLIPMAP_GRID_Y
            || (delta[2].unsigned_abs() as usize) >= CLIPMAP_GRID_Z
        {
            self.probes.fill(ShL1Rgb::ZERO);
            self.origin_cell = target_origin;
            return delta;
        }

        let old_origin = self.origin_cell;
        self.origin_cell = target_origin;

        // Clear newly exposed X slabs
        if delta[0] != 0 {
            let x_range = if delta[0] > 0 {
                (old_origin[0] + CLIPMAP_GRID_X as i32)..(target_origin[0] + CLIPMAP_GRID_X as i32)
            } else {
                target_origin[0]..old_origin[0]
            };
            for cx in x_range {
                for dy in 0..CLIPMAP_GRID_Y as i32 {
                    for dz in 0..CLIPMAP_GRID_Z as i32 {
                        let idx = Self::world_to_toroidal_index([
                            cx,
                            target_origin[1] + dy,
                            target_origin[2] + dz,
                        ]);
                        self.probes[idx] = ShL1Rgb::ZERO;
                    }
                }
            }
        }

        // Clear newly exposed Y slabs
        if delta[1] != 0 {
            let y_range = if delta[1] > 0 {
                (old_origin[1] + CLIPMAP_GRID_Y as i32)..(target_origin[1] + CLIPMAP_GRID_Y as i32)
            } else {
                target_origin[1]..old_origin[1]
            };
            for cy in y_range {
                for dx in 0..CLIPMAP_GRID_X as i32 {
                    for dz in 0..CLIPMAP_GRID_Z as i32 {
                        let idx = Self::world_to_toroidal_index([
                            target_origin[0] + dx,
                            cy,
                            target_origin[2] + dz,
                        ]);
                        self.probes[idx] = ShL1Rgb::ZERO;
                    }
                }
            }
        }

        // Clear newly exposed Z slabs
        if delta[2] != 0 {
            let z_range = if delta[2] > 0 {
                (old_origin[2] + CLIPMAP_GRID_Z as i32)..(target_origin[2] + CLIPMAP_GRID_Z as i32)
            } else {
                target_origin[2]..old_origin[2]
            };
            for cz in z_range {
                for dx in 0..CLIPMAP_GRID_X as i32 {
                    for dy in 0..CLIPMAP_GRID_Y as i32 {
                        let idx = Self::world_to_toroidal_index([
                            target_origin[0] + dx,
                            target_origin[1] + dy,
                            cz,
                        ]);
                        self.probes[idx] = ShL1Rgb::ZERO;
                    }
                }
            }
        }

        delta
    }

    /// Advances the amortized 1/8-slice update scheduler and returns the slice
    /// batch to dispatch in `sh_clipmap_update.hlsl` for the current frame.
    pub fn next_amortized_slice(&mut self) -> SliceUpdateBatch {
        let slice_index = self.amortized_slice_cursor % CLIPMAP_UPDATE_SLICES;
        self.amortized_slice_cursor = (slice_index + 1) % CLIPMAP_UPDATE_SLICES;

        let z_count = (CLIPMAP_GRID_Z as u32) / CLIPMAP_UPDATE_SLICES;
        let z_start = slice_index * z_count;
        let probe_count = (CLIPMAP_GRID_X as u32) * (CLIPMAP_GRID_Y as u32) * z_count;

        SliceUpdateBatch {
            slice_index,
            z_start,
            z_count,
            probe_count,
            origin_cell: self.origin_cell,
        }
    }

    /// Writes an SH probe at integer world cell `cell`.
    #[inline]
    pub fn set_probe(&mut self, cell: [i32; 3], sh: ShL1Rgb) {
        let idx = Self::world_to_toroidal_index(cell);
        self.probes[idx] = sh;
    }

    /// Reads the SH probe at integer world cell `cell`.
    #[inline]
    pub fn get_probe(&self, cell: [i32; 3]) -> ShL1Rgb {
        let idx = Self::world_to_toroidal_index(cell);
        self.probes[idx]
    }

    /// Fills every probe in the clipmap with `sh`.
    pub fn fill(&mut self, sh: ShL1Rgb) {
        self.probes.fill(sh);
    }

    /// Returns `true` if `world_pos` lies inside the active clipmap bounds.
    pub fn contains_world_pos(&self, world_pos: [f32; 3]) -> bool {
        let min_x = self.origin_cell[0] as f32 * self.voxel_size;
        let min_y = self.origin_cell[1] as f32 * self.voxel_size;
        let min_z = self.origin_cell[2] as f32 * self.voxel_size;
        let max_x = (self.origin_cell[0] + CLIPMAP_GRID_X as i32) as f32 * self.voxel_size;
        let max_y = (self.origin_cell[1] + CLIPMAP_GRID_Y as i32) as f32 * self.voxel_size;
        let max_z = (self.origin_cell[2] + CLIPMAP_GRID_Z as i32) as f32 * self.voxel_size;

        world_pos[0] >= min_x
            && world_pos[0] <= max_x
            && world_pos[1] >= min_y
            && world_pos[1] <= max_y
            && world_pos[2] >= min_z
            && world_pos[2] <= max_z
    }

    /// Trilinearly interpolates the 8 surrounding toroidal SH probes at
    /// `world_pos` and evaluates diffuse irradiance along `normal`.
    ///
    /// Returns `fallback_ambient` if `world_pos` is outside the clipmap volume.
    pub fn sample_trilinear(&self, world_pos: [f32; 3], normal: [f32; 3]) -> [f32; 3] {
        if !self.contains_world_pos(world_pos) {
            return self.fallback_ambient;
        }

        // Probe centers sit at `(cell + 0.5) * voxel_size`.
        let gx = (world_pos[0] / self.voxel_size) - 0.5;
        let gy = (world_pos[1] / self.voxel_size) - 0.5;
        let gz = (world_pos[2] / self.voxel_size) - 0.5;

        let x0 = gx.floor() as i32;
        let y0 = gy.floor() as i32;
        let z0 = gz.floor() as i32;

        let fx = (gx - x0 as f32).clamp(0.0, 1.0);
        let fy = (gy - y0 as f32).clamp(0.0, 1.0);
        let fz = (gz - z0 as f32).clamp(0.0, 1.0);

        let clamp_cell = |c: [i32; 3]| -> [i32; 3] {
            [
                c[0].clamp(self.origin_cell[0], self.origin_cell[0] + CLIPMAP_GRID_X as i32 - 1),
                c[1].clamp(self.origin_cell[1], self.origin_cell[1] + CLIPMAP_GRID_Y as i32 - 1),
                c[2].clamp(self.origin_cell[2], self.origin_cell[2] + CLIPMAP_GRID_Z as i32 - 1),
            ]
        };

        let c000 = self.get_probe(clamp_cell([x0, y0, z0]));
        let c100 = self.get_probe(clamp_cell([x0 + 1, y0, z0]));
        let c010 = self.get_probe(clamp_cell([x0, y0 + 1, z0]));
        let c110 = self.get_probe(clamp_cell([x0 + 1, y0 + 1, z0]));
        let c001 = self.get_probe(clamp_cell([x0, y0, z0 + 1]));
        let c101 = self.get_probe(clamp_cell([x0 + 1, y0, z0 + 1]));
        let c011 = self.get_probe(clamp_cell([x0, y0 + 1, z0 + 1]));
        let c111 = self.get_probe(clamp_cell([x0 + 1, y0 + 1, z0 + 1]));

        let c00 = c000.lerp(&c100, fx);
        let c10 = c010.lerp(&c110, fx);
        let c01 = c001.lerp(&c101, fx);
        let c11 = c011.lerp(&c111, fx);

        let c0 = c00.lerp(&c10, fy);
        let c1 = c01.lerp(&c11, fy);

        let sh = c0.lerp(&c1, fz);
        sh.evaluate_irradiance(normal)
    }
}

#[inline]
fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let len_sq = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if len_sq > 1e-12 {
        let inv = len_sq.sqrt().recip();
        [v[0] * inv, v[1] * inv, v[2] * inv]
    } else {
        [0.0, 1.0, 0.0]
    }
}
