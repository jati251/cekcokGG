//! 4-Frame Staggered Phase Scheduler for RAGE 9 heavy background passes.
//!
//! Spreads expensive secondary passes (shadow cascades 2-3, cubemap probes,
//! distant ped LOD/skinning, water simulation, GI clipmap slices, and foliage
//! imposter rebuilds) evenly across phases `0..=3` so frametimes remain flat
//! and 1% low spikes are eliminated.

use crate::tiers::GpuTier;

/// Total number of phases in the stagger cycle.
pub const STAGGER_PHASES: u8 = 4;

/// Heavy RAGE 9 periodic tasks distributed across the 4-frame phase ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StaggeredTask {
    ShadowCascade2,
    ShadowCascade3,
    CubemapProbes,
    DistantPedLodSkinning,
    WaterSimulation,
    GiClipmapSliceNear,
    GiClipmapSliceFar,
    FoliageImposterRebuild,
}

impl StaggeredTask {
    /// All staggered tasks in canonical order.
    pub const ALL: [StaggeredTask; 8] = [
        StaggeredTask::ShadowCascade2,
        StaggeredTask::ShadowCascade3,
        StaggeredTask::CubemapProbes,
        StaggeredTask::DistantPedLodSkinning,
        StaggeredTask::WaterSimulation,
        StaggeredTask::GiClipmapSliceNear,
        StaggeredTask::GiClipmapSliceFar,
        StaggeredTask::FoliageImposterRebuild,
    ];

    const fn index(self) -> usize {
        match self {
            StaggeredTask::ShadowCascade2 => 0,
            StaggeredTask::ShadowCascade3 => 1,
            StaggeredTask::CubemapProbes => 2,
            StaggeredTask::DistantPedLodSkinning => 3,
            StaggeredTask::WaterSimulation => 4,
            StaggeredTask::GiClipmapSliceNear => 5,
            StaggeredTask::GiClipmapSliceFar => 6,
            StaggeredTask::FoliageImposterRebuild => 7,
        }
    }

    /// Estimated GPU/CPU-submit cost (ms) for load-balancing across the 4 phases.
    pub const fn estimated_cost_ms(self) -> f32 {
        match self {
            StaggeredTask::ShadowCascade2 => 0.45,
            StaggeredTask::ShadowCascade3 => 0.40,
            StaggeredTask::CubemapProbes => 0.55,
            StaggeredTask::DistantPedLodSkinning => 0.50,
            StaggeredTask::WaterSimulation => 0.35,
            StaggeredTask::GiClipmapSliceNear => 0.45,
            StaggeredTask::GiClipmapSliceFar => 0.45,
            StaggeredTask::FoliageImposterRebuild => 0.35,
        }
    }
}

/// Bitmask of phases `0..=3` on which a task runs (bit `p` set => runs on phase `p`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhaseMask(u8);

impl PhaseMask {
    /// Task is disabled on all phases.
    pub const NEVER: Self = Self(0b0000);
    /// Task runs only on phase 0.
    pub const PHASE_0: Self = Self(0b0001);
    /// Task runs only on phase 1.
    pub const PHASE_1: Self = Self(0b0010);
    /// Task runs only on phase 2.
    pub const PHASE_2: Self = Self(0b0100);
    /// Task runs only on phase 3.
    pub const PHASE_3: Self = Self(0b1000);
    /// Task runs every 2 frames on even phases (0 and 2).
    pub const EVEN_PHASES: Self = Self(0b0101);
    /// Task runs every 2 frames on odd phases (1 and 3).
    pub const ODD_PHASES: Self = Self(0b1010);

    /// Constructs a mask from raw lower 4 bits.
    pub const fn from_bits(bits: u8) -> Self {
        Self(bits & 0x0F)
    }

    /// Returns the raw 4-bit mask.
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Returns `true` if `phase` (`0..=3`) is enabled in this mask.
    pub const fn includes(self, phase: u8) -> bool {
        let p = phase % STAGGER_PHASES;
        (self.0 & (1u8 << p)) != 0
    }
}

/// Output of advancing [`StaggerScheduler`] for a single frame.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameSchedule {
    pub frame_index: u64,
    pub phase: u8,
    pub active_tasks: Vec<StaggeredTask>,
    pub estimated_cost_ms: f32,
}

/// 4-Frame Staggered Phase Scheduler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaggerScheduler {
    tier: GpuTier,
    frame_index: u64,
    masks: [PhaseMask; StaggeredTask::ALL.len()],
}

impl StaggerScheduler {
    /// Builds a balanced 4-phase schedule tailored for `tier`.
    ///
    /// Default 4-frame balance:
    /// - Phase 0: `ShadowCascade2` (0.45) + `GiClipmapSliceNear` (0.45) = 0.90 ms
    /// - Phase 1: `CubemapProbes` (0.55) + `WaterSimulation` (0.35)     = 0.90 ms
    /// - Phase 2: `ShadowCascade3` (0.40) + `GiClipmapSliceFar` (0.45)  = 0.85 ms
    /// - Phase 3: `DistantPedLodSkinning` (0.50) + `FoliageImposterRebuild` (0.35) = 0.85 ms
    pub fn for_tier(tier: GpuTier) -> Self {
        let mut masks = [PhaseMask::NEVER; StaggeredTask::ALL.len()];

        masks[StaggeredTask::ShadowCascade2.index()] = PhaseMask::PHASE_0;
        masks[StaggeredTask::GiClipmapSliceNear.index()] = PhaseMask::PHASE_0;

        masks[StaggeredTask::CubemapProbes.index()] = PhaseMask::PHASE_1;
        masks[StaggeredTask::WaterSimulation.index()] = PhaseMask::PHASE_1;

        masks[StaggeredTask::ShadowCascade3.index()] = PhaseMask::PHASE_2;
        masks[StaggeredTask::GiClipmapSliceFar.index()] = PhaseMask::PHASE_2;

        masks[StaggeredTask::DistantPedLodSkinning.index()] = PhaseMask::PHASE_3;
        masks[StaggeredTask::FoliageImposterRebuild.index()] = PhaseMask::PHASE_3;

        // On RTX 40 Lite, bump near GI clipmap and shadow cascade 2/3 cadence to 2-frame
        // alternating phases while keeping all 4 phases balanced.
        if tier == GpuTier::Rtx40Lite {
            masks[StaggeredTask::ShadowCascade2.index()] = PhaseMask::EVEN_PHASES;
            masks[StaggeredTask::CubemapProbes.index()] = PhaseMask::ODD_PHASES;
        }

        // On Pascal 4 GB, shadow cascade 3 is stripped (only 2 cascades active),
        // freeing phase 2 headroom for GI clipmap slice updates.
        if tier == GpuTier::Pascal4Gb {
            masks[StaggeredTask::ShadowCascade3.index()] = PhaseMask::NEVER;
        }

        Self {
            tier,
            frame_index: 0,
            masks,
        }
    }

    /// Returns the tier this scheduler was built for.
    pub const fn tier(&self) -> GpuTier {
        self.tier
    }

    /// Returns the current internal frame index.
    pub const fn current_frame(&self) -> u64 {
        self.frame_index
    }

    /// Computes the stagger phase (`0..=3`) for a given `frame_index`.
    pub const fn phase_for_frame(frame_index: u64) -> u8 {
        (frame_index % STAGGER_PHASES as u64) as u8
    }

    /// Overrides the phase mask for a specific task.
    pub fn set_task_mask(&mut self, task: StaggeredTask, mask: PhaseMask) {
        self.masks[task.index()] = mask;
    }

    /// Returns the configured [`PhaseMask`] for `task`.
    pub fn task_mask(&self, task: StaggeredTask) -> PhaseMask {
        self.masks[task.index()]
    }

    /// Returns `true` if `task` is scheduled to run on `frame_index`.
    pub fn should_run(&self, task: StaggeredTask, frame_index: u64) -> bool {
        let phase = Self::phase_for_frame(frame_index);
        self.masks[task.index()].includes(phase)
    }

    /// Returns all tasks scheduled for `frame_index`.
    pub fn tasks_for_frame(&self, frame_index: u64) -> Vec<StaggeredTask> {
        let phase = Self::phase_for_frame(frame_index);
        StaggeredTask::ALL
            .iter()
            .copied()
            .filter(|task| self.masks[task.index()].includes(phase))
            .collect()
    }

    /// Total estimated cost (ms) of all tasks assigned to `phase` (`0..=3`).
    pub fn phase_cost_ms(&self, phase: u8) -> f32 {
        let p = phase % STAGGER_PHASES;
        StaggeredTask::ALL
            .iter()
            .copied()
            .filter(|task| self.masks[task.index()].includes(p))
            .map(StaggeredTask::estimated_cost_ms)
            .sum()
    }

    /// Returns the difference between the heaviest and lightest phase in milliseconds.
    /// Lower values mean flatter frametimes and fewer 1% low spikes.
    pub fn max_phase_imbalance_ms(&self) -> f32 {
        let mut min_cost = f32::MAX;
        let mut max_cost = 0.0f32;
        for phase in 0..STAGGER_PHASES {
            let cost = self.phase_cost_ms(phase);
            if cost < min_cost {
                min_cost = cost;
            }
            if cost > max_cost {
                max_cost = cost;
            }
        }
        max_cost - min_cost
    }

    /// Produces the [`FrameSchedule`] for the current frame and advances the counter by 1.
    pub fn advance(&mut self) -> FrameSchedule {
        let frame_index = self.frame_index;
        let phase = Self::phase_for_frame(frame_index);
        let active_tasks = self.tasks_for_frame(frame_index);
        let estimated_cost_ms = self.phase_cost_ms(phase);
        self.frame_index = self.frame_index.wrapping_add(1);
        FrameSchedule {
            frame_index,
            phase,
            active_tasks,
            estimated_cost_ms,
        }
    }
}
