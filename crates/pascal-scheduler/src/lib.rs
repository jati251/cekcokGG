//! Pascal GP107 Single-Queue Coalescer, Barrier Coalescer, and Micro-Draw Batcher.
//!
//! Pascal (GP107 / GTX 1050 Ti) lacks fine-grained hardware preemption between
//! Async Compute and Direct Graphics queues: submitting concurrent multi-queue
//! workloads triggers costly driver/hardware context-switch stalls. This crate:
//! 1. Folds Async Compute + Graphics + Copy streams into a single ordered Direct
//!    Queue (`SingleQueueScheduler`).
//! 2. Deduplicates and merges redundant UAV & resource state transition barriers
//!    (`BarrierBatcher`).
//! 3. Batches consecutive identical-PSO small draws into `ExecuteIndirect` calls
//!    (`MicroDrawBatcher`).

pub mod barrier;
pub mod micro_draw;
pub mod queue;

pub use barrier::{BarrierBatcher, BarrierCoalesceStats, ResourceBarrier, ResourceState};
pub use micro_draw::{
    BatchedIndirectDraw, DrawCommand, IndirectDrawArgs, MicroDrawBatcher, MicroDrawStats,
    PipelineKey, SubmittedDraw,
};
pub use queue::{
    CoalesceStats, CoalescedCommand, CommandNode, FenceDependency, QueueKind, ScheduleError,
    SingleQueueScheduler,
};
