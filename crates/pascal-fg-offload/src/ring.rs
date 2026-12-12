//! Cross-Adapter Shared Resource Ring (`D3D12_HEAP_FLAG_SHARED_CROSS_ADAPTER`)
//! for 30 -> 60 FPS dGPU -> iGPU frame-generation handoff.

/// D3D12 requires cross-adapter shared textures to use row-major layout with
/// 64 KiB heap alignment and 256-byte row pitch alignment.
pub const CROSS_ADAPTER_HEAP_ALIGNMENT: usize = 64 * 1024;
pub const CROSS_ADAPTER_ROW_PITCH_ALIGNMENT: usize = 256;

/// Lifecycle state of one slot in the cross-adapter transfer ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotState {
    Free,
    RenderingOnDgpu,
    ReadyForIgpu,
    InterpolatingOnIgpu,
    Presenting,
}

/// Metadata for a single ring slot carrying color + motion vectors + depth across PCIe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RingSlot {
    pub index: usize,
    pub state: SlotState,
    pub frame_id: u64,
    /// Shared fence value signaled by Pascal dGPU when copy to shared heap finishes.
    pub dgpu_signal_fence: u64,
    /// Shared fence value signaled by iGPU when interpolated frame + real frame finish presenting.
    pub igpu_complete_fence: u64,
}

/// Telemetry for cross-adapter transfer ring operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RingStats {
    pub frames_submitted: u64,
    pub frames_interpolated: u64,
    pub frames_dropped_ring_full: u64,
    pub per_slot_bytes: usize,
    pub total_shared_heap_bytes: usize,
}

/// Errors returned by invalid ring state transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingError {
    RingFull,
    InvalidSlotIndex(usize),
    InvalidState { expected: SlotState, actual: SlotState },
}

/// Align `value` up to a power-of-two `alignment`.
#[inline]
pub const fn align_up(value: usize, alignment: usize) -> usize {
    (value + alignment - 1) & !(alignment - 1)
}

/// Computes the exact 64 KiB-aligned shared heap footprint for one cross-adapter
/// payload (R10G10A10A2 color + RG16F motion vectors + R32F depth).
pub const fn compute_cross_adapter_slot_bytes(width: u32, height: u32) -> usize {
    let w = width as usize;
    let h = height as usize;
    // Color: R10G10A10A2_UNORM (4 bytes/px) — bandwidth-friendly for PCIe 3.0 x16.
    let color_pitch = align_up(w * 4, CROSS_ADAPTER_ROW_PITCH_ALIGNMENT);
    let color_bytes = align_up(color_pitch * h, CROSS_ADAPTER_HEAP_ALIGNMENT);
    // Motion vectors: RG16F / RG16_SNORM (4 bytes/px).
    let mv_pitch = align_up(w * 4, CROSS_ADAPTER_ROW_PITCH_ALIGNMENT);
    let mv_bytes = align_up(mv_pitch * h, CROSS_ADAPTER_HEAP_ALIGNMENT);
    // Depth: R32F (4 bytes/px).
    let depth_pitch = align_up(w * 4, CROSS_ADAPTER_ROW_PITCH_ALIGNMENT);
    let depth_bytes = align_up(depth_pitch * h, CROSS_ADAPTER_HEAP_ALIGNMENT);

    color_bytes + mv_bytes + depth_bytes
}

/// Triple-buffered (or N-buffered) shared cross-adapter ring connecting the
/// producer (Pascal dGPU) and consumer (idle Intel/AMD iGPU).
#[derive(Debug, Clone)]
pub struct CrossAdapterRing {
    width: u32,
    height: u32,
    slots: Vec<RingSlot>,
    write_cursor: usize,
    read_cursor: usize,
    next_fence_value: u64,
    stats: RingStats,
}

impl CrossAdapterRing {
    /// Create a cross-adapter ring with `ring_len` slots (recommended: 3 for
    /// 30 -> 60 FPS pipelined interpolation with minimal latency).
    pub fn new(width: u32, height: u32, ring_len: usize) -> Self {
        assert!(width > 0 && height > 0, "dimensions must be non-zero");
        assert!(ring_len >= 2, "cross-adapter ring requires at least 2 slots");

        let per_slot_bytes = compute_cross_adapter_slot_bytes(width, height);
        let slots = (0..ring_len)
            .map(|index| RingSlot {
                index,
                state: SlotState::Free,
                frame_id: 0,
                dgpu_signal_fence: 0,
                igpu_complete_fence: 0,
            })
            .collect();

        Self {
            width,
            height,
            slots,
            write_cursor: 0,
            read_cursor: 0,
            next_fence_value: 1,
            stats: RingStats {
                per_slot_bytes,
                total_shared_heap_bytes: per_slot_bytes * ring_len,
                ..Default::default()
            },
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn stats(&self) -> RingStats {
        self.stats
    }

    pub fn slot(&self, idx: usize) -> Option<&RingSlot> {
        self.slots.get(idx)
    }

    /// Producer (Pascal dGPU) acquires the next free slot for `frame_id`.
    pub fn acquire_for_dgpu(&mut self, frame_id: u64) -> Result<usize, RingError> {
        let idx = self.write_cursor;
        if self.slots[idx].state != SlotState::Free {
            self.stats.frames_dropped_ring_full += 1;
            return Err(RingError::RingFull);
        }
        self.slots[idx].state = SlotState::RenderingOnDgpu;
        self.slots[idx].frame_id = frame_id;
        self.write_cursor = (self.write_cursor + 1) % self.slots.len();
        Ok(idx)
    }

    /// Producer (Pascal dGPU) finishes copying color+MV+depth to the shared heap
    /// and signals a cross-adapter fence value for the iGPU to wait on.
    pub fn submit_from_dgpu(&mut self, slot_idx: usize) -> Result<u64, RingError> {
        let slot = self
            .slots
            .get_mut(slot_idx)
            .ok_or(RingError::InvalidSlotIndex(slot_idx))?;
        if slot.state != SlotState::RenderingOnDgpu {
            return Err(RingError::InvalidState {
                expected: SlotState::RenderingOnDgpu,
                actual: slot.state,
            });
        }
        let fence = self.next_fence_value;
        self.next_fence_value += 1;
        slot.dgpu_signal_fence = fence;
        slot.state = SlotState::ReadyForIgpu;
        self.stats.frames_submitted += 1;
        Ok(fence)
    }

    /// Consumer (iGPU) acquires the next ready slot for optical-flow interpolation.
    pub fn acquire_for_igpu(&mut self) -> Option<RingSlot> {
        let idx = self.read_cursor;
        if self.slots[idx].state != SlotState::ReadyForIgpu {
            return None;
        }
        self.slots[idx].state = SlotState::InterpolatingOnIgpu;
        self.read_cursor = (self.read_cursor + 1) % self.slots.len();
        Some(self.slots[idx])
    }

    /// Consumer (iGPU) finishes interpolation + presentation and releases the slot back to `Free`.
    pub fn complete_on_igpu(&mut self, slot_idx: usize) -> Result<u64, RingError> {
        let slot = self
            .slots
            .get_mut(slot_idx)
            .ok_or(RingError::InvalidSlotIndex(slot_idx))?;
        if slot.state != SlotState::InterpolatingOnIgpu {
            return Err(RingError::InvalidState {
                expected: SlotState::InterpolatingOnIgpu,
                actual: slot.state,
            });
        }
        let fence = self.next_fence_value;
        self.next_fence_value += 1;
        slot.igpu_complete_fence = fence;
        slot.state = SlotState::Free;
        self.stats.frames_interpolated += 1;
        Ok(fence)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_heap_footprint_is_64kb_aligned_and_reasonable() {
        let bytes = compute_cross_adapter_slot_bytes(1600, 900);
        assert_eq!(bytes % CROSS_ADAPTER_HEAP_ALIGNMENT, 0);
        // 3 buffers * ~5.76 MB each => ~17.5 MiB per slot.
        let mib = bytes as f64 / (1024.0 * 1024.0);
        assert!(mib > 15.0 && mib < 20.0, "unexpected slot size: {mib:.2} MiB");
    }

    #[test]
    fn ring_full_backpressure_and_fifo_recycling() {
        let mut ring = CrossAdapterRing::new(1600, 900, 3);

        // Fill all 3 slots on Pascal dGPU.
        let s0 = ring.acquire_for_dgpu(1).unwrap();
        let f0 = ring.submit_from_dgpu(s0).unwrap();
        let s1 = ring.acquire_for_dgpu(2).unwrap();
        let f1 = ring.submit_from_dgpu(s1).unwrap();
        let s2 = ring.acquire_for_dgpu(3).unwrap();
        let _f2 = ring.submit_from_dgpu(s2).unwrap();
        assert!(f1 > f0);

        // 4th acquire must return RingFull and increment drop counter.
        assert_eq!(ring.acquire_for_dgpu(4), Err(RingError::RingFull));
        assert_eq!(ring.stats().frames_dropped_ring_full, 1);

        // iGPU consumes slot 0 and completes it -> slot 0 becomes Free again.
        let consumed = ring.acquire_for_igpu().unwrap();
        assert_eq!(consumed.index, 0);
        assert_eq!(consumed.frame_id, 1);
        ring.complete_on_igpu(consumed.index).unwrap();

        let s3 = ring.acquire_for_dgpu(5).unwrap();
        assert_eq!(s3, 0);
        assert_eq!(ring.stats().frames_interpolated, 1);
    }
}
