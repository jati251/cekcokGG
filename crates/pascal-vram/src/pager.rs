//! Frustum-Aware Virtual Mip Pager for PascalForge (GTX 1050 Ti 4GB).
//!
//! Tracks per-texture visibility (`last_visible_frame`, `in_frustum`, `screen_coverage`)
//! and demotes high-resolution Mip 0 and Mip 1 tails to System RAM whenever a texture
//! has been unseen for > 60 frames or when [`VramBudgetManager`] enters Pressure/Critical.
//! When VRAM headroom returns under `PressureState::Normal`, visible textures are
//! cleanly restored within a per-frame PCIe upload budget.

use std::collections::HashMap;

use crate::budget::{
    AllocationId, MIB, PressureState, ResidencyLocation, ResourceCategory, VramBudgetManager,
};

pub const DEFAULT_UNSEEN_EVICT_FRAMES: u64 = 60;
pub const DEFAULT_RESTORE_HEADROOM_BYTES: u64 = 128 * MIB;
pub const DEFAULT_MAX_EVICTIONS_PER_FRAME: usize = 16;
pub const DEFAULT_MAX_RESTORES_PER_FRAME: usize = 8;
pub const DEFAULT_MAX_UPLOAD_BYTES_PER_FRAME: u64 = 32 * MIB;

/// Unique identifier for a texture managed by [`MipPager`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextureId(pub u64);

/// Eviction/restoration priority class. Lower numeric rank = evicted first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MipPriority {
    Decal = 0,
    Prop = 1,
    Environment = 2,
    Hero = 3,
    Ui = 4,
}

/// Residency state of a texture's top mip levels.
/// Mip 2..N (the streaming tail) always remain VRAM-resident so draws never stall.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MipResidency {
    /// Mip 0, Mip 1, and tail (Mip 2+) are all resident in VRAM.
    FullResident,
    /// Mip 0 is demoted to System RAM; Mip 1 and tail remain in VRAM.
    Mip0Evicted,
    /// Both Mip 0 and Mip 1 are demoted to System RAM; tail (Mip 2+) remains in VRAM.
    Mip0And1Evicted,
}

/// Configuration for [`MipPager`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MipPagerConfig {
    /// Evict Mip 0 & Mip 1 if unseen for strictly more than this many frames.
    pub unseen_evict_frames: u64,
    /// Minimum VRAM headroom below the soft limit required to restore evicted mips.
    pub restore_headroom_bytes: u64,
    /// Maximum non-critical evictions processed per frame.
    pub max_evictions_per_frame: usize,
    /// Maximum mip restore operations per frame.
    pub max_restores_per_frame: usize,
    /// Maximum bytes uploaded from System RAM back to VRAM per frame.
    pub max_upload_bytes_per_frame: u64,
}

impl MipPagerConfig {
    pub const fn pascal_4gb() -> Self {
        Self {
            unseen_evict_frames: DEFAULT_UNSEEN_EVICT_FRAMES,
            restore_headroom_bytes: DEFAULT_RESTORE_HEADROOM_BYTES,
            max_evictions_per_frame: DEFAULT_MAX_EVICTIONS_PER_FRAME,
            max_restores_per_frame: DEFAULT_MAX_RESTORES_PER_FRAME,
            max_upload_bytes_per_frame: DEFAULT_MAX_UPLOAD_BYTES_PER_FRAME,
        }
    }
}

impl Default for MipPagerConfig {
    fn default() -> Self {
        Self::pascal_4gb()
    }
}

/// Metadata for a texture tracked by [`MipPager`].
#[derive(Debug, Clone)]
pub struct TrackedTexture {
    pub id: TextureId,
    pub name: String,
    pub priority: MipPriority,
    pub mip0_bytes: u64,
    pub mip1_bytes: u64,
    pub tail_bytes: u64,
    pub residency: MipResidency,
    pub last_visible_frame: u64,
    pub in_frustum: bool,
    pub screen_coverage: f32,
    mip0_alloc: AllocationId,
    mip1_alloc: AllocationId,
    tail_alloc: AllocationId,
}

impl TrackedTexture {
    /// Bytes currently resident in VRAM for this texture.
    pub fn resident_vram_bytes(&self) -> u64 {
        match self.residency {
            MipResidency::FullResident => self.mip0_bytes + self.mip1_bytes + self.tail_bytes,
            MipResidency::Mip0Evicted => self.mip1_bytes + self.tail_bytes,
            MipResidency::Mip0And1Evicted => self.tail_bytes,
        }
    }

    /// Bytes currently paged out to System RAM for this texture.
    pub fn sysram_bytes(&self) -> u64 {
        match self.residency {
            MipResidency::FullResident => 0,
            MipResidency::Mip0Evicted => self.mip0_bytes,
            MipResidency::Mip0And1Evicted => self.mip0_bytes + self.mip1_bytes,
        }
    }
}

/// Concrete paging action emitted by [`MipPager::step`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PagerAction {
    /// Demoted Mip 0 & Mip 1 (or remaining top mip) to System RAM.
    EvictTopMips {
        texture_id: TextureId,
        freed_vram_bytes: u64,
        new_residency: MipResidency,
    },
    /// Restored Mip 1 from System RAM back into VRAM.
    RestoreMip1 {
        texture_id: TextureId,
        uploaded_bytes: u64,
    },
    /// Restored Mip 0 from System RAM back into VRAM.
    RestoreMip0 {
        texture_id: TextureId,
        uploaded_bytes: u64,
    },
}

/// Summary telemetry for [`MipPager`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MipPagerStats {
    pub tracked_textures: usize,
    pub full_resident_count: usize,
    pub mip0_evicted_count: usize,
    pub mip0_and_1_evicted_count: usize,
    pub total_vram_bytes: u64,
    pub total_sysram_bytes: u64,
    pub lifetime_evictions: u64,
    pub lifetime_restores: u64,
}

/// Frustum-aware virtual mip pager coordinating with [`VramBudgetManager`].
#[derive(Debug, Clone)]
pub struct MipPager {
    config: MipPagerConfig,
    next_id: u64,
    textures: HashMap<TextureId, TrackedTexture>,
    lifetime_evictions: u64,
    lifetime_restores: u64,
}

impl MipPager {
    pub fn new(config: MipPagerConfig) -> Self {
        Self {
            config,
            next_id: 1,
            textures: HashMap::new(),
            lifetime_evictions: 0,
            lifetime_restores: 0,
        }
    }

    pub fn pascal_4gb() -> Self {
        Self::new(MipPagerConfig::pascal_4gb())
    }

    pub fn config(&self) -> MipPagerConfig {
        self.config
    }

    /// Register a texture and allocate its Mip 0, Mip 1, and Mip 2+ tail in `budget`.
    #[allow(clippy::too_many_arguments)]
    pub fn register_texture(
        &mut self,
        name: impl Into<String>,
        priority: MipPriority,
        mip0_bytes: u64,
        mip1_bytes: u64,
        tail_bytes: u64,
        current_frame: u64,
        budget: &mut VramBudgetManager,
    ) -> TextureId {
        let id = TextureId(self.next_id);
        self.next_id += 1;
        let name = name.into();

        let evictable = priority != MipPriority::Ui;
        let mip0_alloc = budget.allocate(
            format!("{name}:mip0"),
            ResourceCategory::TextureMip,
            mip0_bytes,
            ResidencyLocation::DeviceLocalVram,
            evictable,
            current_frame,
        );
        let mip1_alloc = budget.allocate(
            format!("{name}:mip1"),
            ResourceCategory::TextureMip,
            mip1_bytes,
            ResidencyLocation::DeviceLocalVram,
            evictable,
            current_frame,
        );
        let tail_alloc = budget.allocate(
            format!("{name}:tail"),
            ResourceCategory::TextureMip,
            tail_bytes,
            ResidencyLocation::DeviceLocalVram,
            false,
            current_frame,
        );

        self.textures.insert(
            id,
            TrackedTexture {
                id,
                name,
                priority,
                mip0_bytes,
                mip1_bytes,
                tail_bytes,
                residency: MipResidency::FullResident,
                last_visible_frame: current_frame,
                in_frustum: true,
                screen_coverage: 0.0,
                mip0_alloc,
                mip1_alloc,
                tail_alloc,
            },
        );
        id
    }

    /// Unregister a texture and free its budget allocations.
    pub fn unregister_texture(
        &mut self,
        id: TextureId,
        budget: &mut VramBudgetManager,
    ) -> Option<TrackedTexture> {
        let tex = self.textures.remove(&id)?;
        budget.free(tex.mip0_alloc);
        budget.free(tex.mip1_alloc);
        budget.free(tex.tail_alloc);
        Some(tex)
    }

    /// Clear per-frame frustum visibility flags at the start of a frame.
    pub fn begin_frame(&mut self) {
        for tex in self.textures.values_mut() {
            tex.in_frustum = false;
            tex.screen_coverage = 0.0;
        }
    }

    /// Record that `id` is visible in the current camera frustum.
    pub fn mark_visible(&mut self, id: TextureId, frame: u64, screen_coverage: f32) -> bool {
        let Some(tex) = self.textures.get_mut(&id) else {
            return false;
        };
        tex.in_frustum = true;
        tex.last_visible_frame = frame;
        tex.screen_coverage = screen_coverage.clamp(0.0, 1.0);
        true
    }

    pub fn get(&self, id: TextureId) -> Option<&TrackedTexture> {
        self.textures.get(&id)
    }

    /// Run one frame of frustum-aware mip paging against `budget`.
    ///
    /// 1. Evicts Mip 0 & Mip 1 for textures unseen > `unseen_evict_frames` (default 60).
    /// 2. Under VRAM Pressure or Critical state, evicts Mip 0 & Mip 1 of lowest-priority /
    ///    oldest / smallest textures until VRAM returns below the target ceiling.
    /// 3. Under Normal state with sufficient headroom, restores evicted mips for currently
    ///    visible textures within per-frame upload limits.
    pub fn step(&mut self, current_frame: u64, budget: &mut VramBudgetManager) -> Vec<PagerAction> {
        let mut actions = Vec::new();
        let mut evictions_this_frame = 0usize;

        // Phase 1: Unseen timeout eviction (> unseen_evict_frames).
        let mut stale_ids: Vec<(TextureId, u64, MipPriority)> = self
            .textures
            .values()
            .filter(|t| {
                t.priority != MipPriority::Ui
                    && t.residency != MipResidency::Mip0And1Evicted
                    && !t.in_frustum
                    && current_frame.saturating_sub(t.last_visible_frame)
                        > self.config.unseen_evict_frames
            })
            .map(|t| (t.id, t.last_visible_frame, t.priority))
            .collect();

        stale_ids.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.cmp(&b.2)).then_with(|| a.0.cmp(&b.0)));

        for (id, _, _) in stale_ids {
            if evictions_this_frame >= self.config.max_evictions_per_frame
                && budget.state() != PressureState::Critical
            {
                break;
            }
            if let Some(action) = self.evict_mip0_and_1(id, budget) {
                actions.push(action);
                evictions_this_frame += 1;
            }
        }

        // Phase 2: VRAM pressure / hard-ceiling / critical eviction.
        if budget.state() >= PressureState::Pressure || budget.is_hard_ceiling_exceeded() {
            let cfg = budget.config();
            let target_vram = match budget.state() {
                PressureState::Critical => cfg.soft_limit_bytes.saturating_sub(cfg.hysteresis_bytes),
                PressureState::Pressure | PressureState::Normal => cfg.soft_limit_bytes,
            };

            let mut candidates: Vec<(TextureId, bool, MipPriority, u64, u32, u64)> = self
                .textures
                .values()
                .filter(|t| {
                    t.residency != MipResidency::Mip0And1Evicted
                        && t.priority != MipPriority::Ui
                })
                .map(|t| {
                    (
                        t.id,
                        t.in_frustum,
                        t.priority,
                        t.last_visible_frame,
                        (t.screen_coverage * 10_000.0) as u32,
                        t.mip0_bytes + t.mip1_bytes,
                    )
                })
                .collect();

            // Evict out-of-frustum first, then lowest priority, oldest visible, smallest coverage, largest footprint.
            candidates.sort_by(|a, b| {
                a.1.cmp(&b.1)
                    .then_with(|| a.2.cmp(&b.2))
                    .then_with(|| a.3.cmp(&b.3))
                    .then_with(|| a.4.cmp(&b.4))
                    .then_with(|| b.5.cmp(&a.5))
                    .then_with(|| a.0.cmp(&b.0))
            });

            for (id, _, _, _, _, _) in candidates {
                if budget.resident_vram_bytes() <= target_vram {
                    break;
                }
                if budget.state() != PressureState::Critical
                    && evictions_this_frame >= self.config.max_evictions_per_frame
                {
                    break;
                }
                if let Some(action) = self.evict_mip0_and_1(id, budget) {
                    actions.push(action);
                    evictions_this_frame += 1;
                }
            }
        }

        // Phase 3: Clean restoration when VRAM state is Normal and headroom is healthy.
        if budget.state() == PressureState::Normal
            && budget.headroom_to_soft_bytes() >= self.config.restore_headroom_bytes
        {
            let mut restore_candidates: Vec<(TextureId, MipPriority, u32, u64)> = self
                .textures
                .values()
                .filter(|t| t.in_frustum && t.residency != MipResidency::FullResident)
                .map(|t| {
                    (
                        t.id,
                        t.priority,
                        (t.screen_coverage * 10_000.0) as u32,
                        t.last_visible_frame,
                    )
                })
                .collect();

            // Restore highest priority, largest screen coverage, most recently seen first.
            restore_candidates.sort_by(|a, b| {
                b.1.cmp(&a.1)
                    .then_with(|| b.2.cmp(&a.2))
                    .then_with(|| b.3.cmp(&a.3))
                    .then_with(|| a.0.cmp(&b.0))
            });

            let mut restores_this_frame = 0usize;
            let mut uploaded_this_frame = 0u64;

            for (id, _, _, _) in restore_candidates {
                if restores_this_frame >= self.config.max_restores_per_frame {
                    break;
                }

                // Restore Mip 1 first if both Mip 0 and Mip 1 are evicted.
                let (residency, mip1_bytes, mip0_bytes, mip1_alloc, mip0_alloc) = {
                    let t = &self.textures[&id];
                    (t.residency, t.mip1_bytes, t.mip0_bytes, t.mip1_alloc, t.mip0_alloc)
                };

                if residency == MipResidency::Mip0And1Evicted
                    && self.can_restore(mip1_bytes, uploaded_this_frame, budget)
                    && budget.promote_to_vram(mip1_alloc, current_frame).unwrap_or(false)
                {
                    let t = self.textures.get_mut(&id).expect("checked");
                    t.residency = MipResidency::Mip0Evicted;
                    uploaded_this_frame += mip1_bytes;
                    restores_this_frame += 1;
                    self.lifetime_restores += 1;
                    actions.push(PagerAction::RestoreMip1 {
                        texture_id: id,
                        uploaded_bytes: mip1_bytes,
                    });
                }

                // Then restore Mip 0 if headroom and per-frame upload budget still permit.
                let residency_after = self.textures[&id].residency;
                if restores_this_frame < self.config.max_restores_per_frame
                    && residency_after == MipResidency::Mip0Evicted
                    && self.can_restore(mip0_bytes, uploaded_this_frame, budget)
                    && budget.promote_to_vram(mip0_alloc, current_frame).unwrap_or(false)
                {
                    let t = self.textures.get_mut(&id).expect("checked");
                    t.residency = MipResidency::FullResident;
                    uploaded_this_frame += mip0_bytes;
                    restores_this_frame += 1;
                    self.lifetime_restores += 1;
                    actions.push(PagerAction::RestoreMip0 {
                        texture_id: id,
                        uploaded_bytes: mip0_bytes,
                    });
                }
            }
        }

        actions
    }

    /// Snapshot current paging statistics.
    pub fn stats(&self) -> MipPagerStats {
        let mut full_resident_count = 0;
        let mut mip0_evicted_count = 0;
        let mut mip0_and_1_evicted_count = 0;
        let mut total_vram_bytes = 0;
        let mut total_sysram_bytes = 0;

        for tex in self.textures.values() {
            match tex.residency {
                MipResidency::FullResident => full_resident_count += 1,
                MipResidency::Mip0Evicted => mip0_evicted_count += 1,
                MipResidency::Mip0And1Evicted => mip0_and_1_evicted_count += 1,
            }
            total_vram_bytes += tex.resident_vram_bytes();
            total_sysram_bytes += tex.sysram_bytes();
        }

        MipPagerStats {
            tracked_textures: self.textures.len(),
            full_resident_count,
            mip0_evicted_count,
            mip0_and_1_evicted_count,
            total_vram_bytes,
            total_sysram_bytes,
            lifetime_evictions: self.lifetime_evictions,
            lifetime_restores: self.lifetime_restores,
        }
    }

    fn evict_mip0_and_1(
        &mut self,
        id: TextureId,
        budget: &mut VramBudgetManager,
    ) -> Option<PagerAction> {
        let tex = self.textures.get_mut(&id)?;
        if tex.residency == MipResidency::Mip0And1Evicted {
            return None;
        }

        let mut freed = 0u64;
        if tex.residency == MipResidency::FullResident && budget.demote_to_sysram(tex.mip0_alloc) {
            freed += tex.mip0_bytes;
        }
        if budget.demote_to_sysram(tex.mip1_alloc) {
            freed += tex.mip1_bytes;
        }

        if freed == 0 {
            return None;
        }

        tex.residency = MipResidency::Mip0And1Evicted;
        self.lifetime_evictions += 1;
        Some(PagerAction::EvictTopMips {
            texture_id: id,
            freed_vram_bytes: freed,
            new_residency: MipResidency::Mip0And1Evicted,
        })
    }

    fn can_restore(
        &self,
        bytes: u64,
        uploaded_this_frame: u64,
        budget: &VramBudgetManager,
    ) -> bool {
        if uploaded_this_frame.saturating_add(bytes) > self.config.max_upload_bytes_per_frame {
            return false;
        }
        let headroom = budget.headroom_to_soft_bytes();
        headroom >= bytes.saturating_add(self.config.restore_headroom_bytes)
    }
}
