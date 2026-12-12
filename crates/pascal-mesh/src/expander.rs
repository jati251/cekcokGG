//! Compute Meshlet Expander & `DrawIndexedIndirectArgs` ring-buffer builder.
//!
//! Emulates Xbox Series `DispatchMesh` (`AS -> MS -> PS`) on Pascal GP107
//! (which lacks hardware Mesh Shaders) by running a pure-FP32 Compute Shader
//! (`shaders/pascal/meshlet_cull_expand.hlsl`) that emits
//! `D3D12_DRAW_INDEXED_ARGUMENTS` into a per-frame ring buffer consumed by
//! `ID3D12GraphicsCommandList::ExecuteIndirect(DrawIndexedInstanced)`.

/// Compute threadgroup width tuned for Pascal GP107 (2 x 32-lane warps).
pub const PASCAL_MESHLET_GROUP_SIZE: u32 = 64;

/// Default maximum indirect draws per frame slot in the ring buffer.
pub const DEFAULT_MAX_DRAWS_PER_FRAME: usize = 65_536;

/// Default number of buffered frames in flight (triple-buffered ring).
pub const DEFAULT_FRAMES_IN_FLIGHT: usize = 3;

/// Exact D3D12 `D3D12_DRAW_INDEXED_ARGUMENTS` layout (20 bytes).
///
/// Layout matches `struct DrawIndexedIndirectArgs` in
/// `shaders/pascal/meshlet_cull_expand.hlsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IndirectDrawCommand {
    pub index_count_per_instance: u32,
    pub instance_count: u32,
    pub start_index_location: u32,
    pub base_vertex_location: i32,
    pub start_instance_location: u32,
}

/// Per-meshlet geometry descriptor consumed by the expander (32 bytes, GPU-aligned).
///
/// Layout matches `struct MeshletDrawDesc` in `shaders/pascal/meshlet_cull_expand.hlsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MeshletDrawDescriptor {
    pub index_count: u32,
    pub start_index_location: u32,
    pub base_vertex_location: i32,
    pub instance_id: u32,
    pub material_id: u32,
    pub lod_level: u32,
    pub triangle_count: u32,
    pub vertex_count: u32,
}

/// Telemetry summary for a single expanded meshlet batch / frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MeshletBatchStats {
    /// Total meshlets submitted to culling before expansion.
    pub submitted_meshlets: u32,
    /// Visible meshlets processed by the expander.
    pub visible_meshlets: u32,
    /// Final `DrawIndexedIndirect` commands emitted after optional coalescing.
    pub emitted_draws: u32,
    /// Number of contiguous meshlets merged into existing draw commands.
    pub coalesced_merges: u32,
    /// Visible meshlets dropped because the frame's indirect ring slice was full.
    pub dropped_overflow: u32,
    /// Total triangles scheduled for rasterization.
    pub total_triangles: u64,
    /// Total vertices referenced by scheduled meshlets.
    pub total_vertices: u64,
    /// Fraction of the current frame's indirect ring capacity used `[0.0, 1.0]`.
    pub ring_utilization: f32,
    /// Fraction of submitted meshlets culled `[0.0, 1.0]`.
    pub cull_ratio: f32,
}

/// Multi-frame `DrawIndexedIndirectArgs` ring-buffer builder and CPU mirror
/// for Pascal GP107 software `DispatchMesh` emulation.
#[derive(Debug, Clone)]
pub struct MeshletExpander {
    frames_in_flight: usize,
    max_draws_per_frame: usize,
    current_slot: usize,
    frame_counter: u64,
    coalesce_contiguous: bool,
    ring_commands: Vec<IndirectDrawCommand>,
    slot_counts: Vec<usize>,
    last_material_id: Option<u32>,
    visible_meshlets: u32,
    coalesced_merges: u32,
    dropped_overflow: u32,
    total_triangles: u64,
    total_vertices: u64,
}

impl Default for MeshletExpander {
    fn default() -> Self {
        Self::new(DEFAULT_FRAMES_IN_FLIGHT, DEFAULT_MAX_DRAWS_PER_FRAME)
    }
}

impl MeshletExpander {
    /// Creates a new expander ring buffer with `frames_in_flight` slots and
    /// `max_draws_per_frame` indirect commands per slot.
    pub fn new(frames_in_flight: usize, max_draws_per_frame: usize) -> Self {
        let frames = frames_in_flight.max(1);
        let max_draws = max_draws_per_frame.max(1);
        Self {
            frames_in_flight: frames,
            max_draws_per_frame: max_draws,
            current_slot: 0,
            frame_counter: 0,
            coalesce_contiguous: true,
            ring_commands: vec![IndirectDrawCommand::default(); frames * max_draws],
            slot_counts: vec![0; frames],
            last_material_id: None,
            visible_meshlets: 0,
            coalesced_merges: 0,
            dropped_overflow: 0,
            total_triangles: 0,
            total_vertices: 0,
        }
    }

    /// Enables or disables merging adjacent visible meshlets that share
    /// `base_vertex_location`, `instance_id`, `material_id`, and contiguous
    /// index ranges into a single `IndirectDrawCommand`.
    pub fn set_coalesce_contiguous(&mut self, enable: bool) {
        self.coalesce_contiguous = enable;
    }

    /// Computes the 1D compute dispatch group count (`ceil(meshlets / 64)`)
    /// for `meshlet_cull_expand.hlsl`.
    #[inline]
    pub fn compute_dispatch_groups(meshlet_count: u32) -> u32 {
        meshlet_count.div_ceil(PASCAL_MESHLET_GROUP_SIZE)
    }

    /// Advances the ring buffer to `frame_index` and resets the active slot.
    pub fn begin_frame(&mut self, frame_index: u64) {
        self.frame_counter = frame_index;
        self.current_slot = (frame_index as usize) % self.frames_in_flight;
        self.slot_counts[self.current_slot] = 0;
        self.last_material_id = None;
        self.visible_meshlets = 0;
        self.coalesced_merges = 0;
        self.dropped_overflow = 0;
        self.total_triangles = 0;
        self.total_vertices = 0;
    }

    /// Active ring slot index in `0..frames_in_flight`.
    #[inline]
    pub fn current_slot(&self) -> usize {
        self.current_slot
    }

    /// Byte offset of the current frame's indirect argument buffer inside the
    /// GPU ring buffer.
    #[inline]
    pub fn ring_byte_offset(&self) -> usize {
        self.current_slot * self.max_draws_per_frame * core::mem::size_of::<IndirectDrawCommand>()
    }

    /// Total GPU ring buffer size in bytes across all frames in flight.
    #[inline]
    pub fn total_ring_bytes(&self) -> usize {
        self.ring_commands.len() * core::mem::size_of::<IndirectDrawCommand>()
    }

    /// Maximum draws allowed in a single frame slot.
    #[inline]
    pub fn max_draws_per_frame(&self) -> usize {
        self.max_draws_per_frame
    }

    /// Expands visible meshlet indices into `IndirectDrawCommand` entries in
    /// the current frame's ring slice. Can be called multiple times per frame
    /// (e.g. Phase 1 followed by Phase 2).
    ///
    /// Returns the number of newly emitted (non-merged) draw commands.
    pub fn expand_visible(
        &mut self,
        visible_ids: &[u32],
        descriptors: &[MeshletDrawDescriptor],
    ) -> usize {
        let base_offset = self.current_slot * self.max_draws_per_frame;
        let mut emitted_this_call = 0usize;

        for &id in visible_ids {
            let Some(desc) = descriptors.get(id as usize) else {
                continue;
            };
            if desc.index_count == 0 {
                continue;
            }

            self.visible_meshlets += 1;

            let cur_count = self.slot_counts[self.current_slot];
            if self.coalesce_contiguous && cur_count > 0 {
                let prev = &mut self.ring_commands[base_offset + cur_count - 1];
                let contiguous = prev.start_index_location.checked_add(prev.index_count_per_instance)
                    == Some(desc.start_index_location);
                if contiguous
                    && prev.base_vertex_location == desc.base_vertex_location
                    && prev.start_instance_location == desc.instance_id
                    && self.last_material_id == Some(desc.material_id)
                {
                    prev.index_count_per_instance = prev
                        .index_count_per_instance
                        .saturating_add(desc.index_count);
                    self.coalesced_merges += 1;
                    self.total_triangles += desc.triangle_count as u64;
                    self.total_vertices += desc.vertex_count as u64;
                    continue;
                }
            }

            if cur_count >= self.max_draws_per_frame {
                self.dropped_overflow += 1;
                continue;
            }

            self.ring_commands[base_offset + cur_count] = IndirectDrawCommand {
                index_count_per_instance: desc.index_count,
                instance_count: 1,
                start_index_location: desc.start_index_location,
                base_vertex_location: desc.base_vertex_location,
                start_instance_location: desc.instance_id,
            };
            self.slot_counts[self.current_slot] = cur_count + 1;
            self.last_material_id = Some(desc.material_id);
            self.total_triangles += desc.triangle_count as u64;
            self.total_vertices += desc.vertex_count as u64;
            emitted_this_call += 1;
        }

        emitted_this_call
    }

    /// Returns the slice of emitted `IndirectDrawCommand`s for the active frame.
    pub fn current_commands(&self) -> &[IndirectDrawCommand] {
        let base = self.current_slot * self.max_draws_per_frame;
        let count = self.slot_counts[self.current_slot];
        &self.ring_commands[base..base + count]
    }

    /// Computes batch statistics given the total number of submitted meshlets.
    pub fn stats(&self, total_submitted: u32) -> MeshletBatchStats {
        let emitted_draws = self.slot_counts[self.current_slot] as u32;
        let ring_utilization = emitted_draws as f32 / self.max_draws_per_frame as f32;
        let cull_ratio = if total_submitted > 0 {
            1.0 - (self.visible_meshlets.min(total_submitted) as f32 / total_submitted as f32)
        } else {
            0.0
        };

        MeshletBatchStats {
            submitted_meshlets: total_submitted,
            visible_meshlets: self.visible_meshlets,
            emitted_draws,
            coalesced_merges: self.coalesced_merges,
            dropped_overflow: self.dropped_overflow,
            total_triangles: self.total_triangles,
            total_vertices: self.total_vertices,
            ring_utilization,
            cull_ratio,
        }
    }
}
