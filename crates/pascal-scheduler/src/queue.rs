//! Pascal Single-Queue Coalescer: folds Async Compute + Graphics + Copy streams
//! into a single deterministic Direct Queue to eliminate GP107 preemption stalls.

use std::collections::{HashMap, VecDeque};

/// Logical source queue emitted by the title / RAGE 9 command recorder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QueueKind {
    DirectGraphics,
    AsyncCompute,
    Copy,
}

/// Cross-queue fence dependency edge (`producer_id` must execute before `consumer_id`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FenceDependency {
    pub fence_id: u64,
    pub fence_value: u64,
    pub producer_cmd_id: u64,
    pub consumer_cmd_id: u64,
}

/// A command list or pass submitted to a logical queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandNode {
    pub id: u64,
    pub source_queue: QueueKind,
    pub label: String,
    /// Optional fence signaled upon completion of this command.
    pub signal_fence: Option<(u64, u64)>,
    /// Optional fence waited on before executing this command.
    pub wait_fence: Option<(u64, u64)>,
    /// Estimated GPU execution cost in microseconds (used for stall savings telemetry).
    pub estimated_gpu_us: u32,
}

impl CommandNode {
    pub fn new(id: u64, source_queue: QueueKind, label: impl Into<String>) -> Self {
        Self {
            id,
            source_queue,
            label: label.into(),
            signal_fence: None,
            wait_fence: None,
            estimated_gpu_us: 100,
        }
    }

    pub fn with_signal(mut self, fence_id: u64, value: u64) -> Self {
        self.signal_fence = Some((fence_id, value));
        self
    }

    pub fn with_wait(mut self, fence_id: u64, value: u64) -> Self {
        self.wait_fence = Some((fence_id, value));
        self
    }

    pub fn with_estimated_us(mut self, us: u32) -> Self {
        self.estimated_gpu_us = us;
        self
    }
}

/// Output command scheduled onto Pascal's single Direct Queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoalescedCommand {
    pub execution_order: usize,
    pub original_id: u64,
    pub original_queue: QueueKind,
    pub label: String,
    /// True if a lightweight intra-queue UAV/memory barrier should be inserted
    /// before this command because it originally waited on a cross-queue fence.
    pub needs_intra_queue_sync: bool,
}

/// Telemetry reported after folding a frame's multi-queue submission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CoalesceStats {
    pub total_commands: usize,
    pub direct_commands: usize,
    pub async_compute_folded: usize,
    pub copy_folded: usize,
    pub cross_queue_fences_elided: usize,
    /// Estimated hardware preemption stall time avoided on Pascal GP107 (microseconds).
    pub estimated_preemption_stall_saved_us: u32,
}

/// Error returned if submitted fence dependencies contain a deadlock cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleError {
    DuplicateCommandId(u64),
    DependencyCycle { remaining_nodes: usize },
}

/// Folds multi-queue submissions (Direct Graphics + Async Compute + Copy) into
/// a single ordered Direct Queue for Pascal GP107.
#[derive(Debug, Default)]
pub struct SingleQueueScheduler {
    nodes: Vec<CommandNode>,
    seen_ids: HashMap<u64, usize>,
    explicit_deps: Vec<FenceDependency>,
}

impl SingleQueueScheduler {
    /// Typical GP107 hardware async-compute preemption stall penalty per switch (~180 us).
    pub const GP107_PREEMPTION_PENALTY_US: u32 = 180;

    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.nodes.clear();
        self.seen_ids.clear();
        self.explicit_deps.clear();
    }

    /// Enqueue a command node from any logical queue.
    pub fn submit(&mut self, node: CommandNode) -> Result<(), ScheduleError> {
        if self.seen_ids.contains_key(&node.id) {
            return Err(ScheduleError::DuplicateCommandId(node.id));
        }
        let idx = self.nodes.len();
        self.seen_ids.insert(node.id, idx);
        self.nodes.push(node);
        Ok(())
    }

    /// Add an explicit cross-queue dependency edge.
    pub fn add_dependency(&mut self, dep: FenceDependency) {
        self.explicit_deps.push(dep);
    }

    /// Fold all submitted commands into a single ordered Direct Queue sequence.
    ///
    /// Guarantees:
    /// - Intra-queue submission order is strictly preserved for every `QueueKind`.
    /// - Cross-queue fence signal -> wait edges are strictly respected.
    /// - Tie-breaking prefers continuing the current `QueueKind` to minimize
    ///   pipeline/compute-state switches on GP107.
    pub fn coalesce(&self) -> Result<(Vec<CoalescedCommand>, CoalesceStats), ScheduleError> {
        let n = self.nodes.len();
        if n == 0 {
            return Ok((Vec::new(), CoalesceStats::default()));
        }

        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut indegree: Vec<usize> = vec![0; n];
        let mut needs_sync: Vec<bool> = vec![false; n];
        let mut cross_queue_fences_elided = 0usize;

        // 1. Preserve intra-queue FIFO ordering.
        let mut last_in_queue: HashMap<QueueKind, usize> = HashMap::new();
        for (idx, node) in self.nodes.iter().enumerate() {
            if let Some(&prev_idx) = last_in_queue.get(&node.source_queue) {
                adj[prev_idx].push(idx);
                indegree[idx] += 1;
            }
            last_in_queue.insert(node.source_queue, idx);
        }

        // 2. Match signal_fence -> wait_fence pairs.
        let mut signals: HashMap<(u64, u64), usize> = HashMap::new();
        for (idx, node) in self.nodes.iter().enumerate() {
            if let Some(sig) = node.signal_fence {
                signals.insert(sig, idx);
            }
        }
        for (idx, node) in self.nodes.iter().enumerate() {
            if let Some(wait) = node.wait_fence
                && let Some(&prod_idx) = signals.get(&wait)
                && prod_idx != idx
            {
                adj[prod_idx].push(idx);
                indegree[idx] += 1;
                if self.nodes[prod_idx].source_queue != node.source_queue {
                    needs_sync[idx] = true;
                    cross_queue_fences_elided += 1;
                }
            }
        }

        // 3. Apply explicit dependency edges.
        for dep in &self.explicit_deps {
            if let (Some(&prod_idx), Some(&cons_idx)) = (
                self.seen_ids.get(&dep.producer_cmd_id),
                self.seen_ids.get(&dep.consumer_cmd_id),
            ) && prod_idx != cons_idx
            {
                adj[prod_idx].push(cons_idx);
                indegree[cons_idx] += 1;
                if self.nodes[prod_idx].source_queue != self.nodes[cons_idx].source_queue {
                    needs_sync[cons_idx] = true;
                    cross_queue_fences_elided += 1;
                }
            }
        }

        // 4. Kahn topological sort with queue-affinity tie-breaking.
        let mut ready: VecDeque<usize> = VecDeque::new();
        for (idx, &deg) in indegree.iter().enumerate() {
            if deg == 0 {
                ready.push_back(idx);
            }
        }

        let mut output = Vec::with_capacity(n);
        let mut last_queue: Option<QueueKind> = None;

        while !ready.is_empty() {
            // Prefer a ready node from the same source queue to minimize GFX <-> Compute switches.
            let pick_pos = if let Some(lq) = last_queue {
                ready
                    .iter()
                    .position(|&idx| self.nodes[idx].source_queue == lq)
                    .unwrap_or(0)
            } else {
                0
            };
            let idx = ready.remove(pick_pos).expect("ready queue non-empty");
            let node = &self.nodes[idx];
            last_queue = Some(node.source_queue);

            output.push(CoalescedCommand {
                execution_order: output.len(),
                original_id: node.id,
                original_queue: node.source_queue,
                label: node.label.clone(),
                needs_intra_queue_sync: needs_sync[idx],
            });

            for &next_idx in &adj[idx] {
                indegree[next_idx] -= 1;
                if indegree[next_idx] == 0 {
                    ready.push_back(next_idx);
                }
            }
        }

        if output.len() != n {
            return Err(ScheduleError::DependencyCycle {
                remaining_nodes: n - output.len(),
            });
        }

        let mut stats = CoalesceStats {
            total_commands: n,
            cross_queue_fences_elided,
            ..Default::default()
        };
        for cmd in &output {
            match cmd.original_queue {
                QueueKind::DirectGraphics => stats.direct_commands += 1,
                QueueKind::AsyncCompute => stats.async_compute_folded += 1,
                QueueKind::Copy => stats.copy_folded += 1,
            }
        }
        stats.estimated_preemption_stall_saved_us =
            (stats.async_compute_folded as u32) * Self::GP107_PREEMPTION_PENALTY_US;

        Ok((output, stats))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_async_compute_and_graphics_respecting_fence_order() {
        let mut sched = SingleQueueScheduler::new();
        sched
            .submit(CommandNode::new(1, QueueKind::DirectGraphics, "G-Buffer").with_signal(10, 1))
            .unwrap();
        sched
            .submit(
                CommandNode::new(2, QueueKind::AsyncCompute, "SSAO + Cascades")
                    .with_wait(10, 1)
                    .with_signal(10, 2),
            )
            .unwrap();
        sched
            .submit(CommandNode::new(3, QueueKind::DirectGraphics, "Deferred Lighting").with_wait(10, 2))
            .unwrap();

        let (ordered, stats) = sched.coalesce().unwrap();
        let ids: Vec<u64> = ordered.iter().map(|c| c.original_id).collect();
        assert_eq!(ids, vec![1, 2, 3]);
        assert!(ordered[1].needs_intra_queue_sync);
        assert!(ordered[2].needs_intra_queue_sync);
        assert_eq!(stats.async_compute_folded, 1);
        assert_eq!(stats.cross_queue_fences_elided, 2);
        assert_eq!(
            stats.estimated_preemption_stall_saved_us,
            SingleQueueScheduler::GP107_PREEMPTION_PENALTY_US
        );
    }

    #[test]
    fn detects_dependency_cycle() {
        let mut sched = SingleQueueScheduler::new();
        sched
            .submit(
                CommandNode::new(1, QueueKind::DirectGraphics, "A")
                    .with_signal(1, 1)
                    .with_wait(2, 1),
            )
            .unwrap();
        sched
            .submit(
                CommandNode::new(2, QueueKind::AsyncCompute, "B")
                    .with_signal(2, 1)
                    .with_wait(1, 1),
            )
            .unwrap();

        let err = sched.coalesce().unwrap_err();
        assert_eq!(err, ScheduleError::DependencyCycle { remaining_nodes: 2 });
    }

    #[test]
    fn preserves_intra_queue_fifo_and_clusters_same_queue() {
        let mut sched = SingleQueueScheduler::new();
        sched
            .submit(CommandNode::new(10, QueueKind::DirectGraphics, "Shadow1"))
            .unwrap();
        sched
            .submit(CommandNode::new(20, QueueKind::AsyncCompute, "Skinning1"))
            .unwrap();
        sched
            .submit(CommandNode::new(11, QueueKind::DirectGraphics, "Shadow2"))
            .unwrap();
        sched
            .submit(CommandNode::new(21, QueueKind::AsyncCompute, "Skinning2"))
            .unwrap();

        let (ordered, stats) = sched.coalesce().unwrap();
        let ids: Vec<u64> = ordered.iter().map(|c| c.original_id).collect();
        // Should cluster DirectGraphics [10, 11] then AsyncCompute [20, 21] to avoid state thrash.
        assert_eq!(ids, vec![10, 11, 20, 21]);
        assert_eq!(stats.direct_commands, 2);
        assert_eq!(stats.async_compute_folded, 2);
    }
}
