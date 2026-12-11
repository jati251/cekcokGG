//! Which console or profile the title runs under. Titles pick settings
//! (resolution, memory budgets) by console model, so the user chooses;
//! `PcOptimized` presents Series S (`0x60`) to the guest while activating
//! hardware-adaptive PC CPU/VRAM optimizations that preserve original visuals.

use std::sync::atomic::{AtomicU8, Ordering};

const GIB: usize = 1 << 30;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Console {
    #[default]
    SeriesX = 0,
    SeriesS = 1,
    PcOptimized = 2,
}

impl Console {
    /// Title memory in bytes: (GPU-optimal, standard). Series X in the
    /// advanced configuration; Series S and PC-Optimized expose the Series S
    /// console-mode range (7,776 MiB) to the guest title.
    pub const fn title_memory(self) -> (usize, usize) {
        match self {
            Console::SeriesX => (10 * GIB, 7 * GIB / 2),
            Console::SeriesS | Console::PcOptimized => (0, 7_776 << 20),
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Console::SeriesX => "Xbox Series X",
            Console::SeriesS => "Xbox Series S",
            Console::PcOptimized => "PC-Optimized (cekcokGG)",
        }
    }

    /// True for profiles that present Xbox Series S (`0x60`) to the guest title.
    pub const fn is_series_s_guest(self) -> bool {
        matches!(self, Console::SeriesS | Console::PcOptimized)
    }

    /// True when the cekcokGG hardware-adaptive PC-Optimized profile is active.
    pub const fn is_pc_optimized(self) -> bool {
        matches!(self, Console::PcOptimized)
    }
}

static CONSOLE: AtomicU8 = AtomicU8::new(Console::SeriesX as u8);

/// Set before the title starts.
pub fn set(console: Console) {
    CONSOLE.store(console as u8, Ordering::Relaxed);
}

pub fn current() -> Console {
    match CONSOLE.load(Ordering::Relaxed) {
        1 => Console::SeriesS,
        2 => Console::PcOptimized,
        _ => Console::SeriesX,
    }
}

/// Convenience check: true when the active profile presents Series S (`0x60`) to the guest.
pub fn is_series_s_guest() -> bool {
    current().is_series_s_guest()
}

/// Convenience check: true when the active profile is `Console::PcOptimized`.
pub fn is_pc_optimized() -> bool {
    current().is_pc_optimized()
}
