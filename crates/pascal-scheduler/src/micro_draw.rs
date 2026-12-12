//! Micro-Draw Batcher: merges consecutive identical-PSO small draws into
//! batched `ExecuteIndirect(DrawIndexedInstanced)` submissions.

/// Pipeline and binding state key that must match for two draws to be batched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PipelineKey {
    pub pso_id: u64,
    pub root_signature_id: u64,
    pub index_buffer_id: u64,
    pub vertex_buffer_id: u64,
    pub topology: u8,
    pub render_target_hash: u64,
}

/// D3D12 `D3D12_DRAW_INDEXED_ARGUMENTS` layout (20 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct IndirectDrawArgs {
    pub index_count_per_instance: u32,
    pub instance_count: u32,
    pub start_index_location: u32,
    pub base_vertex_location: i32,
    pub start_instance_location: u32,
}

/// Input draw call submitted by the title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawCommand {
    pub pipeline: PipelineKey,
    pub args: IndirectDrawArgs,
}

/// A batch of consecutive small draws sharing one PSO/binding state, emitted
/// as a single `ExecuteIndirect` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchedIndirectDraw {
    pub pipeline: PipelineKey,
    pub draws: Vec<IndirectDrawArgs>,
    pub total_indices: u64,
}

/// Output submission produced by `MicroDrawBatcher`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmittedDraw {
    /// Large draw (or isolated single draw) emitted directly via `DrawIndexedInstanced`.
    Direct(DrawCommand),
    /// Two or more consecutive small draws merged into one `ExecuteIndirect`.
    BatchedIndirect(BatchedIndirectDraw),
}

/// Telemetry for micro-draw batching.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MicroDrawStats {
    pub input_draws: usize,
    pub output_submissions: usize,
    pub draws_merged_into_indirect: usize,
    pub indirect_batches_emitted: usize,
    pub direct_draws_emitted: usize,
}

impl MicroDrawStats {
    /// Fraction of API draw submissions eliminated (`0.0` = none, `0.75` = 4x fewer calls).
    pub fn draw_call_reduction_ratio(&self) -> f32 {
        if self.input_draws == 0 {
            return 0.0;
        }
        let saved = self.input_draws.saturating_sub(self.output_submissions);
        saved as f32 / self.input_draws as f32
    }
}

/// Merges consecutive identical-PSO small draws into batched indirect calls.
#[derive(Debug)]
pub struct MicroDrawBatcher {
    /// Maximum `index_count_per_instance` considered a "micro-draw" eligible for batching.
    max_micro_draw_indices: u32,
    /// Maximum number of draws packed into a single `ExecuteIndirect` command buffer slice.
    max_batch_size: usize,
    current_key: Option<PipelineKey>,
    pending: Vec<IndirectDrawArgs>,
    output: Vec<SubmittedDraw>,
    stats: MicroDrawStats,
}

impl MicroDrawBatcher {
    /// Default Pascal GP107 tuning: batch draws <= 4096 indices, up to 256 draws per indirect call.
    pub fn pascal_default() -> Self {
        Self::new(4096, 256)
    }

    pub fn new(max_micro_draw_indices: u32, max_batch_size: usize) -> Self {
        assert!(max_batch_size >= 2, "max_batch_size must be at least 2");
        Self {
            max_micro_draw_indices,
            max_batch_size,
            current_key: None,
            pending: Vec::new(),
            output: Vec::new(),
            stats: MicroDrawStats::default(),
        }
    }

    pub fn stats(&self) -> MicroDrawStats {
        self.stats
    }

    /// Submit a draw call into the batcher.
    pub fn push_draw(&mut self, cmd: DrawCommand) {
        self.stats.input_draws += 1;

        // Oversized draws bypass indirect batching so we don't pay indirect overhead for big meshes.
        if cmd.args.index_count_per_instance > self.max_micro_draw_indices {
            self.flush_pending();
            self.output.push(SubmittedDraw::Direct(cmd));
            self.stats.output_submissions += 1;
            self.stats.direct_draws_emitted += 1;
            return;
        }

        if let Some(key) = self.current_key {
            if key != cmd.pipeline || self.pending.len() >= self.max_batch_size {
                self.flush_pending();
                self.current_key = Some(cmd.pipeline);
            }
        } else {
            self.current_key = Some(cmd.pipeline);
        }

        self.pending.push(cmd.args);
    }

    /// Explicitly break the current batch (e.g. when a resource barrier or state change occurs).
    pub fn insert_barrier_break(&mut self) {
        self.flush_pending();
    }

    /// Finish the frame/pass and return all emitted submissions plus statistics.
    pub fn finish(&mut self) -> (Vec<SubmittedDraw>, MicroDrawStats) {
        self.flush_pending();
        let submissions = std::mem::take(&mut self.output);
        let stats = self.stats;
        self.stats = MicroDrawStats::default();
        (submissions, stats)
    }

    fn flush_pending(&mut self) {
        let Some(pipeline) = self.current_key.take() else {
            return;
        };
        if self.pending.is_empty() {
            return;
        }
        if self.pending.len() == 1 {
            // Single isolated micro-draw: emit directly rather than paying indirect dispatch overhead.
            let args = self.pending.pop().unwrap();
            self.output
                .push(SubmittedDraw::Direct(DrawCommand { pipeline, args }));
            self.stats.output_submissions += 1;
            self.stats.direct_draws_emitted += 1;
        } else {
            let draws = std::mem::take(&mut self.pending);
            let count = draws.len();
            let total_indices: u64 = draws
                .iter()
                .map(|d| (d.index_count_per_instance as u64) * (d.instance_count as u64))
                .sum();
            self.output
                .push(SubmittedDraw::BatchedIndirect(BatchedIndirectDraw {
                    pipeline,
                    draws,
                    total_indices,
                }));
            self.stats.output_submissions += 1;
            self.stats.indirect_batches_emitted += 1;
            self.stats.draws_merged_into_indirect += count;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(pso_id: u64) -> PipelineKey {
        PipelineKey {
            pso_id,
            root_signature_id: 1,
            index_buffer_id: 100,
            vertex_buffer_id: 200,
            topology: 4, // TriangleList
            render_target_hash: 0xABCD,
        }
    }

    fn micro_draw(pso_id: u64, start_index: u32, indices: u32) -> DrawCommand {
        DrawCommand {
            pipeline: key(pso_id),
            args: IndirectDrawArgs {
                index_count_per_instance: indices,
                instance_count: 1,
                start_index_location: start_index,
                base_vertex_location: 0,
                start_instance_location: 0,
            },
        }
    }

    #[test]
    fn merges_consecutive_identical_pso_micro_draws() {
        let mut batcher = MicroDrawBatcher::pascal_default();
        for i in 0..10 {
            batcher.push_draw(micro_draw(1, i * 120, 120));
        }
        let (out, stats) = batcher.finish();
        assert_eq!(out.len(), 1);
        match &out[0] {
            SubmittedDraw::BatchedIndirect(batch) => {
                assert_eq!(batch.draws.len(), 10);
                assert_eq!(batch.total_indices, 1200);
            }
            _ => panic!("expected BatchedIndirect"),
        }
        assert_eq!(stats.input_draws, 10);
        assert_eq!(stats.output_submissions, 1);
        assert!((stats.draw_call_reduction_ratio() - 0.9).abs() < 1e-5);
    }

    #[test]
    fn breaks_batch_on_pso_change_barrier_and_large_draw() {
        let mut batcher = MicroDrawBatcher::new(1000, 64);
        batcher.push_draw(micro_draw(1, 0, 300));
        batcher.push_draw(micro_draw(1, 300, 300));
        batcher.insert_barrier_break();
        batcher.push_draw(micro_draw(1, 600, 300)); // Isolated after barrier -> Direct
        batcher.push_draw(micro_draw(2, 0, 5000)); // Oversized -> Direct
        batcher.push_draw(micro_draw(2, 5000, 200));
        batcher.push_draw(micro_draw(2, 5200, 200));

        let (out, stats) = batcher.finish();
        assert_eq!(out.len(), 4);
        assert!(matches!(out[0], SubmittedDraw::BatchedIndirect(_)));
        assert!(matches!(out[1], SubmittedDraw::Direct(_)));
        assert!(matches!(out[2], SubmittedDraw::Direct(_)));
        assert!(matches!(out[3], SubmittedDraw::BatchedIndirect(_)));
        assert_eq!(stats.indirect_batches_emitted, 2);
        assert_eq!(stats.direct_draws_emitted, 2);
    }
}
