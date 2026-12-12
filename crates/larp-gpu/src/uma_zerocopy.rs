//! True Zero-Copy Unified Memory Architecture (UMA) heap mapping (`LARP_UMA_ZEROCOPY`).
//!
//! Designed for 16 GB UMA handhelds (e.g. MSI Claw Core Ultra 5 135H / Intel Arc iGPU)
//! where CPU and GPU physically share LPDDR5X RAM. Uses
//! `ID3D12Device3::OpenExistingHeapFromAddress` to expose 64 KiB-aligned title memory
//! directly to the GPU without maintaining a duplicate 1+ GB staging/VRAM copy.
//!
//! Automatically active on `Console::Handheld` when the host adapter reports `UMA = true`,
//! opt-in via `LARP_UMA_ZEROCOPY=1`, and safely opt-out via `LARP_UMA_ZEROCOPY=0`.
//! On discrete GPUs (`uma == false`), always disabled with zero overhead.

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

/// Required address and size alignment for `OpenExistingHeapFromAddress` (64 KiB).
pub const ALIGNMENT: usize = 64 * 1024;

/// Parses `LARP_UMA_ZEROCOPY` (`auto` | `1` | `0`).
pub fn resolve_enabled(raw: Option<&str>, uma: bool, handheld: bool) -> bool {
    if !uma {
        return false;
    }
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("0" | "off" | "false" | "no") => false,
        Some("1" | "on" | "true" | "yes") => true,
        _ => handheld,
    }
}

/// Validates whether `(addr, size)` satisfies the 64 KiB alignment and non-zero
/// invariants required by `ID3D12Device3::OpenExistingHeapFromAddress`.
pub const fn is_mappable_range(addr: usize, size: usize) -> bool {
    addr != 0
        && size >= ALIGNMENT
        && (addr & (ALIGNMENT - 1)) == 0
        && (size & (ALIGNMENT - 1)) == 0
}

/// Whether zero-copy UMA mapping is active for this process on the current adapter.
pub fn active(uma: bool) -> bool {
    static ACTIVE: OnceLock<bool> = OnceLock::new();
    *ACTIVE.get_or_init(|| {
        let raw = std::env::var("LARP_UMA_ZEROCOPY").ok();
        let on = resolve_enabled(raw.as_deref(), uma, crate::console::is_handheld());
        if on {
            tracing::info!(
                "uma_zerocopy: true zero-copy UMA heap mapping enabled (ID3D12Device3::OpenExistingHeapFromAddress)"
            );
        }
        on
    })
}

/// Attempts to wrap an existing 64 KiB-aligned CPU virtual memory range as a zero-copy
/// `ID3D12Heap` via `ID3D12Device3::OpenExistingHeapFromAddress`.
///
/// Returns `None` gracefully on discrete GPUs, misaligned pointers, or driver refusal
/// so callers seamlessly fall back to standard committed/placed heaps.
///
/// # Safety
/// `ptr` must point to a valid, committed, 64 KiB-aligned memory allocation that remains
/// alive for at least the lifetime of the returned `ID3D12Heap`.
pub unsafe fn try_open_existing_heap(
    device: &ID3D12Device,
    uma: bool,
    ptr: *const c_void,
    size: usize,
) -> Option<ID3D12Heap> {
    if !active(uma) || !is_mappable_range(ptr as usize, size) {
        return None;
    }
    let device3: ID3D12Device3 = device.cast().ok()?;
    // SAFETY: caller guarantees `ptr` is valid, committed, 64 KiB-aligned, and outlives the heap.
    unsafe { device3.OpenExistingHeapFromAddress::<ID3D12Heap>(ptr).ok() }
}

#[cfg(test)]
mod tests {
    use super::{ALIGNMENT, is_mappable_range, resolve_enabled};

    #[test]
    fn resolve_enabled_requires_uma_and_defaults_on_for_handheld() {
        // Discrete GPU (uma=false) never enables zero-copy UMA, even with =1.
        assert!(!resolve_enabled(None, false, false));
        assert!(!resolve_enabled(None, false, true));
        assert!(!resolve_enabled(Some("1"), false, true));

        // UMA GPU: auto-ON on handheld, opt-in on desktop UMA, opt-out via =0.
        assert!(!resolve_enabled(None, true, false));
        assert!(resolve_enabled(None, true, true));
        assert!(resolve_enabled(Some("1"), true, false));
        assert!(!resolve_enabled(Some("0"), true, true));
        assert!(!resolve_enabled(Some("off"), true, true));
    }

    #[test]
    fn is_mappable_range_enforces_64kib_alignment() {
        assert!(!is_mappable_range(0, ALIGNMENT));
        assert!(!is_mappable_range(ALIGNMENT, 0));
        assert!(!is_mappable_range(ALIGNMENT, ALIGNMENT - 1));
        assert!(!is_mappable_range(ALIGNMENT + 4096, ALIGNMENT));
        assert!(is_mappable_range(ALIGNMENT, ALIGNMENT));
        assert!(is_mappable_range(ALIGNMENT * 16, ALIGNMENT * 32));
    }
}
