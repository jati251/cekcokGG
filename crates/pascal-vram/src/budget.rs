//! 4GB VRAM Budget Manager for PascalForge (GTX 1050 Ti / GP107).
//!
//! Enforces strict VRAM thresholds tailored to a 4096 MiB GDDR5 framebuffer
//! (where Windows DWM + WDDM reserve ~350-450 MiB):
//! - Soft limit:       3200 MiB (begin trimming unseen mips & transcoding)
//! - Hard ceiling:     3450 MiB (block non-essential VRAM growth, aggressive eviction)
//! - Critical ceiling: 3650 MiB (emergency demotion to System RAM to avoid DXGI_ERROR_DEVICE_REMOVED / WDDM thrashing)

use std::collections::HashMap;
use std::fmt;

pub const MIB: u64 = 1024 * 1024;

pub const DEFAULT_TOTAL_VRAM_MIB: u64 = 4096;
pub const DEFAULT_SOFT_LIMIT_MIB: u64 = 3200;
pub const DEFAULT_HARD_CEILING_MIB: u64 = 3450;
pub const DEFAULT_CRITICAL_CEILING_MIB: u64 = 3650;
pub const DEFAULT_HYSTERESIS_MIB: u64 = 96;

/// Configuration thresholds for the VRAM budget manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VramBudgetConfig {
    pub total_vram_bytes: u64,
    pub soft_limit_bytes: u64,
    pub hard_ceiling_bytes: u64,
    pub critical_ceiling_bytes: u64,
    pub hysteresis_bytes: u64,
}

impl VramBudgetConfig {
    /// Default budget thresholds tuned for a 4 GB GTX 1050 Ti (GP107).
    pub const fn pascal_4gb() -> Self {
        Self {
            total_vram_bytes: DEFAULT_TOTAL_VRAM_MIB * MIB,
            soft_limit_bytes: DEFAULT_SOFT_LIMIT_MIB * MIB,
            hard_ceiling_bytes: DEFAULT_HARD_CEILING_MIB * MIB,
            critical_ceiling_bytes: DEFAULT_CRITICAL_CEILING_MIB * MIB,
            hysteresis_bytes: DEFAULT_HYSTERESIS_MIB * MIB,
        }
    }

    /// Construct a custom budget configuration from MiB values.
    pub const fn from_mib(
        total_mib: u64,
        soft_limit_mib: u64,
        hard_ceiling_mib: u64,
        critical_ceiling_mib: u64,
        hysteresis_mib: u64,
    ) -> Self {
        Self {
            total_vram_bytes: total_mib * MIB,
            soft_limit_bytes: soft_limit_mib * MIB,
            hard_ceiling_bytes: hard_ceiling_mib * MIB,
            critical_ceiling_bytes: critical_ceiling_mib * MIB,
            hysteresis_bytes: hysteresis_mib * MIB,
        }
    }
}

impl Default for VramBudgetConfig {
    fn default() -> Self {
        Self::pascal_4gb()
    }
}

/// Hysteresis-protected VRAM pressure state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PressureState {
    /// Below soft limit (or below soft limit minus hysteresis when recovering).
    Normal,
    /// At or above soft limit (3200 MiB default); trim unseen mips and prefer BC1/packed formats.
    Pressure,
    /// At or above critical ceiling (3650 MiB default); emergency eviction to System RAM.
    Critical,
}

/// Actionable hint derived from current VRAM usage and pressure state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecommendedAction {
    /// Headroom is healthy; mip restoration and normal streaming are allowed.
    None,
    /// Soft limit crossed; evict unseen Mip 0/1 and transcode distant BC7 to BC1.
    TrimUnseenMips,
    /// Hard ceiling (3450 MiB) crossed; block new optional VRAM allocations and evict aggressively.
    EvictAggressively,
    /// Critical ceiling (3650 MiB) crossed; emergency demotion to System RAM.
    EmergencyDropToSysRam,
}

/// Logical category of a tracked GPU allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum ResourceCategory {
    RenderTarget = 0,
    TextureMip = 1,
    GeometryBuffer = 2,
    ConstantBuffer = 3,
    AccelerationStructure = 4,
    ScratchAndUpload = 5,
    ShaderAndPipeline = 6,
    Other = 7,
}

impl ResourceCategory {
    pub const COUNT: usize = 8;
}

/// Physical residency of an allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResidencyLocation {
    /// Resident in dedicated 4 GB GDDR5 VRAM.
    DeviceLocalVram,
    /// Demoted / spilled to host System RAM (accessible over PCIe 3.0 x16).
    SystemRamFallback,
}

/// Opaque handle for an allocation tracked by [`VramBudgetManager`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AllocationId(pub u64);

/// Metadata for a tracked GPU resource allocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VramAllocation {
    pub id: AllocationId,
    pub name: String,
    pub category: ResourceCategory,
    pub size_bytes: u64,
    pub residency: ResidencyLocation,
    pub evictable: bool,
    pub last_used_frame: u64,
}

/// Errors returned by budget-checked operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VramError {
    /// Allocation handle was not found.
    NotFound(AllocationId),
    /// Promoting or allocating would exceed the hard ceiling.
    HardCeilingExceeded {
        requested_bytes: u64,
        available_to_hard_bytes: u64,
    },
}

impl fmt::Display for VramError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(id) => write!(f, "VRAM allocation {:?} not found", id),
            Self::HardCeilingExceeded {
                requested_bytes,
                available_to_hard_bytes,
            } => write!(
                f,
                "VRAM hard ceiling exceeded: requested {} bytes, only {} bytes available",
                requested_bytes, available_to_hard_bytes
            ),
        }
    }
}

impl std::error::Error for VramError {}

/// Point-in-time telemetry snapshot of VRAM residency and pressure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetSnapshot {
    pub resident_vram_bytes: u64,
    pub sysram_fallback_bytes: u64,
    pub total_vram_bytes: u64,
    pub soft_limit_bytes: u64,
    pub hard_ceiling_bytes: u64,
    pub critical_ceiling_bytes: u64,
    pub state: PressureState,
    pub hard_ceiling_exceeded: bool,
    pub headroom_to_soft_bytes: u64,
    pub headroom_to_hard_bytes: u64,
    pub allocation_count: usize,
    pub peak_vram_bytes: u64,
    pub category_vram_bytes: [u64; ResourceCategory::COUNT],
}

/// Tracks VRAM allocations, System RAM fallbacks, and hysteresis pressure transitions.
#[derive(Debug, Clone)]
pub struct VramBudgetManager {
    config: VramBudgetConfig,
    next_id: u64,
    allocations: HashMap<AllocationId, VramAllocation>,
    resident_vram_bytes: u64,
    sysram_fallback_bytes: u64,
    peak_vram_bytes: u64,
    category_vram_bytes: [u64; ResourceCategory::COUNT],
    state: PressureState,
}

impl VramBudgetManager {
    /// Create a new budget manager with the given configuration.
    pub fn new(config: VramBudgetConfig) -> Self {
        Self {
            config,
            next_id: 1,
            allocations: HashMap::new(),
            resident_vram_bytes: 0,
            sysram_fallback_bytes: 0,
            peak_vram_bytes: 0,
            category_vram_bytes: [0; ResourceCategory::COUNT],
            state: PressureState::Normal,
        }
    }

    /// Create a budget manager pre-configured for the GTX 1050 Ti 4 GB profile.
    pub fn pascal_4gb() -> Self {
        Self::new(VramBudgetConfig::pascal_4gb())
    }

    pub fn config(&self) -> VramBudgetConfig {
        self.config
    }

    pub fn state(&self) -> PressureState {
        self.state
    }

    pub fn resident_vram_bytes(&self) -> u64 {
        self.resident_vram_bytes
    }

    pub fn sysram_fallback_bytes(&self) -> u64 {
        self.sysram_fallback_bytes
    }

    pub fn peak_vram_bytes(&self) -> u64 {
        self.peak_vram_bytes
    }

    pub fn is_hard_ceiling_exceeded(&self) -> bool {
        self.resident_vram_bytes >= self.config.hard_ceiling_bytes
    }

    pub fn headroom_to_soft_bytes(&self) -> u64 {
        self.config
            .soft_limit_bytes
            .saturating_sub(self.resident_vram_bytes)
    }

    pub fn headroom_to_hard_bytes(&self) -> u64 {
        self.config
            .hard_ceiling_bytes
            .saturating_sub(self.resident_vram_bytes)
    }

    pub fn bytes_over_soft_limit(&self) -> u64 {
        self.resident_vram_bytes
            .saturating_sub(self.config.soft_limit_bytes)
    }

    pub fn bytes_over_hard_ceiling(&self) -> u64 {
        self.resident_vram_bytes
            .saturating_sub(self.config.hard_ceiling_bytes)
    }

    /// Returns true if allocating `bytes` in VRAM stays strictly below the hard ceiling.
    pub fn can_allocate_vram(&self, bytes: u64) -> bool {
        self.resident_vram_bytes.saturating_add(bytes) < self.config.hard_ceiling_bytes
    }

    /// Returns the recommended runtime action based on current state and hard ceiling.
    pub fn recommended_action(&self) -> RecommendedAction {
        match self.state {
            PressureState::Critical => RecommendedAction::EmergencyDropToSysRam,
            PressureState::Pressure if self.is_hard_ceiling_exceeded() => {
                RecommendedAction::EvictAggressively
            }
            PressureState::Pressure => RecommendedAction::TrimUnseenMips,
            PressureState::Normal if self.is_hard_ceiling_exceeded() => {
                RecommendedAction::EvictAggressively
            }
            PressureState::Normal => RecommendedAction::None,
        }
    }

    /// Register a new allocation in VRAM or System RAM and update pressure state.
    pub fn allocate(
        &mut self,
        name: impl Into<String>,
        category: ResourceCategory,
        size_bytes: u64,
        residency: ResidencyLocation,
        evictable: bool,
        frame: u64,
    ) -> AllocationId {
        let id = AllocationId(self.next_id);
        self.next_id += 1;

        match residency {
            ResidencyLocation::DeviceLocalVram => {
                self.resident_vram_bytes = self.resident_vram_bytes.saturating_add(size_bytes);
                self.category_vram_bytes[category as usize] =
                    self.category_vram_bytes[category as usize].saturating_add(size_bytes);
                if self.resident_vram_bytes > self.peak_vram_bytes {
                    self.peak_vram_bytes = self.resident_vram_bytes;
                }
            }
            ResidencyLocation::SystemRamFallback => {
                self.sysram_fallback_bytes = self.sysram_fallback_bytes.saturating_add(size_bytes);
            }
        }

        self.allocations.insert(
            id,
            VramAllocation {
                id,
                name: name.into(),
                category,
                size_bytes,
                residency,
                evictable,
                last_used_frame: frame,
            },
        );

        self.update_state();
        id
    }

    /// Free a tracked allocation and update pressure state.
    pub fn free(&mut self, id: AllocationId) -> Option<VramAllocation> {
        let alloc = self.allocations.remove(&id)?;
        match alloc.residency {
            ResidencyLocation::DeviceLocalVram => {
                self.resident_vram_bytes = self.resident_vram_bytes.saturating_sub(alloc.size_bytes);
                self.category_vram_bytes[alloc.category as usize] = self.category_vram_bytes
                    [alloc.category as usize]
                    .saturating_sub(alloc.size_bytes);
            }
            ResidencyLocation::SystemRamFallback => {
                self.sysram_fallback_bytes =
                    self.sysram_fallback_bytes.saturating_sub(alloc.size_bytes);
            }
        }
        self.update_state();
        Some(alloc)
    }

    /// Demote an evictable VRAM allocation to System RAM. Returns `true` if moved.
    pub fn demote_to_sysram(&mut self, id: AllocationId) -> bool {
        let Some(alloc) = self.allocations.get_mut(&id) else {
            return false;
        };
        if !alloc.evictable || alloc.residency == ResidencyLocation::SystemRamFallback {
            return false;
        }
        let size = alloc.size_bytes;
        let cat = alloc.category as usize;
        alloc.residency = ResidencyLocation::SystemRamFallback;

        self.resident_vram_bytes = self.resident_vram_bytes.saturating_sub(size);
        self.category_vram_bytes[cat] = self.category_vram_bytes[cat].saturating_sub(size);
        self.sysram_fallback_bytes = self.sysram_fallback_bytes.saturating_add(size);

        self.update_state();
        true
    }

    /// Promote a System RAM allocation back into VRAM if doing so stays below the hard ceiling.
    pub fn promote_to_vram(&mut self, id: AllocationId, frame: u64) -> Result<bool, VramError> {
        let (size, cat, already_vram) = match self.allocations.get(&id) {
            Some(a) => (
                a.size_bytes,
                a.category as usize,
                a.residency == ResidencyLocation::DeviceLocalVram,
            ),
            None => return Err(VramError::NotFound(id)),
        };

        if already_vram {
            return Ok(false);
        }

        if !self.can_allocate_vram(size) {
            return Err(VramError::HardCeilingExceeded {
                requested_bytes: size,
                available_to_hard_bytes: self.headroom_to_hard_bytes(),
            });
        }

        let alloc = self.allocations.get_mut(&id).expect("checked above");
        alloc.residency = ResidencyLocation::DeviceLocalVram;
        alloc.last_used_frame = frame;

        self.sysram_fallback_bytes = self.sysram_fallback_bytes.saturating_sub(size);
        self.resident_vram_bytes = self.resident_vram_bytes.saturating_add(size);
        self.category_vram_bytes[cat] = self.category_vram_bytes[cat].saturating_add(size);
        if self.resident_vram_bytes > self.peak_vram_bytes {
            self.peak_vram_bytes = self.resident_vram_bytes;
        }

        self.update_state();
        Ok(true)
    }

    /// Update the last-used frame of a tracked allocation.
    pub fn touch(&mut self, id: AllocationId, frame: u64) -> bool {
        if let Some(alloc) = self.allocations.get_mut(&id) {
            alloc.last_used_frame = frame;
            true
        } else {
            false
        }
    }

    /// Look up an allocation by ID.
    pub fn get(&self, id: AllocationId) -> Option<&VramAllocation> {
        self.allocations.get(&id)
    }

    /// Return all evictable VRAM-resident allocations sorted from least-recently-used to most-recently-used.
    pub fn eviction_candidates(&self) -> Vec<AllocationId> {
        let mut candidates: Vec<&VramAllocation> = self
            .allocations
            .values()
            .filter(|a| a.evictable && a.residency == ResidencyLocation::DeviceLocalVram)
            .collect();
        candidates.sort_by(|a, b| {
            a.last_used_frame
                .cmp(&b.last_used_frame)
                .then_with(|| b.size_bytes.cmp(&a.size_bytes))
                .then_with(|| a.id.cmp(&b.id))
        });
        candidates.into_iter().map(|a| a.id).collect()
    }

    /// Capture a telemetry snapshot of the current VRAM budget state.
    pub fn snapshot(&self) -> BudgetSnapshot {
        BudgetSnapshot {
            resident_vram_bytes: self.resident_vram_bytes,
            sysram_fallback_bytes: self.sysram_fallback_bytes,
            total_vram_bytes: self.config.total_vram_bytes,
            soft_limit_bytes: self.config.soft_limit_bytes,
            hard_ceiling_bytes: self.config.hard_ceiling_bytes,
            critical_ceiling_bytes: self.config.critical_ceiling_bytes,
            state: self.state,
            hard_ceiling_exceeded: self.is_hard_ceiling_exceeded(),
            headroom_to_soft_bytes: self.headroom_to_soft_bytes(),
            headroom_to_hard_bytes: self.headroom_to_hard_bytes(),
            allocation_count: self.allocations.len(),
            peak_vram_bytes: self.peak_vram_bytes,
            category_vram_bytes: self.category_vram_bytes,
        }
    }

    /// Hysteresis state machine update.
    ///
    /// - Rising edges trigger immediately at `soft_limit_bytes` and `critical_ceiling_bytes`.
    /// - Falling edges require dropping by `hysteresis_bytes` below the threshold to prevent
    ///   per-frame oscillation.
    fn update_state(&mut self) {
        let used = self.resident_vram_bytes;
        let soft = self.config.soft_limit_bytes;
        let critical = self.config.critical_ceiling_bytes;
        let hyst = self.config.hysteresis_bytes;

        let soft_exit = soft.saturating_sub(hyst);
        let critical_exit = critical.saturating_sub(hyst);

        self.state = match self.state {
            PressureState::Normal => {
                if used >= critical {
                    PressureState::Critical
                } else if used >= soft {
                    PressureState::Pressure
                } else {
                    PressureState::Normal
                }
            }
            PressureState::Pressure => {
                if used >= critical {
                    PressureState::Critical
                } else if used <= soft_exit {
                    PressureState::Normal
                } else {
                    PressureState::Pressure
                }
            }
            PressureState::Critical => {
                if used <= soft_exit {
                    PressureState::Normal
                } else if used <= critical_exit {
                    PressureState::Pressure
                } else {
                    PressureState::Critical
                }
            }
        };
    }
}
