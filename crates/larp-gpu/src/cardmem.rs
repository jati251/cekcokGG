//! The card's memory as one budget for the whole layer: what the system
//! allows, what the layer aims to stay under, and what each pool may be
//! asked to give up for it.
//!
//! The system accounts a budget of the card's own memory to the process and
//! does not refuse what goes past it: it moves the excess to the PC's
//! memory, the card then reads it from there, and frames take seconds until
//! the device is removed (two release runs on a card with a budget of
//! 7.1 GB, as a Series S: 11.8 and 13.6 GB in use at the removal). Nothing
//! of the title's sizes itself by the host's card (its budgets are constants
//! by console), so the bound is the layer's to keep. `crate::hostmem` is
//! the account of what each pool holds; this module is what is done with it.
//!
//! **The figures.** The system's budget and use ([`figures`]) are asked once
//! a frame and held: every reader in a frame goes by the same figures, and
//! a copy made on a title thread costs no call into the system. The launch
//! may name a lower budget (`larp run --card-budget`, [`ask`]): for a
//! card other programs share, and for a run on a large card that is to
//! behave as a small one.
//!
//! **The target** is the budget less a margin ([`Figures::target`]): the
//! system's budget moves by hundreds of MB while a title runs, and what no
//! pool names (the runtime's and the driver's own) grows with it. The layer
//! aims to keep the use at or under the target.
//!
//! **The classes.** A pool is of one class ([`Class`]), which says what is
//! done with it when the use nears the target, in this order:
//! - a cache is dropped (the kept mip textures, `crate::mips` `Store::trim`;
//!   free space of the layer's heaps);
//! - what can be placed in the PC's memory instead is placed there
//!   ([`may_place`], asked when a copy is made);
//! - the title's own demand is left to the title, which bounds it by its
//!   stream budget: that budget stepped down while the world ran had the
//!   title retry refused loads tens of thousands of times a frame and shed
//!   slowly, so nothing here moves it; the player can ask for coarser
//!   streamed textures (the texture detail, [`ask_texture_drop`]), which the
//!   title then streams by its own level choice;
//! - the rest is required and is never refused.
//!
//! What was given up is counted in every build and said with the account's
//! line ([`line`]).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use crate::hostmem::Pool;

pub(crate) mod placeline;

/// What may be done with a pool's memory when the use nears the target
/// (module comment), in the order it is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Class {
    /// Held to save work, made again from what the title or the layer still
    /// has: dropped first.
    Cache = 0,
    /// On the card for speed, with a variant in the PC's memory.
    Placeable,
    /// What the title streams, bounded by its own stream budget.
    TitleDemand,
    /// What the title's frame cannot do without.
    Required,
}

/// Every class, in [`Class`]'s order, with its name in the line.
pub(crate) const CLASSES: [(Class, &str); 4] = [
    (Class::Cache, "cache"),
    (Class::Placeable, "placeable"),
    (Class::TitleDemand, "the title's streaming"),
    (Class::Required, "required"),
];

/// The class of `pool`'s memory on the card. The streamed textures are two
/// classes in one pool: the kept ones are a cache, counted apart by the
/// caller (`crate::mips::kept_bytes`).
pub(crate) fn class(pool: Pool) -> Class {
    match pool {
        Pool::Streamed | Pool::Geometry => Class::TitleDemand,
        Pool::Copies | Pool::Bind => Class::Placeable,
        Pool::Textures
        | Pool::FedHeap
        | Pool::RayTracing
        | Pool::FrameGen
        | Pool::Sharpen
        | Pool::RayReconstruction
        | Pool::Upload
        | Pool::ReadBack
        | Pool::Diagnostics
        | Pool::AliasPool => Class::Required,
    }
}

/// The budget the launch asked for, in bytes; 0: the system's.
static ASKED: AtomicU64 = AtomicU64::new(0);

/// The launch names a budget of the card's memory (`larp run
/// --card-budget`), in bytes: it takes the place of the system's where it
/// is lower. Call before the title runs.
pub fn ask(budget: Option<u64>) {
    ASKED.store(budget.unwrap_or(0), Relaxed);
    if let Some(b) = budget {
        tracing::info!("card memory: budget {} MB (--card-budget); the lower of it and the system's holds", b >> 20);
    }
}

/// The card's memory as the layer goes by it, in bytes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Figures {
    /// The budget: the system's, or the launch's where that is lower.
    pub(crate) budget: u64,
    /// The system's own budget.
    pub(crate) system: u64,
    /// The card's own memory in use, by the system's count.
    pub(crate) used: u64,
}

impl Figures {
    /// What the layer aims to stay under: the budget less a sixteenth of
    /// it, at least [`MARGIN_LEAST`]. Under `pascal-4gb` mode, capped at the
    /// tight 3,200 MiB soft limit ([`crate::pascal::VRAM_SOFT_LIMIT_BYTES`]).
    pub(crate) fn target(&self) -> u64 {
        self.target_for(crate::console::is_pascal_4gb())
    }

    pub(crate) fn target_for(&self, pascal_4gb: bool) -> u64 {
        let base = self.budget.saturating_sub((self.budget / 16).max(MARGIN_LEAST));
        if pascal_4gb {
            base.min(crate::pascal::VRAM_SOFT_LIMIT_BYTES)
        } else {
            base
        }
    }

    /// The free space the streamed textures' heaps are held at while the
    /// use is near the target (`crate::mips` `Store::trim`): what the
    /// textures of the next frames take with no heap made. A sixteenth of
    /// the budget, between [`RESERVE_LEAST`] and [`RESERVE_MOST`].
    pub(crate) fn reserve(&self) -> u64 {
        (self.budget / 16).clamp(RESERVE_LEAST, RESERVE_MOST)
    }

    /// Respect a lower launch budget. A zero DXGI budget gives no usable limit.
    pub(crate) fn over_budget(&self) -> bool {
        self.budget != 0 && self.used > self.budget
    }
}

/// The least margin between the budget and the target.
const MARGIN_LEAST: u64 = 256 << 20;
/// The bounds of [`Figures::reserve`].
const RESERVE_LEAST: u64 = 256 << 20;
const RESERVE_MOST: u64 = 1 << 30;

/// How long figures are held when no frame begins (a load).
const HELD: Duration = Duration::from_millis(50);

/// The last look at the system: the frame and the time of it, what it
/// gave, and the bytes of the streamed textures' heaps then.
struct Look {
    frame: u64,
    at: Option<Instant>,
    figures: Option<Figures>,
    heaps: u64,
    placed: u64,
    valve: AutoDropValve,
}

static LOOK: Mutex<Look> = Mutex::new(Look {
    frame: 0,
    at: None,
    figures: None,
    heaps: 0,
    placed: 0,
    valve: AutoDropValve::new(),
});

/// The figures of this frame and the streamed textures' heaps' bytes at the
/// look that gave them; the system is asked at the first call of a frame
/// (and after [`HELD`] where none begins). `None`: the system reports none.
fn look() -> (Option<Figures>, u64) {
    let (figures, heaps, trim_now) = {
        let mut l = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let trim_now = refresh_look(&mut l);
        (l.figures, l.heaps, trim_now)
    };
    // Call `mips::force_trim` after releasing `LOOK` so we never invert lock order.
    if trim_now {
        crate::mips::force_trim();
    }
    (figures, heaps)
}

/// Physical RAM threshold (18 GiB) at or below which UMA adapters automatically
/// cap their card budget to [`HANDHELD_UMA_BUDGET_CAP`] when `--card-budget` is
/// unset, preventing Windows + CPU + GPU combined OOM on 16 GB LPDDR5 systems.
const UMA_16GB_MAX_PHYS_BYTES: u64 = 18 << 30;
/// Effective card-memory ceiling (4,800 MiB) for `Console::Handheld` and
/// `<= 18 GiB` UMA systems when `--card-budget` is unset.
const HANDHELD_UMA_BUDGET_CAP: u64 = 4_800 << 20;
/// Tight hard VRAM ceiling (3,450 MiB) for `Console::Pascal4Gb` (4 GB GDDR5)
/// when `--card-budget` is unset.
const PASCAL_4GB_BUDGET_CAP: u64 = crate::pascal::VRAM_HARD_CEILING_BYTES;

fn cached_total_physical_ram() -> Option<u64> {
    static RAM: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *RAM.get_or_init(crate::host::total_physical_ram)
}

fn effective_card_budget_full(
    system: u64,
    asked: u64,
    handheld: bool,
    pascal_4gb: bool,
    _ultra_light: bool,
    uma: bool,
    total_phys: Option<u64>,
) -> u64 {
    if asked != 0 {
        return system.min(asked);
    }
    if pascal_4gb {
        return system.min(PASCAL_4GB_BUDGET_CAP);
    }
    let uma_16gb = uma && total_phys.is_some_and(|ram| ram <= UMA_16GB_MAX_PHYS_BYTES);
    if handheld || uma_16gb {
        system.min(HANDHELD_UMA_BUDGET_CAP)
    } else {
        system
    }
}

#[cfg(test)]
fn effective_card_budget_for(
    system: u64,
    asked: u64,
    handheld: bool,
    pascal_4gb: bool,
    uma: bool,
    total_phys: Option<u64>,
) -> u64 {
    effective_card_budget_full(system, asked, handheld, pascal_4gb, false, uma, total_phys)
}

#[cfg(test)]
fn effective_card_budget(
    system: u64,
    asked: u64,
    handheld: bool,
    uma: bool,
    total_phys: Option<u64>,
) -> u64 {
    effective_card_budget_for(system, asked, handheld, false, uma, total_phys)
}

fn auto_texture_drop_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        !matches!(
            std::env::var("LARP_AUTO_TEXTURE_DROP").ok().as_deref().map(str::trim),
            Some("0" | "off" | "false" | "no" | "OFF" | "FALSE" | "NO")
        )
    })
}

fn refresh_look(l: &mut Look) -> bool {
    let frame = crate::frame::current();
    // Fast-path: within the same frame and hold window, skip the Win32
    // `WaitForSingleObject` kernel transition. The budget-change event is
    // still polled on every new frame or when the hold window expires.
    if l.at.is_some_and(|at| l.frame == frame && at.elapsed() < HELD) {
        return false;
    }
    let budget_changed = crate::host::host().is_some_and(crate::host::Host::budget_change_signaled);
    let prev_budget = l.figures.map_or(0, |f| f.budget);
    let new_frame = l.at.is_none() || l.frame != frame;
    let asked = ASKED.load(Relaxed);
    let handheld = crate::console::is_handheld();
    let pascal_4gb = crate::console::is_pascal_4gb();
    let ultra_light = crate::console::is_ultra_light();
    let total_phys = cached_total_physical_ram();
    l.figures = crate::host::host().and_then(|h| h.video_memory()).map(|[system, used, ..]| {
        let uma = crate::host::is_uma();
        let budget = effective_card_budget_full(system, asked, handheld, pascal_4gb, ultra_light, uma, total_phys);
        if asked == 0 && budget < system {
            static LOGGED_UMA_CAP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !LOGGED_UMA_CAP.swap(true, Relaxed) {
                if pascal_4gb {
                    tracing::info!(
                        system_mb = system >> 20,
                        soft_limit_mb = crate::pascal::VRAM_SOFT_LIMIT_MIB,
                        hard_ceiling_mb = budget >> 20,
                        "card memory: Pascal 4GB tight VRAM ceiling active (soft 3200 MiB / hard 3450 MiB; override with --card-budget)"
                    );
                } else {
                    tracing::info!(
                        system_mb = system >> 20,
                        budget_mb = budget >> 20,
                        handheld,
                        uma,
                        total_ram_mb = total_phys.map_or(0, |b| b >> 20),
                        "card memory: 16 GB UMA / Handheld budget cap active (override with --card-budget)"
                    );
                }
            }
        }
        Figures {
            budget,
            system,
            used,
        }
    });
    l.heaps = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps);
    l.placed = 0;
    (l.frame, l.at) = (frame, Some(Instant::now()));
    add(LOOKS, 1);
    let over_target = l.figures.is_some_and(|f| f.used > f.target());
    if over_target {
        add(LOOKS_OVER, 1);
    }
    let trim_now = budget_changed
        && over_target
        && l.figures.is_some_and(|f| prev_budget == 0 || f.budget <= prev_budget);
    if budget_changed
        && let Some(f) = l.figures
    {
        let significant_drop = prev_budget > f.budget && (prev_budget - f.budget) >= (256 << 20);
        if over_target || significant_drop {
            tracing::info!(
                prev_budget_mb = prev_budget >> 20,
                budget_mb = f.budget >> 20,
                used_mb = f.used >> 20,
                over_target,
                "card memory: DXGI budget change event processed (frame {frame})"
            );
        } else {
            tracing::debug!(
                prev_budget_mb = prev_budget >> 20,
                budget_mb = f.budget >> 20,
                used_mb = f.used >> 20,
                over_target,
                "card memory: DXGI budget change event processed (frame {frame})"
            );
        }
    }
    if new_frame {
        let enabled = auto_texture_drop_enabled();
        if let Some((from, to)) = l.valve.step(enabled, l.figures) {
            AUTO_TEXTURE_DROP.store(u64::from(to), Relaxed);
            if let Some(f) = l.figures
                && f.budget > 0
            {
                let pct = (u128::from(f.used) * 100 / u128::from(f.budget)) as u64;
                tracing::info!(
                    from,
                    to,
                    used_mb = f.used >> 20,
                    budget_mb = f.budget >> 20,
                    pct,
                    "card memory: automatic VRAM texture relief adjusted ({from} -> {to})"
                );
            } else {
                tracing::info!(
                    from,
                    to,
                    "card memory: automatic VRAM texture relief adjusted ({from} -> {to})"
                );
            }
        }
    }
    trim_now
}

/// The card's memory as the layer goes by it this frame; `None`: the
/// system reports no figures.
pub(crate) fn figures() -> Option<Figures> {
    look().0
}

/// Whether card memory usage is currently above the target watermark.
pub(crate) fn under_pressure() -> bool {
    figures().is_some_and(|f| f.used > f.target())
}

/// Maps a [`Pool`] and current VRAM pressure state to a DX12 residency class.
#[cfg(test)]
pub(crate) const fn residency_class_for_pool(
    pool: Pool,
    under_pressure: bool,
) -> crate::residency::ResidencyClass {
    crate::residency::classify_pool(pool, under_pressure)
}

/// The texture detail the player asked for (`larp_game` `settings.rs`
/// `Target::TextureDetail`): how many levels below the title's choice every
/// streamed texture is asked for, 0 to 2. The title's own band choice is
/// replaced whole by one that takes this many bands off its answer
/// (`apps/larp` `hooks.rs` `stream_band`); the title then drops the
/// levels through its own jobs and sets its own views. Textures loaded
/// whole with their resource have no bands and keep every level.
static TEXTURE_DROP: AtomicU64 = AtomicU64::new(0);

/// Automatic VRAM relief texture drop level (0..=2) maintained by
/// [`AutoDropValve`] under `Console::PcOptimized`.
static AUTO_TEXTURE_DROP: AtomicU64 = AtomicU64::new(0);

const PRESSURE_HIGH_PCT: u128 = 93;
const PRESSURE_EXTREME_PCT: u128 = 97;
const PRESSURE_COOL_PCT: u128 = 82;
const HIGH_FRAMES_TRIGGER: u32 = 120;
const EXTREME_FRAMES_TRIGGER: u32 = 60;
const COOL_FRAMES_RECOVER: u32 = 600;

/// Closed-loop hysteresis state machine for automatic streamed-texture relief
/// under `Console::PcOptimized`.
#[derive(Debug, Default)]
struct AutoDropValve {
    level: u32,
    high_frames: u32,
    extreme_frames: u32,
    cool_frames: u32,
}

impl AutoDropValve {
    const fn new() -> Self {
        Self {
            level: 0,
            high_frames: 0,
            extreme_frames: 0,
            cool_frames: 0,
        }
    }

    fn reset_counters(&mut self) {
        self.high_frames = 0;
        self.extreme_frames = 0;
        self.cool_frames = 0;
    }

    fn step(&mut self, enabled: bool, figures: Option<Figures>) -> Option<(u32, u32)> {
        if !enabled {
            self.reset_counters();
            let old = self.level;
            self.level = 0;
            return (old != 0).then_some((old, 0));
        }
        let Some(f) = figures else {
            self.reset_counters();
            return None;
        };
        if f.budget == 0 {
            self.reset_counters();
            return None;
        }
        let used100 = u128::from(f.used) * 100;
        let budget = u128::from(f.budget);

        if used100 > budget * PRESSURE_EXTREME_PCT {
            self.cool_frames = 0;
            self.high_frames = self.high_frames.saturating_add(1);
            self.extreme_frames = self.extreme_frames.saturating_add(1);
            if self.level < MOST_TEXTURE_DROP && self.extreme_frames >= EXTREME_FRAMES_TRIGGER {
                let old = self.level;
                self.level = MOST_TEXTURE_DROP;
                self.reset_counters();
                return Some((old, self.level));
            }
            if self.level == 0 && self.high_frames >= HIGH_FRAMES_TRIGGER {
                self.level = 1;
                self.reset_counters();
                return Some((0, 1));
            }
        } else if used100 > budget * PRESSURE_HIGH_PCT {
            self.cool_frames = 0;
            self.extreme_frames = 0;
            self.high_frames = self.high_frames.saturating_add(1);
            if self.level == 0 && self.high_frames >= HIGH_FRAMES_TRIGGER {
                self.level = 1;
                self.reset_counters();
                return Some((0, 1));
            }
        } else if used100 < budget * PRESSURE_COOL_PCT {
            self.high_frames = 0;
            self.extreme_frames = 0;
            if self.level > 0 {
                self.cool_frames = self.cool_frames.saturating_add(1);
                if self.cool_frames >= COOL_FRAMES_RECOVER {
                    let old = self.level;
                    self.level -= 1;
                    self.reset_counters();
                    return Some((old, self.level));
                }
            } else {
                self.cool_frames = 0;
            }
        } else {
            self.reset_counters();
        }
        None
    }
}

/// Whether the title's band choice is the layer's (`stream_band` placed).
static TEXTURE_DROP_PLACED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The player's texture detail: `levels` below the title's choice.
pub fn ask_texture_drop(levels: u32) {
    let levels = levels.min(MOST_TEXTURE_DROP);
    if TEXTURE_DROP.swap(u64::from(levels), Relaxed) != u64::from(levels) {
        tracing::info!("card memory: streamed textures {levels} levels below the title's choice");
    }
}

/// The most levels [`ask_texture_drop`] takes: the bands are four, and the
/// coarsest stays.
const MOST_TEXTURE_DROP: u32 = 2;

/// Automatic VRAM relief texture drop currently active (0 when inactive, 1 or 2
/// when `Console::PcOptimized` sustained-pressure relief has stepped in).
pub fn auto_texture_drop() -> u32 {
    AUTO_TEXTURE_DROP.load(Relaxed) as u32
}

const fn effective_texture_drop(user_drop: u32, auto_drop: u32) -> u32 {
    let drop = if user_drop > auto_drop { user_drop } else { auto_drop };
    if drop > MOST_TEXTURE_DROP { MOST_TEXTURE_DROP } else { drop }
}

/// The levels below the title's choice; read at every band the title
/// chooses. Combines explicit user choice with automatic VRAM relief via max.
pub fn texture_drop() -> u32 {
    effective_texture_drop(TEXTURE_DROP.load(Relaxed) as u32, auto_texture_drop())
}

/// The title's band choice is the layer's: [`ask_texture_drop`] reaches it.
pub fn texture_drop_placed() {
    TEXTURE_DROP_PLACED.store(true, Relaxed);
}

/// The texture detail's line for the menu: empty when it takes effect.
pub fn texture_drop_status() -> String {
    if TEXTURE_DROP_PLACED.load(Relaxed) {
        String::new()
    } else {
        "not in effect: the title's band choice is not the layer's on this build".to_owned()
    }
}

/// Whether the streamed textures' heaps may grow by `bytes`: the use, with
/// what those heaps grew by since the frame's look, stays at or under the
/// target. With no figures, they may.
pub(crate) fn may_grow(bytes: u64) -> bool {
    let (Some(f), at_look) = look() else { return true };
    let grown = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps.saturating_sub(at_look));
    f.used + grown + bytes <= f.target()
}

/// Whether a copy of title memory of `bytes` may be made in the card's
/// memory instead of the PC's (`crate::shadow`): with it the use stays
/// under four fifths of the budget ([`placement_cap`]). Copies are made as
/// the world loads, before its textures and targets are on the card: the
/// fifth is theirs.
/// With no figures, it may. What was allowed since the frame's look is
/// counted with the use: a load makes many copies between two looks.
pub(crate) fn may_place(bytes: u64) -> bool {
    let (ok, trim_now) = {
        let mut look = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let trim_now = refresh_look(&mut look);
        let ok = match look.figures {
            None => true,
            Some(f) if bytes > placement_room_since(f, look.placed, upscaler_on()) => false,
            Some(_) => {
                look.placed += bytes;
                true
            }
        };
        (ok, trim_now)
    };
    if trim_now {
        crate::mips::force_trim();
    }
    ok
}

fn placement_room_since(f: Figures, placed: u64, upscaler: bool) -> u64 {
    placement_cap(f.budget, upscaler).saturating_sub(f.used.saturating_add(placed))
}

/// What the copies leave on a card under [`SHARE_UNDER`] for Ray
/// Reconstruction or frame generation, past the fifth: their own targets
/// and input copies, and what NGX and Streamline make for themselves, which
/// no pool names. An estimate, not a measurement: at a 1440p render the
/// guides are about 100 MB and frame generation's input copies 30 to 45 MB
/// a frame held, and the runtimes' own share is not reported.
const UPSCALER_ROOM: u64 = 512 << 20;

/// The use the copies placed on the card may bring the card's to: four
/// fifths of the budget (65% under `Handheld`, or 72% under `PcOptimized` when
/// budget < 7 GiB), less [`UPSCALER_ROOM`] on a card under [`SHARE_UNDER`] with
/// Ray Reconstruction or frame generation on. A copy past it is placed in the
/// PC's memory, which costs reads over the bus; past the budget the system
/// pages and the device is removed.
fn placement_cap_for(budget: u64, upscaler: bool, pc_optimized: bool, handheld: bool) -> u64 {
    let cap = if handheld {
        (u128::from(budget) * 65 / 100) as u64
    } else if pc_optimized && budget < ULTRA_TIGHT_UNDER {
        (u128::from(budget) * 72 / 100) as u64
    } else {
        budget / 10 * 8
    };
    if upscaler && budget < SHARE_UNDER { cap.saturating_sub(UPSCALER_ROOM) } else { cap }
}

fn placement_cap(budget: u64, upscaler: bool) -> u64 {
    placement_cap_for(
        budget,
        upscaler,
        true,
        crate::console::is_handheld(),
    )
}

/// Whether Ray Reconstruction or frame generation is on, so takes card
/// memory of its own ([`placement_cap`]).
fn upscaler_on() -> bool {
    crate::rr::ready() || crate::dlssfg::generated_each() > 0 || crate::xefg::presents()
}

/// The card memory use at which fragmented texture heaps begin compacting:
/// at the copy placement cap, or sooner if the card is within 256 MiB of its
/// target. Adapted from Arkenoz's VODKA #1008.
pub(crate) fn compaction_threshold(f: Figures) -> u64 {
    compaction_threshold_for(f, upscaler_on())
}

pub(crate) fn compaction_threshold_for(f: Figures, upscaler: bool) -> u64 {
    f.target().saturating_sub(256 << 20).min(placement_cap(f.budget, upscaler))
}

fn placement_room() -> u64 {
    let (room, trim_now) = {
        let mut look = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let trim_now = refresh_look(&mut look);
        let room = look.figures.map_or(0, |f| placement_room_since(f, look.placed, upscaler_on()));
        (room, trim_now)
    };
    if trim_now {
        crate::mips::force_trim();
    }
    room
}

/// Whether the host copies of the title's alias pool share memory as the
/// title's resources share pages (`crate::poolheap`): on any card whose
/// budget is under [`ALIAS_SHARE_UNDER`] (16 GiB, covering 8–16 GB GPUs
/// with zero visual loss and ~700 MiB–1.2 GiB VRAM savings).
/// `LARP_ALIAS_SHARE=1` or `0` says it for the run, whatever the card.
fn share_pool_for(asked: Option<bool>, budget: Option<u64>) -> bool {
    asked.unwrap_or_else(|| budget.is_some_and(|b| b < ALIAS_SHARE_UNDER))
}

pub(crate) fn share_pool() -> bool {
    static ASKED: std::sync::LazyLock<Option<bool>> =
        std::sync::LazyLock::new(|| match std::env::var("LARP_ALIAS_SHARE").as_deref() {
            Ok("1") => Some(true),
            Ok("0") => Some(false),
            _ => None,
        });
    // By the first figures there are, and then for the run: the budget
    // moves while the title runs, and a pool laid out is not taken apart.
    static BY_BUDGET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    ASKED.unwrap_or_else(|| match BY_BUDGET.get() {
        Some(&share) => share,
        None => figures().is_some_and(|f| *BY_BUDGET.get_or_init(|| share_pool_for(None, Some(f.budget)))),
    })
}

/// Whether the card's budget is under [`SHARE_UNDER`] (e.g. 8 GB GPUs),
/// independent of `LARP_ALIAS_SHARE`: used to pick smaller streamed-texture
/// pool blocks to curb heap slack and WDDM paging near the VRAM budget.
pub(crate) fn tight_budget() -> bool {
    static TIGHT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    match TIGHT.get() {
        Some(&tight) => tight,
        None => figures().is_some_and(|f| *TIGHT.get_or_init(|| f.budget < SHARE_UNDER)),
    }
}

/// Whether the card's budget is under [`ULTRA_TIGHT_UNDER`] (7 GiB, e.g. 6–8 GB
/// GPUs on Windows), independent of `LARP_ALIAS_SHARE`: used by `PcOptimized`
/// tight-VRAM tiers.
pub(crate) fn ultra_tight_budget() -> bool {
    static ULTRA_TIGHT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    match ULTRA_TIGHT.get() {
        Some(&tight) => tight,
        None => figures().is_some_and(|f| *ULTRA_TIGHT.get_or_init(|| f.budget < ULTRA_TIGHT_UNDER)),
    }
}

/// The budget under which `PcOptimized` enables its ultra-tight VRAM shield
/// tier (6–8 GB cards whose Windows DXGI local budget sits below 7 GiB).
pub(crate) const ULTRA_TIGHT_UNDER: u64 = 7 << 30;

/// The budget under which tight-VRAM heuristics (`tight_budget`, smaller
/// streamed-texture pool blocks, upscaler room reservation) engage:
/// cards with <= 10 GB dedicated VRAM have a local DXGI budget under 10 GiB.
pub(crate) const SHARE_UNDER: u64 = 10 << 30;

/// The budget under which the alias pool's host copies share memory
/// (`poolheap`, [`share_pool`]): covers up through 16 GB GPUs (~14–15 GiB
/// Windows DXGI budget), saving ~700 MiB–1.2+ GiB VRAM with zero visual loss.
pub(crate) const ALIAS_SHARE_UNDER: u64 = 16 << 30;

// What was given up and what went past the target, since the last line.
const LOOKS: usize = 0;
const LOOKS_OVER: usize = 1;
/// Kept textures dropped for the target, and their bytes.
pub(crate) const KEPT_DROPPED: usize = 2;
pub(crate) const KEPT_DROPPED_BYTES: usize = 3;
/// Textures placed in a heap made past the target (no room in the heaps
/// there were), and textures larger than a heap, given one of their own.
pub(crate) const PAST_TARGET: usize = 4;
pub(crate) const OWN_HEAP: usize = 5;
/// Streamed textures placed; those of them placed on 4 KiB, and the bytes
/// that took less than the default alignment would have
/// (`crate::texheap`).
pub(crate) const PLACED: usize = 6;
pub(crate) const PLACED_SMALL: usize = 7;
pub(crate) const PLACED_SMALL_SAVED: usize = 8;
const COUNTS: usize = 9;

static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

/// Counts `n` of `what` (one of the constants above).
pub(crate) fn add(what: usize, n: u64) {
    COUNT[what].fetch_add(n, Relaxed);
}

// Adapted from readmet3xt-lab/Beer-by-Foxhound 8605958 (GPL-3.0-or-later).
// Sample only for the periodic summary. Missing counters must not look like
// zero headroom when a query is unsupported.
#[cfg(windows)]
fn host_memory_mb() -> [Option<u64>; 4] {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    let mut process = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    let mut system = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: our current process and two writable structures of the declared sizes.
    let process_ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut process, process.cb) } != 0;
    // SAFETY: dwLength names the size of the provided output structure.
    let system_ok = unsafe { GlobalMemoryStatusEx(&mut system) } != 0;
    [
        process_ok.then_some(process.WorkingSetSize as u64 >> 20),
        process_ok.then_some(process.PagefileUsage as u64 >> 20),
        system_ok.then_some(system.ullAvailPhys >> 20),
        system_ok.then_some(system.ullAvailPageFile >> 20),
    ]
}

/// The budget's part of the account's line (`crate::hostmem` `line`), with
/// `kept` bytes of kept textures and the account `a`; the counts are since
/// the last call.
pub(crate) fn line(a: &crate::hostmem::Account, kept: u64) -> String {
    let c: [u64; COUNTS] = std::array::from_fn(|i| COUNT[i].swap(0, Relaxed));
    let mb = |b: u64| b >> 20;
    let Some(f) = figures() else {
        return "; the card's budget: the system reports no figures, so nothing is bounded".to_owned();
    };
    let mut by = [0u64; CLASSES.len()];
    for (pool, bytes) in a.largest(crate::hostmem::Place::Card) {
        by[class(pool) as usize] += bytes;
    }
    // The kept textures are the streamed pool's cache; the heaps' free
    // space is nobody's.
    let kept = kept.min(by[Class::TitleDemand as usize]);
    by[Class::TitleDemand as usize] -= kept;
    by[Class::Cache as usize] += kept + a.free[crate::hostmem::Place::Card as usize];
    let named: u64 = by.iter().sum();
    by[Class::Required as usize] += f.used.saturating_sub(named);
    let classes = CLASSES.iter().map(|&(class, name)| format!("{name} {}", mb(by[class as usize]))).collect::<Vec<_>>().join(", ");
    let heaps = crate::texheap::blocks().map_or(String::new(), |[blocks, pooled, all]| {
        format!(
            "; the streamed textures' heaps: {blocks} blocks ({} MB pooled), {} MB in heaps of one texture",
            mb(pooled),
            mb(all.saturating_sub(pooled))
        )
    });
    let residency = if crate::residency::enabled() {
        let s = crate::residency::stats();
        if s.total_assigned() > 0 || s.failed > 0 {
            format!(
                "; residency priorities: high {}, normal {}, low {} (err {})",
                s.high, s.normal, s.low, s.failed
            )
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    #[cfg(windows)]
    let host_ram = {
        let [ram_mb, committed_mb, pc_ram_free_mb, pc_commit_free_mb] = host_memory_mb();
        match (ram_mb, committed_mb, pc_ram_free_mb, pc_commit_free_mb) {
            (Some(r), Some(cm), Some(rf), Some(cf)) => {
                format!("; host RAM: proc {r} MB (commit {cm} MB), pc free {rf} MB (commit free {cf} MB)")
            }
            _ => String::new(),
        }
    };
    #[cfg(not(windows))]
    let host_ram = String::new();
    format!(
        "; the card's budget: target {} of a budget of {}{}, the use {} it by {}; by class: {classes} (what no pool names \
         is with the required){heaps}{residency}{host_ram}; since the last line: {} of {} looks over the target, {} kept textures dropped for \
         it ({} MB), {} textures placed in a heap made past it, {} given a heap of their own; of {} streamed textures \
         placed {} on 4 KiB, {} MB less than at 64 KiB",
        mb(f.target()),
        mb(f.budget),
        if f.budget < f.system {
            if ASKED.load(Relaxed) != 0 { " (--card-budget)" } else { " (UMA/handheld cap)" }
        } else {
            ""
        },
        if f.used > f.target() { "over" } else { "under" },
        mb(f.used.abs_diff(f.target())),
        c[LOOKS_OVER],
        c[LOOKS],
        c[KEPT_DROPPED],
        mb(c[KEPT_DROPPED_BYTES]),
        c[PAST_TARGET],
        c[OWN_HEAP],
        c[PLACED],
        c[PLACED_SMALL],
        mb(c[PLACED_SMALL_SAVED]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;
    /// A Series S-like budget: what the system gives an 8 GB card.
    const EIGHT_GB_BUDGET: u64 = 71 * GIB / 10;

    #[test]
    fn an_eight_gb_card_keeps_room_for_the_upscaler_and_frame_generation() {
        let plain = placement_cap(EIGHT_GB_BUDGET, false);
        let upscaled = placement_cap(EIGHT_GB_BUDGET, true);
        assert_eq!(plain, EIGHT_GB_BUDGET / 10 * 8, "with neither on, as before");
        assert_eq!(plain - upscaled, UPSCALER_ROOM);
        let f = Figures { budget: EIGHT_GB_BUDGET, system: EIGHT_GB_BUDGET, used: 4 * GIB };
        assert_eq!(placement_room_since(f, 0, true), upscaled - 4 * GIB);
        assert_eq!(placement_room_since(f, 0, false), plain - 4 * GIB);
        // A placement that fits under four fifths but eats the upscaler's room is refused.
        let f = Figures { used: upscaled, ..f };
        assert_eq!(placement_room_since(f, 0, true), 0);
        assert!(placement_room_since(f, 0, false) >= UPSCALER_ROOM);
    }

    #[test]
    fn cards_with_room_place_as_before_with_the_upscaler_on() {
        for budget in [SHARE_UNDER, 15 * GIB, 16 * GIB, 22 * GIB, 24 * GIB] {
            assert_eq!(placement_cap(budget, true), budget / 10 * 8, "budget {} MB", budget >> 20);
            assert_eq!(placement_cap(budget, false), budget / 10 * 8);
        }
    }

    #[test]
    fn the_target_is_unchanged_by_the_upscaler_room() {
        let f = Figures { budget: EIGHT_GB_BUDGET, system: EIGHT_GB_BUDGET, used: 0 };
        assert_eq!(f.target(), EIGHT_GB_BUDGET - EIGHT_GB_BUDGET / 16);
    }

    #[test]
    fn pc_optimized_tightens_placement_cap_under_seven_gib() {
        let six_gb = 6 * GIB;
        assert_eq!(placement_cap_for(six_gb, false, false, false), six_gb / 10 * 8);
        assert_eq!(placement_cap_for(six_gb, false, true, false), (u128::from(six_gb) * 72 / 100) as u64);
        assert_eq!(
            placement_cap_for(six_gb, true, true, false),
            ((u128::from(six_gb) * 72 / 100) as u64).saturating_sub(UPSCALER_ROOM)
        );
        // At >= 7 GiB, PcOptimized keeps the standard 80% cap.
        assert_eq!(placement_cap_for(EIGHT_GB_BUDGET, false, true, false), EIGHT_GB_BUDGET / 10 * 8);
        assert_eq!(
            placement_cap_for(EIGHT_GB_BUDGET, true, true, false),
            (EIGHT_GB_BUDGET / 10 * 8).saturating_sub(UPSCALER_ROOM)
        );
        // Handheld tightens placement cap to 65% regardless of budget size.
        let handheld_budget = HANDHELD_UMA_BUDGET_CAP;
        assert_eq!(
            placement_cap_for(handheld_budget, false, true, true),
            (u128::from(handheld_budget) * 65 / 100) as u64
        );
        assert_eq!(
            placement_cap_for(handheld_budget, true, true, true),
            ((u128::from(handheld_budget) * 65 / 100) as u64).saturating_sub(UPSCALER_ROOM)
        );
    }

    #[test]
    fn handheld_and_16gb_uma_cap_effective_card_budget_when_unset() {
        let system_8gb = 8 * GIB;
        let system_4gb = 4 * GIB;
        // Handheld caps system budget to 4,800 MiB when --card-budget is unset.
        assert_eq!(
            effective_card_budget(system_8gb, 0, true, false, Some(32 * GIB)),
            HANDHELD_UMA_BUDGET_CAP
        );
        assert_eq!(
            effective_card_budget(system_4gb, 0, true, true, Some(16 * GIB)),
            system_4gb
        );
        // Non-handheld 16 GB UMA (<= 18 GiB RAM) also caps to 4,800 MiB.
        assert_eq!(
            effective_card_budget(system_8gb, 0, false, true, Some(16 * GIB)),
            HANDHELD_UMA_BUDGET_CAP
        );
        assert_eq!(
            effective_card_budget(system_8gb, 0, false, true, Some(18 * GIB)),
            HANDHELD_UMA_BUDGET_CAP
        );
        // 24 GB / 32 GB UMA or discrete GPUs keep the system budget.
        assert_eq!(effective_card_budget(system_8gb, 0, false, true, Some(24 * GIB)), system_8gb);
        assert_eq!(effective_card_budget(system_8gb, 0, false, false, Some(16 * GIB)), system_8gb);
        // Explicit --card-budget always wins over the UMA/handheld cap.
        let explicit = 6 * GIB;
        assert_eq!(effective_card_budget(system_8gb, explicit, true, true, Some(16 * GIB)), explicit);
    }

    #[test]
    fn auto_drop_valve_escalates_recovers_and_ignores_brief_spikes() {
        let budget = 6 * GIB;
        let figs = |pct: u64| Some(Figures { budget, system: budget, used: budget * pct / 100 });
        let mut valve = AutoDropValve::new();

        // Brief spike (< 120 frames at 95%) must not trigger.
        for _ in 0..119 {
            assert_eq!(valve.step(true, figs(95)), None);
        }
        assert_eq!(valve.level, 0);
        // Dropping into neutral band resets counter cleanly.
        assert_eq!(valve.step(true, figs(90)), None);
        assert_eq!(valve.high_frames, 0);

        // Sustained pressure (>93%) for 120 consecutive frames -> 0 -> 1.
        for _ in 0..119 {
            assert_eq!(valve.step(true, figs(95)), None);
        }
        assert_eq!(valve.step(true, figs(95)), Some((0, 1)));
        assert_eq!(valve.level, 1);
        assert_eq!((valve.high_frames, valve.extreme_frames, valve.cool_frames), (0, 0, 0));

        // Brief extreme spike (< 60 frames at 98%) must not escalate to 2.
        for _ in 0..59 {
            assert_eq!(valve.step(true, figs(98)), None);
        }
        assert_eq!(valve.step(true, figs(95)), None);
        assert_eq!(valve.level, 1);
        assert_eq!(valve.extreme_frames, 0);

        // Sustained extreme pressure (>97%) for 60 consecutive frames -> 1 -> 2.
        for _ in 0..59 {
            assert_eq!(valve.step(true, figs(98)), None);
        }
        assert_eq!(valve.step(true, figs(98)), Some((1, 2)));
        assert_eq!(valve.level, 2);

        // Neutral band (82%..=93%) holds steady without recovering or escalating.
        for _ in 0..700 {
            assert_eq!(valve.step(true, figs(85)), None);
        }
        assert_eq!(valve.level, 2);

        // Brief recovery (< 600 frames at 80%) interrupted by 85% does not step down.
        for _ in 0..599 {
            assert_eq!(valve.step(true, figs(80)), None);
        }
        assert_eq!(valve.step(true, figs(85)), None);
        assert_eq!(valve.level, 2);

        // Sustained recovery (<82%) for 600 frames -> 2 -> 1, then another 600 -> 1 -> 0.
        for _ in 0..599 {
            assert_eq!(valve.step(true, figs(80)), None);
        }
        assert_eq!(valve.step(true, figs(80)), Some((2, 1)));
        assert_eq!(valve.level, 1);
        for _ in 0..599 {
            assert_eq!(valve.step(true, figs(80)), None);
        }
        assert_eq!(valve.step(true, figs(80)), Some((1, 0)));
        assert_eq!(valve.level, 0);
    }

    #[test]
    fn auto_drop_valve_direct_extreme_and_disable_reset_and_user_precedence() {
        let budget = 6 * GIB;
        let figs = |pct: u64| Some(Figures { budget, system: budget, used: budget * pct / 100 });
        let mut valve = AutoDropValve::new();

        // Extreme pressure straight from level 0 jumps to 2 after 60 frames.
        for _ in 0..59 {
            assert_eq!(valve.step(true, figs(98)), None);
        }
        assert_eq!(valve.step(true, figs(98)), Some((0, 2)));
        assert_eq!(valve.level, 2);

        // Disabling PcOptimized resets level and counters cleanly.
        assert_eq!(valve.step(false, figs(98)), Some((2, 0)));
        assert_eq!(valve.level, 0);
        assert_eq!((valve.high_frames, valve.extreme_frames, valve.cool_frames), (0, 0, 0));
        assert_eq!(valve.step(false, figs(98)), None);

        // Effective drop respects user precedence via max(user, auto).
        assert_eq!(effective_texture_drop(0, 0), 0);
        assert_eq!(effective_texture_drop(0, 1), 1);
        assert_eq!(effective_texture_drop(0, 2), 2);
        assert_eq!(effective_texture_drop(1, 0), 1);
        assert_eq!(effective_texture_drop(1, 2), 2);
        assert_eq!(effective_texture_drop(2, 0), 2);
        assert_eq!(effective_texture_drop(2, 1), 2);
    }

    #[test]
    fn pascal_4gb_enforces_3200_soft_and_3450_hard_vram_thresholds() {
        let system_4gb = 4 * GIB;
        let system_8gb = 8 * GIB;
        let budget = effective_card_budget_for(system_4gb, 0, false, true, false, Some(16 * GIB));
        assert_eq!(budget, 3_450 << 20);
        let budget_8gb = effective_card_budget_for(system_8gb, 0, false, true, false, Some(16 * GIB));
        assert_eq!(budget_8gb, 3_450 << 20);

        let figs = Figures { budget, system: system_4gb, used: 0 };
        assert!(figs.target_for(true) <= 3_200 << 20);
        let figs_large = Figures { budget: system_8gb, system: system_8gb, used: 0 };
        assert_eq!(figs_large.target_for(true), 3_200 << 20);
    }

    #[test]
    fn ultra_light_keeps_effective_card_budget_uncapped() {
        // CRITICAL: ultra-light must NEVER cap effective_card_budget on discrete
        // GPUs (so RTX VRAM budget stays uncapped and VRAM relief -2 never triggers).
        let system_8gb = 8 * GIB;
        let system_12gb = 12 * GIB;
        assert_eq!(
            effective_card_budget_full(system_8gb, 0, false, false, true, false, Some(16 * GIB)),
            system_8gb
        );
        assert_eq!(
            effective_card_budget_full(system_12gb, 0, false, false, true, false, Some(32 * GIB)),
            system_12gb
        );
    }

    #[test]
    fn cardmem_pool_residency_classification_matches_priority_tiers() {
        use crate::residency::ResidencyClass;

        assert_eq!(
            residency_class_for_pool(Pool::Textures, false),
            ResidencyClass::CriticalRenderTarget
        );
        assert_eq!(
            residency_class_for_pool(Pool::Geometry, false),
            ResidencyClass::ActiveGeometry
        );
        assert_eq!(
            residency_class_for_pool(Pool::Streamed, false),
            ResidencyClass::ColdStreamingOrCopy
        );
        assert_eq!(
            residency_class_for_pool(Pool::Copies, true),
            ResidencyClass::ColdStreamingOrCopy
        );
    }

    #[test]
    fn alias_pool_sharing_enables_for_12gb_and_16gb_cards_with_env_override() {
        assert!(share_pool_for(None, Some(8 * GIB)));
        assert!(share_pool_for(None, Some(11 * GIB)));
        assert!(share_pool_for(None, Some(15 * GIB)));
        assert!(!share_pool_for(None, Some(16 * GIB)));
        assert!(!share_pool_for(None, Some(22 * GIB)));
        assert!(!share_pool_for(Some(false), Some(8 * GIB)));
        assert!(share_pool_for(Some(true), Some(24 * GIB)));
    }
}
