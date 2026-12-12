//! `pascal-mesh`: PascalForge (GTX 1050 Ti / GP107) software Mesh Shader emulation.
//!
//! Replaces hardware `DispatchMesh` (`AS -> MS -> PS`) with a two-phase pure-FP32
//! Compute Shader culling pipeline (`Frustum + Backface Cone + Hi-Z`) feeding a
//! multi-frame `DrawIndexedIndirectArgs` ring buffer for `ExecuteIndirect`.

pub mod culler;
pub mod expander;

pub use culler::{
    CullDecision, CullPassResult, CullPhase, FrustumPlanes, HiZPyramid, MESHLET_FLAG_DOUBLE_SIDED,
    MeshletBounds, MeshletCuller,
};
pub use expander::{
    DEFAULT_FRAMES_IN_FLIGHT, DEFAULT_MAX_DRAWS_PER_FRAME, IndirectDrawCommand, MeshletBatchStats,
    MeshletDrawDescriptor, MeshletExpander, PASCAL_MESHLET_GROUP_SIZE,
};

/// Relative path to the SM 6.0 pure-FP32 compute shader implementing meshlet
/// culling and atomic indirect draw argument emission.
pub const MESHLET_CULL_EXPAND_SHADER_PATH: &str = "shaders/pascal/meshlet_cull_expand.hlsl";

#[cfg(test)]
mod tests {
    use super::*;

    /// Simple left-handed reversed-Z perspective matrix (camera at origin looking +Z).
    fn make_reversed_z_proj(fov_y_rad: f32, aspect: f32, near: f32, far: f32) -> [[f32; 4]; 4] {
        let f = 1.0 / (fov_y_rad * 0.5).tan();
        // Reversed-Z: z_ndc = (near / (near - far)) * z + (-near * far / (near - far)) ...
        // For LH +Z forward: z_clip = a*z + b, w_clip = z.
        // At z = near -> z_clip / w_clip = 1.0; at z = far -> z_clip / w_clip = 0.0.
        let a = -near / (far - near);
        let b = (far * near) / (far - near);
        [
            [f / aspect, 0.0, 0.0, 0.0],
            [0.0, f, 0.0, 0.0],
            [0.0, 0.0, a, b],
            [0.0, 0.0, 1.0, 0.0],
        ]
    }

    #[test]
    fn gpu_struct_sizes_match_hlsl_layout() {
        assert_eq!(core::mem::size_of::<MeshletBounds>(), 48);
        assert_eq!(core::mem::size_of::<IndirectDrawCommand>(), 20);
        assert_eq!(core::mem::size_of::<MeshletDrawDescriptor>(), 32);
    }

    #[test]
    fn frustum_culls_outside_and_behind_camera() {
        let vp = make_reversed_z_proj(core::f32::consts::FRAC_PI_2, 16.0 / 9.0, 0.1, 100.0);
        let frustum = FrustumPlanes::from_view_proj(vp);

        // Clearly inside frustum
        assert!(frustum.intersects_sphere([0.0, 0.0, 10.0], 1.0));
        // Behind camera
        assert!(!frustum.intersects_sphere([0.0, 0.0, -5.0], 1.0));
        // Far outside right edge
        assert!(!frustum.intersects_sphere([50.0, 0.0, 10.0], 1.0));
        // Beyond far plane
        assert!(!frustum.intersects_sphere([0.0, 0.0, 150.0], 1.0));
        // Intersecting left plane should remain visible
        assert!(frustum.intersects_sphere([-18.0, 0.0, 10.0], 2.0));
    }

    #[test]
    fn backface_cone_culling_respects_orientation_and_double_sided_flag() {
        let culler = MeshletCuller::pascal_default();
        let cam = [0.0, 0.0, 0.0];

        // Meshlet at z = 10 facing away (+Z) with tight cone (cutoff = 0.5)
        let away = MeshletBounds::new([0.0, 0.0, 10.0], 1.0, [0.0, 0.0, 10.0], [0.0, 0.0, 1.0], 0.5, 0);
        assert!(culler.is_backface_cone_culled(&away, cam));

        // Meshlet at z = 10 facing camera (-Z)
        let toward = MeshletBounds::new([0.0, 0.0, 10.0], 1.0, [0.0, 0.0, 10.0], [0.0, 0.0, -1.0], 0.5, 0);
        assert!(!culler.is_backface_cone_culled(&toward, cam));

        // Same away-facing meshlet marked double-sided must not be culled
        let double_sided = MeshletBounds::new(
            [0.0, 0.0, 10.0],
            1.0,
            [0.0, 0.0, 10.0],
            [0.0, 0.0, 1.0],
            0.5,
            MESHLET_FLAG_DOUBLE_SIDED,
        );
        assert!(!culler.is_backface_cone_culled(&double_sided, cam));
    }

    #[test]
    fn hiz_pyramid_conservative_min_reversed_z() {
        // 4x4 reversed-Z depth: mostly near wall (0.9), one background hole (0.1).
        let mut mip0 = vec![0.9f32; 16];
        mip0[15] = 0.1;
        let hiz = HiZPyramid::build(4, 4, mip0, true);
        assert_eq!(hiz.mip_count(), 3); // 4x4 -> 2x2 -> 1x1
        // Coarsest 1x1 mip must conservatively hold the furthest (min) depth 0.1
        assert!((hiz.sample_texel(2, 0, 0) - 0.1).abs() < 1e-6);

        // Full-screen query sees the 0.1 hole -> object at 0.5 is NOT occluded
        assert!(!hiz.is_occluded([0.0, 0.0], [1.0, 1.0], 0.5, 1e-4));
        // Top-left quadrant has solid 0.9 wall -> object at 0.5 IS occluded
        assert!(hiz.is_occluded([0.0, 0.0], [0.24, 0.24], 0.5, 1e-4));
        // Object in front of 0.9 wall (0.95) is NOT occluded
        assert!(!hiz.is_occluded([0.0, 0.0], [0.24, 0.24], 0.95, 1e-4));
    }

    #[test]
    fn two_phase_hiz_recovers_disoccluded_meshlet_in_phase2() {
        let vp = make_reversed_z_proj(core::f32::consts::FRAC_PI_2, 1.0, 0.1, 100.0);
        let frustum = FrustumPlanes::from_view_proj(vp);
        let culler = MeshletCuller::pascal_default();
        let cam = [0.0, 0.0, 0.0];

        let meshlets = vec![
            // 0: Visible close meshlet
            MeshletBounds::sphere_only([0.0, 0.0, 2.0], 0.5),
            // 1: Behind prev-frame wall (z = 20, closest_z ~ 0.005), occluded in Phase 1
            MeshletBounds::sphere_only([0.0, 0.0, 20.0], 0.5),
            // 2: Outside frustum
            MeshletBounds::sphere_only([0.0, 0.0, -5.0], 0.5),
        ];

        // Previous frame had a wall at depth 0.02 (~5 m in reversed-Z):
        // meshlet #0 (z = 2 m, closest_z ~ 0.066) is in front;
        // meshlet #1 (z = 20 m, closest_z ~ 0.004) is behind it.
        let prev_hiz = HiZPyramid::filled(16, 16, 0.02, true);
        let p1 = culler.cull_phase1(&meshlets, &frustum, vp, cam, Some(&prev_hiz));
        assert_eq!(p1.visible_indices, vec![0]);
        assert_eq!(p1.frustum_culled, 1);
        assert_eq!(p1.hiz_culled, 1);
        assert_eq!(p1.phase2_candidates, vec![1]);

        // Current frame moved the wall away (cleared to far depth 0.0) -> Phase 2 recovers #1
        let cur_hiz = HiZPyramid::filled(16, 16, 0.0, true);
        let p2 = culler.cull_phase2(&meshlets, &p1.phase2_candidates, &frustum, vp, cam, &cur_hiz);
        assert_eq!(p2.visible_indices, vec![1]);
        assert_eq!(p2.hiz_culled, 0);
    }

    #[test]
    fn hiz_pyramid_standard_z_conservative_max() {
        let mut mip0 = vec![0.2f32; 16];
        mip0[15] = 0.9;
        let hiz = HiZPyramid::build(4, 4, mip0, false);
        assert!((hiz.sample_texel(2, 0, 0) - 0.9).abs() < 1e-6);
        // Top-left quadrant has occluder at 0.2 -> object at 0.5 is occluded
        assert!(hiz.is_occluded([0.0, 0.0], [0.24, 0.24], 0.5, 1e-4));
        // Full-screen rect sees 0.9 hole -> object at 0.5 is NOT occluded
        assert!(!hiz.is_occluded([0.0, 0.0], [1.0, 1.0], 0.5, 1e-4));
    }

    #[test]
    fn expander_coalesces_contiguous_meshlets_and_handles_ring_overflow() {
        let mut expander = MeshletExpander::new(3, 2);
        expander.begin_frame(0);
        assert_eq!(expander.current_slot(), 0);
        assert_eq!(expander.ring_byte_offset(), 0);
        assert_eq!(expander.total_ring_bytes(), 3 * 2 * 20);

        let descs = vec![
            MeshletDrawDescriptor {
                index_count: 192,
                start_index_location: 0,
                base_vertex_location: 0,
                instance_id: 7,
                material_id: 3,
                lod_level: 0,
                triangle_count: 64,
                vertex_count: 64,
            },
            // Contiguous with #0 -> should merge
            MeshletDrawDescriptor {
                index_count: 192,
                start_index_location: 192,
                base_vertex_location: 0,
                instance_id: 7,
                material_id: 3,
                lod_level: 0,
                triangle_count: 64,
                vertex_count: 64,
            },
            // Different material -> new draw slot (slot 1)
            MeshletDrawDescriptor {
                index_count: 96,
                start_index_location: 384,
                base_vertex_location: 0,
                instance_id: 7,
                material_id: 4,
                lod_level: 0,
                triangle_count: 32,
                vertex_count: 48,
            },
            // Ring capacity is 2 -> overflows safely
            MeshletDrawDescriptor {
                index_count: 96,
                start_index_location: 900,
                base_vertex_location: 10,
                instance_id: 8,
                material_id: 5,
                lod_level: 1,
                triangle_count: 32,
                vertex_count: 48,
            },
        ];

        let emitted = expander.expand_visible(&[0, 1, 2, 3], &descs);
        assert_eq!(emitted, 2);
        let cmds = expander.current_commands();
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0].index_count_per_instance, 384);
        assert_eq!(cmds[1].index_count_per_instance, 96);

        let stats = expander.stats(8);
        assert_eq!(stats.emitted_draws, 2);
        assert_eq!(stats.coalesced_merges, 1);
        assert_eq!(stats.dropped_overflow, 1);
        assert_eq!(stats.total_triangles, 160);
        assert!((stats.ring_utilization - 1.0).abs() < 1e-6);

        // Next frame rotates ring slot cleanly
        expander.begin_frame(1);
        assert_eq!(expander.current_slot(), 1);
        assert_eq!(expander.ring_byte_offset(), 2 * 20);
        assert!(expander.current_commands().is_empty());
        assert_eq!(MeshletExpander::compute_dispatch_groups(130), 3);
    }
}
