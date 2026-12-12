//! Two-Phase Frustum + Backface Cone + Hi-Z Occlusion Culler for Pascal GP107.
//!
//! Emulates the culling responsibilities of Amplification/Mesh Shaders in pure
//! FP32 compute using a two-phase Hi-Z occlusion pipeline:
//! - **Phase 1**: Frustum + backface normal-cone + previous-frame Hi-Z test.
//!   Visible meshlets emit indirect draws immediately; Hi-Z-occluded meshlets
//!   are recorded as Phase-2 candidates.
//! - **Phase 2**: Re-tests Phase-1 occluded candidates against the freshly built
//!   current-frame Hi-Z pyramid so newly disoccluded geometry is drawn in the
//!   same frame without 1-frame popping.

/// Flag bit indicating a meshlet is double-sided or has an invalid normal cone
/// and must skip backface cone culling.
pub const MESHLET_FLAG_DOUBLE_SIDED: u32 = 1 << 0;

/// GPU-aligned bounding volume and normal cone for a single meshlet (48 bytes).
///
/// Layout matches `struct MeshletBounds` in `shaders/pascal/meshlet_cull_expand.hlsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeshletBounds {
    /// Bounding sphere center in world space.
    pub center: [f32; 3],
    /// Bounding sphere radius in world units.
    pub radius: f32,
    /// Normal cone apex in world space.
    pub cone_apex: [f32; 3],
    /// Backface cone cutoff (`sin(half_angle)`). Values `>= 1.0` disable cone culling.
    pub cone_cutoff: f32,
    /// Normalized normal cone axis in world space.
    pub cone_axis: [f32; 3],
    /// Bitflags (see [`MESHLET_FLAG_DOUBLE_SIDED`]).
    pub flags: u32,
}

impl MeshletBounds {
    /// Creates a new meshlet bound with an explicit normal cone.
    pub fn new(
        center: [f32; 3],
        radius: f32,
        cone_apex: [f32; 3],
        cone_axis: [f32; 3],
        cone_cutoff: f32,
        flags: u32,
    ) -> Self {
        Self {
            center,
            radius,
            cone_apex,
            cone_cutoff,
            cone_axis: normalize3(cone_axis),
            flags,
        }
    }

    /// Creates a sphere-only bound with backface cone culling disabled.
    pub fn sphere_only(center: [f32; 3], radius: f32) -> Self {
        Self {
            center,
            radius,
            cone_apex: center,
            cone_cutoff: 1.0,
            cone_axis: [0.0, 1.0, 0.0],
            flags: MESHLET_FLAG_DOUBLE_SIDED,
        }
    }

    /// Returns `true` if backface cone culling is disabled for this meshlet.
    #[inline]
    pub fn is_double_sided(&self) -> bool {
        (self.flags & MESHLET_FLAG_DOUBLE_SIDED) != 0 || self.cone_cutoff >= 1.0
    }
}

/// Six normalized inward-facing frustum planes `(nx, ny, nz, d)`.
///
/// A point `p` is inside plane `i` when `dot(n_i, p) + d_i >= 0`.
/// Order: `[Left, Right, Bottom, Top, Near, Far]`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrustumPlanes {
    pub planes: [[f32; 4]; 6],
}

impl FrustumPlanes {
    /// Extracts normalized inward-facing frustum planes from a row-major
    /// `view_proj` matrix using the Gribb-Hartmann method (D3D clip Z in `[0, 1]`).
    ///
    /// Convention: clip position is computed as `col_j = dot(row_j, [x, y, z, 1])`,
    /// i.e. `clip = vp * world_pos` where `vp[row][col]`.
    pub fn from_view_proj(vp: [[f32; 4]; 4]) -> Self {
        let r0 = vp[0];
        let r1 = vp[1];
        let r2 = vp[2];
        let r3 = vp[3];

        let raw = [
            // Left:   w + x >= 0
            [r3[0] + r0[0], r3[1] + r0[1], r3[2] + r0[2], r3[3] + r0[3]],
            // Right:  w - x >= 0
            [r3[0] - r0[0], r3[1] - r0[1], r3[2] - r0[2], r3[3] - r0[3]],
            // Bottom: w + y >= 0
            [r3[0] + r1[0], r3[1] + r1[1], r3[2] + r1[2], r3[3] + r1[3]],
            // Top:    w - y >= 0
            [r3[0] - r1[0], r3[1] - r1[1], r3[2] - r1[2], r3[3] - r1[3]],
            // Near:   z >= 0 (D3D12 [0, 1] clip depth)
            [r2[0], r2[1], r2[2], r2[3]],
            // Far:    w - z >= 0
            [r3[0] - r2[0], r3[1] - r2[1], r3[2] - r2[2], r3[3] - r2[3]],
        ];

        let mut planes = [[0.0f32; 4]; 6];
        for (dst, p) in planes.iter_mut().zip(raw.iter()) {
            *dst = normalize_plane(*p);
        }
        Self { planes }
    }

    /// Returns `true` if the bounding sphere intersects or is inside the frustum.
    #[inline]
    pub fn intersects_sphere(&self, center: [f32; 3], radius: f32) -> bool {
        let r = radius.max(0.0);
        for p in &self.planes {
            let dist = p[0] * center[0] + p[1] * center[1] + p[2] * center[2] + p[3];
            if dist < -r {
                return false;
            }
        }
        true
    }
}

/// Hierarchical-Z (Hi-Z) depth mip pyramid for conservative occlusion culling.
#[derive(Debug, Clone)]
pub struct HiZPyramid {
    width: u32,
    height: u32,
    reversed_z: bool,
    mips: Vec<Vec<f32>>,
}

impl HiZPyramid {
    /// Builds a complete conservative Hi-Z mip chain from mip-0 depth values.
    ///
    /// - When `reversed_z == true` (near = 1.0, far = 0.0), each mip stores the
    ///   **minimum** (furthest) depth in its 2x2 footprint.
    /// - When `reversed_z == false` (near = 0.0, far = 1.0), each mip stores the
    ///   **maximum** (furthest) depth in its 2x2 footprint.
    pub fn build(width: u32, height: u32, mip0: Vec<f32>, reversed_z: bool) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        assert_eq!(
            mip0.len(),
            (w as usize) * (h as usize),
            "HiZPyramid mip0 length must equal width * height"
        );

        let mut mips = vec![mip0];
        let mut cur_w = w;
        let mut cur_h = h;

        while cur_w > 1 || cur_h > 1 {
            let next_w = (cur_w / 2).max(1);
            let next_h = (cur_h / 2).max(1);
            let prev = mips.last().expect("mip0 present");
            let mut next = vec![0.0f32; (next_w as usize) * (next_h as usize)];

            for y in 0..next_h {
                for x in 0..next_w {
                    let x0 = (x * 2).min(cur_w - 1);
                    let x1 = (x * 2 + 1).min(cur_w - 1);
                    let y0 = (y * 2).min(cur_h - 1);
                    let y1 = (y * 2 + 1).min(cur_h - 1);

                    let d00 = prev[(y0 * cur_w + x0) as usize];
                    let d10 = prev[(y0 * cur_w + x1) as usize];
                    let d01 = prev[(y1 * cur_w + x0) as usize];
                    let d11 = prev[(y1 * cur_w + x1) as usize];

                    let mut combined = if reversed_z {
                        d00.min(d10).min(d01).min(d11)
                    } else {
                        d00.max(d10).max(d01).max(d11)
                    };

                    // Handle odd-sized mip dimensions conservatively.
                    if (cur_w & 1) == 1 && x == next_w - 1 {
                        let x2 = cur_w - 1;
                        let e0 = prev[(y0 * cur_w + x2) as usize];
                        let e1 = prev[(y1 * cur_w + x2) as usize];
                        combined = if reversed_z {
                            combined.min(e0).min(e1)
                        } else {
                            combined.max(e0).max(e1)
                        };
                    }
                    if (cur_h & 1) == 1 && y == next_h - 1 {
                        let y2 = cur_h - 1;
                        let e0 = prev[(y2 * cur_w + x0) as usize];
                        let e1 = prev[(y2 * cur_w + x1) as usize];
                        combined = if reversed_z {
                            combined.min(e0).min(e1)
                        } else {
                            combined.max(e0).max(e1)
                        };
                    }

                    next[(y * next_w + x) as usize] = combined;
                }
            }

            mips.push(next);
            cur_w = next_w;
            cur_h = next_h;
        }

        Self {
            width: w,
            height: h,
            reversed_z,
            mips,
        }
    }

    /// Creates a uniform-depth Hi-Z pyramid (useful for tests or clear frames).
    pub fn filled(width: u32, height: u32, depth: f32, reversed_z: bool) -> Self {
        let len = (width.max(1) as usize) * (height.max(1) as usize);
        Self::build(width, height, vec![depth; len], reversed_z)
    }

    /// Base mip width in texels.
    #[inline]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Base mip height in texels.
    #[inline]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Number of mip levels in the pyramid.
    #[inline]
    pub fn mip_count(&self) -> usize {
        self.mips.len()
    }

    /// Whether this pyramid uses reversed-Z depth (`near = 1.0, far = 0.0`).
    #[inline]
    pub fn is_reversed_z(&self) -> bool {
        self.reversed_z
    }

    /// Dimensions `(w, h)` of a specific mip level.
    #[inline]
    pub fn mip_dimensions(&self, mip: usize) -> (u32, u32) {
        let shift = mip.min(31) as u32;
        ((self.width >> shift).max(1), (self.height >> shift).max(1))
    }

    /// Samples a single texel from `mip` with clamped coordinates.
    #[inline]
    pub fn sample_texel(&self, mip: usize, x: u32, y: u32) -> f32 {
        let m = mip.min(self.mips.len() - 1);
        let (mw, mh) = self.mip_dimensions(m);
        let cx = x.min(mw - 1);
        let cy = y.min(mh - 1);
        self.mips[m][(cy * mw + cx) as usize]
    }

    /// Conservatively samples the occluder depth covering UV rect `[min_uv, max_uv]`.
    pub fn sample_rect_depth(&self, min_uv: [f32; 2], max_uv: [f32; 2]) -> f32 {
        let u0 = min_uv[0].clamp(0.0, 1.0);
        let v0 = min_uv[1].clamp(0.0, 1.0);
        let u1 = max_uv[0].clamp(0.0, 1.0);
        let v1 = max_uv[1].clamp(0.0, 1.0);

        let rect_w = ((u1 - u0) * self.width as f32).max(1.0);
        let rect_h = ((v1 - v0) * self.height as f32).max(1.0);
        let max_dim = rect_w.max(rect_h);
        let mip = (max_dim.log2().ceil().max(0.0) as usize).min(self.mips.len() - 1);

        let (mw, mh) = self.mip_dimensions(mip);
        let x0 = ((u0 * mw as f32).floor() as u32).min(mw - 1);
        let y0 = ((v0 * mh as f32).floor() as u32).min(mh - 1);
        let x1 = ((u1 * mw as f32).floor() as u32).min(mw - 1);
        let y1 = ((v1 * mh as f32).floor() as u32).min(mh - 1);

        let d00 = self.sample_texel(mip, x0, y0);
        let d10 = self.sample_texel(mip, x1, y0);
        let d01 = self.sample_texel(mip, x0, y1);
        let d11 = self.sample_texel(mip, x1, y1);

        if self.reversed_z {
            d00.min(d10).min(d01).min(d11)
        } else {
            d00.max(d10).max(d01).max(d11)
        }
    }

    /// Returns `true` if a meshlet with screen-space rect `[min_uv, max_uv]` and
    /// closest depth `closest_depth` is fully occluded behind the Hi-Z surface.
    pub fn is_occluded(
        &self,
        min_uv: [f32; 2],
        max_uv: [f32; 2],
        closest_depth: f32,
        depth_bias: f32,
    ) -> bool {
        let hiz_depth = self.sample_rect_depth(min_uv, max_uv);
        if self.reversed_z {
            // Closer = larger depth. Occluded when meshlet's closest depth is
            // strictly behind (smaller than) the furthest Hi-Z depth in its rect.
            closest_depth + depth_bias < hiz_depth
        } else {
            // Closer = smaller depth. Occluded when meshlet's closest depth is
            // strictly behind (larger than) the furthest Hi-Z depth in its rect.
            closest_depth - depth_bias > hiz_depth
        }
    }
}

/// Which pass of the two-phase Hi-Z occlusion pipeline is executing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CullPhase {
    /// Phase 1: cull all meshlets using previous-frame Hi-Z.
    Phase1PrevHiZ,
    /// Phase 2: re-test Phase-1 Hi-Z-occluded candidates using current-frame Hi-Z.
    Phase2CurrentHiZ,
}

/// Reason a meshlet was accepted or rejected by [`MeshletCuller`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CullDecision {
    Visible,
    FrustumCulled,
    BackfaceConeCulled,
    HiZOccluded,
}

/// Output of a single culling pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CullPassResult {
    /// Indices of meshlets that passed culling and should be expanded/drawn.
    pub visible_indices: Vec<u32>,
    /// Indices of meshlets rejected only by Phase-1 Hi-Z, to be re-tested in Phase 2.
    pub phase2_candidates: Vec<u32>,
    pub total_tested: u32,
    pub frustum_culled: u32,
    pub cone_culled: u32,
    pub hiz_culled: u32,
}

/// Two-phase Frustum + Backface Cone + Hi-Z occlusion culler.
#[derive(Debug, Clone)]
pub struct MeshletCuller {
    pub enable_frustum_cull: bool,
    pub enable_cone_cull: bool,
    pub enable_hiz_cull: bool,
    pub reversed_z: bool,
    pub hiz_depth_bias: f32,
}

impl Default for MeshletCuller {
    fn default() -> Self {
        Self {
            enable_frustum_cull: true,
            enable_cone_cull: true,
            enable_hiz_cull: true,
            reversed_z: true,
            hiz_depth_bias: 1e-4,
        }
    }
}

impl MeshletCuller {
    /// Creates a culler configured for Pascal GP107 with reversed-Z depth.
    pub fn pascal_default() -> Self {
        Self::default()
    }

    /// Evaluates the normal-cone backface test.
    ///
    /// Returns `true` if every triangle in the meshlet faces away from `camera_pos`.
    #[inline]
    pub fn is_backface_cone_culled(&self, bounds: &MeshletBounds, camera_pos: [f32; 3]) -> bool {
        if !self.enable_cone_cull || bounds.is_double_sided() {
            return false;
        }
        let view = [
            bounds.cone_apex[0] - camera_pos[0],
            bounds.cone_apex[1] - camera_pos[1],
            bounds.cone_apex[2] - camera_pos[2],
        ];
        let len_sq = dot3(view, view);
        if len_sq <= 1e-12 {
            // Camera is at the cone apex; keep visible conservatively.
            return false;
        }
        let inv_len = len_sq.sqrt().recip();
        let d = dot3(view, bounds.cone_axis) * inv_len;
        d >= bounds.cone_cutoff
    }

    /// Projects a world-space bounding sphere through `view_proj` to screen UV
    /// bounds `[min_uv, max_uv]` and its conservative closest clip depth.
    ///
    /// Returns `None` if the sphere crosses the camera/near plane (conservatively visible).
    pub fn project_sphere_to_screen(
        &self,
        center: [f32; 3],
        radius: f32,
        view_proj: [[f32; 4]; 4],
    ) -> Option<([f32; 2], [f32; 2], f32)> {
        let r = radius.max(0.0);
        let clip_c = mul_mat4_vec4(view_proj, [center[0], center[1], center[2], 1.0]);
        if clip_c[3] <= 1e-4 {
            return None;
        }

        // Conservative 8-corner AABB projection around the sphere.
        let mut min_ndc_x = f32::INFINITY;
        let mut min_ndc_y = f32::INFINITY;
        let mut max_ndc_x = f32::NEG_INFINITY;
        let mut max_ndc_y = f32::NEG_INFINITY;
        let mut closest_z = if self.reversed_z {
            f32::NEG_INFINITY
        } else {
            f32::INFINITY
        };

        for sx in [-1.0f32, 1.0] {
            for sy in [-1.0f32, 1.0] {
                for sz in [-1.0f32, 1.0] {
                    let p = [
                        center[0] + sx * r,
                        center[1] + sy * r,
                        center[2] + sz * r,
                        1.0,
                    ];
                    let c = mul_mat4_vec4(view_proj, p);
                    if c[3] <= 1e-4 {
                        return None;
                    }
                    let inv_w = 1.0 / c[3];
                    let nx = c[0] * inv_w;
                    let ny = c[1] * inv_w;
                    let nz = (c[2] * inv_w).clamp(0.0, 1.0);

                    min_ndc_x = min_ndc_x.min(nx);
                    min_ndc_y = min_ndc_y.min(ny);
                    max_ndc_x = max_ndc_x.max(nx);
                    max_ndc_y = max_ndc_y.max(ny);
                    closest_z = if self.reversed_z {
                        closest_z.max(nz)
                    } else {
                        closest_z.min(nz)
                    };
                }
            }
        }

        // Convert NDC [-1, 1] (Y-up) to D3D UV [0, 1] (Y-down).
        let min_u = (min_ndc_x * 0.5 + 0.5).clamp(0.0, 1.0);
        let max_u = (max_ndc_x * 0.5 + 0.5).clamp(0.0, 1.0);
        let min_v = (0.5 - max_ndc_y * 0.5).clamp(0.0, 1.0);
        let max_v = (0.5 - min_ndc_y * 0.5).clamp(0.0, 1.0);

        Some(([min_u, min_v], [max_u, max_v], closest_z))
    }

    /// Evaluates a single meshlet against frustum, backface cone, and optional Hi-Z.
    pub fn evaluate_meshlet(
        &self,
        bounds: &MeshletBounds,
        frustum: &FrustumPlanes,
        view_proj: [[f32; 4]; 4],
        camera_pos: [f32; 3],
        hiz: Option<&HiZPyramid>,
    ) -> CullDecision {
        if self.enable_frustum_cull && !frustum.intersects_sphere(bounds.center, bounds.radius) {
            return CullDecision::FrustumCulled;
        }
        if self.is_backface_cone_culled(bounds, camera_pos) {
            return CullDecision::BackfaceConeCulled;
        }
        if self.enable_hiz_cull
            && let Some(pyramid) = hiz
            && let Some((min_uv, max_uv, closest_z)) =
                self.project_sphere_to_screen(bounds.center, bounds.radius, view_proj)
            && pyramid.is_occluded(min_uv, max_uv, closest_z, self.hiz_depth_bias)
        {
            return CullDecision::HiZOccluded;
        }
        CullDecision::Visible
    }

    /// Executes Phase 1 culling over all meshlets using the previous-frame Hi-Z.
    pub fn cull_phase1(
        &self,
        meshlets: &[MeshletBounds],
        frustum: &FrustumPlanes,
        view_proj: [[f32; 4]; 4],
        camera_pos: [f32; 3],
        prev_hiz: Option<&HiZPyramid>,
    ) -> CullPassResult {
        let mut result = CullPassResult {
            visible_indices: Vec::with_capacity(meshlets.len()),
            phase2_candidates: Vec::new(),
            total_tested: meshlets.len() as u32,
            ..Default::default()
        };

        for (idx, bounds) in meshlets.iter().enumerate() {
            match self.evaluate_meshlet(bounds, frustum, view_proj, camera_pos, prev_hiz) {
                CullDecision::Visible => result.visible_indices.push(idx as u32),
                CullDecision::FrustumCulled => result.frustum_culled += 1,
                CullDecision::BackfaceConeCulled => result.cone_culled += 1,
                CullDecision::HiZOccluded => {
                    result.hiz_culled += 1;
                    result.phase2_candidates.push(idx as u32);
                }
            }
        }

        result
    }

    /// Executes Phase 2 re-test over Phase-1 Hi-Z-occluded candidates using the
    /// current-frame Hi-Z pyramid built from Phase-1 visible geometry.
    pub fn cull_phase2(
        &self,
        meshlets: &[MeshletBounds],
        candidates: &[u32],
        frustum: &FrustumPlanes,
        view_proj: [[f32; 4]; 4],
        camera_pos: [f32; 3],
        current_hiz: &HiZPyramid,
    ) -> CullPassResult {
        let mut result = CullPassResult {
            visible_indices: Vec::new(),
            phase2_candidates: Vec::new(),
            total_tested: candidates.len() as u32,
            ..Default::default()
        };

        for &idx in candidates {
            let Some(bounds) = meshlets.get(idx as usize) else {
                continue;
            };
            match self.evaluate_meshlet(bounds, frustum, view_proj, camera_pos, Some(current_hiz)) {
                CullDecision::Visible => result.visible_indices.push(idx),
                CullDecision::FrustumCulled => result.frustum_culled += 1,
                CullDecision::BackfaceConeCulled => result.cone_culled += 1,
                CullDecision::HiZOccluded => result.hiz_culled += 1,
            }
        }

        result
    }
}

#[inline]
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let len = dot3(v, v).sqrt();
    if len > 1e-8 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [0.0, 1.0, 0.0]
    }
}

#[inline]
fn normalize_plane(p: [f32; 4]) -> [f32; 4] {
    let len = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
    if len > 1e-8 {
        [p[0] / len, p[1] / len, p[2] / len, p[3] / len]
    } else {
        [0.0, 0.0, 0.0, 0.0]
    }
}

#[inline]
fn mul_mat4_vec4(m: [[f32; 4]; 4], v: [f32; 4]) -> [f32; 4] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2] + m[0][3] * v[3],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2] + m[1][3] * v[3],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2] + m[2][3] * v[3],
        m[3][0] * v[0] + m[3][1] * v[1] + m[3][2] * v[2] + m[3][3] * v[3],
    ]
}
