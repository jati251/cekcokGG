//! Barrier Coalescer: deduplicates and merges redundant UAV and resource-state
//! transitions before submitting `ID3D12GraphicsCommandList::ResourceBarrier`.

use std::collections::{HashMap, HashSet};

/// D3D12-compatible resource state bitmask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ResourceState(pub u32);

impl ResourceState {
    pub const COMMON: Self = Self(0);
    pub const VERTEX_AND_CONSTANT_BUFFER: Self = Self(1 << 0);
    pub const INDEX_BUFFER: Self = Self(1 << 1);
    pub const RENDER_TARGET: Self = Self(1 << 2);
    pub const UNORDERED_ACCESS: Self = Self(1 << 3);
    pub const DEPTH_WRITE: Self = Self(1 << 4);
    pub const DEPTH_READ: Self = Self(1 << 5);
    pub const NON_PIXEL_SHADER_RESOURCE: Self = Self(1 << 6);
    pub const PIXEL_SHADER_RESOURCE: Self = Self(1 << 7);
    pub const INDIRECT_ARGUMENT: Self = Self(1 << 9);
    pub const COPY_DEST: Self = Self(1 << 10);
    pub const COPY_SOURCE: Self = Self(1 << 11);
    pub const PRESENT: Self = Self(0);

    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// Sentinel subresource value matching `D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES`.
pub const ALL_SUBRESOURCES: u32 = u32::MAX;

/// Resource barrier submitted to `BarrierBatcher`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResourceBarrier {
    Transition {
        resource_id: u64,
        subresource: u32,
        before: ResourceState,
        after: ResourceState,
    },
    /// UAV barrier (`resource_id == None` represents a global UAV barrier).
    Uav { resource_id: Option<u64> },
    /// Placed-resource aliasing barrier.
    Aliasing {
        before_resource_id: Option<u64>,
        after_resource_id: Option<u64>,
    },
}

/// Statistics for barrier coalescing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BarrierCoalesceStats {
    pub submitted: usize,
    pub emitted: usize,
    pub noop_transitions_dropped: usize,
    pub transitions_merged: usize,
    pub uavs_deduplicated: usize,
}

impl BarrierCoalesceStats {
    pub fn total_eliminated(&self) -> usize {
        self.submitted.saturating_sub(self.emitted)
    }
}

/// Batches, deduplicates, and merges consecutive D3D12 resource barriers.
#[derive(Debug, Default)]
pub struct BarrierBatcher {
    /// Keyed by `(resource_id, subresource)` -> `(before, after, insertion_order)`.
    pending_transitions: HashMap<(u64, u32), (ResourceState, ResourceState, usize)>,
    pending_uavs: HashSet<u64>,
    has_global_uav: bool,
    pending_aliasing: Vec<(Option<u64>, Option<u64>)>,
    order_counter: usize,
    stats: BarrierCoalesceStats,
}

impl BarrierBatcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn stats(&self) -> BarrierCoalesceStats {
        self.stats
    }

    pub fn pending_count(&self) -> usize {
        self.pending_transitions.len()
            + if self.has_global_uav {
                1
            } else {
                self.pending_uavs.len()
            }
            + self.pending_aliasing.len()
    }

    /// Push a barrier into the current batch, immediately coalescing redundancies.
    pub fn push(&mut self, barrier: ResourceBarrier) {
        self.stats.submitted += 1;
        match barrier {
            ResourceBarrier::Transition {
                resource_id,
                subresource,
                before,
                after,
            } => {
                if before == after {
                    self.stats.noop_transitions_dropped += 1;
                    return;
                }
                let key = (resource_id, subresource);
                if let Some((orig_before, prev_after, order)) = self.pending_transitions.get(&key).copied() {
                    if prev_after == before {
                        // Collapse A -> B followed by B -> C into A -> C.
                        self.stats.transitions_merged += 1;
                        if orig_before == after {
                            // Full round-trip A -> B -> A cancels out completely!
                            self.pending_transitions.remove(&key);
                            self.stats.noop_transitions_dropped += 1;
                        } else {
                            self.pending_transitions.insert(key, (orig_before, after, order));
                        }
                    } else {
                        // Overwrite with latest target state while retaining original before state.
                        self.stats.transitions_merged += 1;
                        self.pending_transitions.insert(key, (orig_before, after, order));
                    }
                } else {
                    let order = self.order_counter;
                    self.order_counter += 1;
                    self.pending_transitions.insert(key, (before, after, order));
                }
            }
            ResourceBarrier::Uav { resource_id } => match resource_id {
                None => {
                    if self.has_global_uav {
                        self.stats.uavs_deduplicated += 1;
                    } else {
                        // Global UAV subsumes all per-resource UAV barriers in this batch.
                        self.stats.uavs_deduplicated += self.pending_uavs.len();
                        self.pending_uavs.clear();
                        self.has_global_uav = true;
                    }
                }
                Some(id) => {
                    if self.has_global_uav || !self.pending_uavs.insert(id) {
                        self.stats.uavs_deduplicated += 1;
                    }
                }
            },
            ResourceBarrier::Aliasing {
                before_resource_id,
                after_resource_id,
            } => {
                let pair = (before_resource_id, after_resource_id);
                if !self.pending_aliasing.contains(&pair) {
                    self.pending_aliasing.push(pair);
                }
            }
        }
    }

    /// Flush all coalesced barriers into a minimal deterministic vector ready for
    /// a single `ResourceBarrier(count, ptr)` GPU call.
    pub fn flush(&mut self) -> Vec<ResourceBarrier> {
        let mut transitions: Vec<((u64, u32), ResourceState, ResourceState, usize)> = self
            .pending_transitions
            .drain()
            .map(|(k, (b, a, ord))| (k, b, a, ord))
            .collect();
        transitions.sort_by_key(|t| t.3);

        let mut out = Vec::with_capacity(
            transitions.len()
                + self.pending_aliasing.len()
                + if self.has_global_uav {
                    1
                } else {
                    self.pending_uavs.len()
                },
        );

        for ((resource_id, subresource), before, after, _) in transitions {
            out.push(ResourceBarrier::Transition {
                resource_id,
                subresource,
                before,
                after,
            });
        }

        if self.has_global_uav {
            out.push(ResourceBarrier::Uav { resource_id: None });
            self.has_global_uav = false;
        } else {
            let mut uav_ids: Vec<u64> = self.pending_uavs.drain().collect();
            uav_ids.sort_unstable();
            for id in uav_ids {
                out.push(ResourceBarrier::Uav {
                    resource_id: Some(id),
                });
            }
        }

        for (before_resource_id, after_resource_id) in self.pending_aliasing.drain(..) {
            out.push(ResourceBarrier::Aliasing {
                before_resource_id,
                after_resource_id,
            });
        }

        self.order_counter = 0;
        self.stats.emitted += out.len();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_chained_transitions_and_cancels_round_trips() {
        let mut batcher = BarrierBatcher::new();
        // Resource 1: RT -> UAV -> SRV collapses to RT -> SRV.
        batcher.push(ResourceBarrier::Transition {
            resource_id: 1,
            subresource: ALL_SUBRESOURCES,
            before: ResourceState::RENDER_TARGET,
            after: ResourceState::UNORDERED_ACCESS,
        });
        batcher.push(ResourceBarrier::Transition {
            resource_id: 1,
            subresource: ALL_SUBRESOURCES,
            before: ResourceState::UNORDERED_ACCESS,
            after: ResourceState::PIXEL_SHADER_RESOURCE,
        });

        // Resource 2: SRV -> UAV -> SRV cancels completely!
        batcher.push(ResourceBarrier::Transition {
            resource_id: 2,
            subresource: 0,
            before: ResourceState::PIXEL_SHADER_RESOURCE,
            after: ResourceState::UNORDERED_ACCESS,
        });
        batcher.push(ResourceBarrier::Transition {
            resource_id: 2,
            subresource: 0,
            before: ResourceState::UNORDERED_ACCESS,
            after: ResourceState::PIXEL_SHADER_RESOURCE,
        });

        // Resource 3: no-op transition dropped.
        batcher.push(ResourceBarrier::Transition {
            resource_id: 3,
            subresource: 0,
            before: ResourceState::COPY_DEST,
            after: ResourceState::COPY_DEST,
        });

        let flushed = batcher.flush();
        assert_eq!(
            flushed,
            vec![ResourceBarrier::Transition {
                resource_id: 1,
                subresource: ALL_SUBRESOURCES,
                before: ResourceState::RENDER_TARGET,
                after: ResourceState::PIXEL_SHADER_RESOURCE,
            }]
        );
        let stats = batcher.stats();
        assert_eq!(stats.submitted, 5);
        assert_eq!(stats.emitted, 1);
        assert_eq!(stats.total_eliminated(), 4);
    }

    #[test]
    fn deduplicates_uavs_and_global_uav_subsumes_specific() {
        let mut batcher = BarrierBatcher::new();
        batcher.push(ResourceBarrier::Uav { resource_id: Some(10) });
        batcher.push(ResourceBarrier::Uav { resource_id: Some(10) });
        batcher.push(ResourceBarrier::Uav { resource_id: Some(20) });
        batcher.push(ResourceBarrier::Uav { resource_id: None });
        batcher.push(ResourceBarrier::Uav { resource_id: Some(30) });

        let flushed = batcher.flush();
        assert_eq!(flushed, vec![ResourceBarrier::Uav { resource_id: None }]);
        assert_eq!(batcher.stats().uavs_deduplicated, 4);
    }
}
