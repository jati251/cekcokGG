//! Host textures for the textures the title places, cut from heaps that
//! stay.
//!
//! A committed texture is an allocation of the graphics kernel's on
//! Microsoft's runtime, and the title places textures by the thousand a
//! second while it streams: a capture of a drive had 171,774 of them in
//! 150 s at 0.31 ms each on the title's render thread, 72% of the time of
//! its long frames. A texture placed in a heap that
//! is there already asks the kernel for nothing.
//!
//! The heaps and their pieces are D3D12 Memory Allocator's (`d3d12ma/`,
//! built by `build.rs`). The shim keeps separate pools by size and use,
//! and takes a piece back when the host destroys the texture placed in it
//! (the piece is the texture's private data).
//!
//! Whether a heap may be made for a texture is the budget's word
//! (`crate::cardmem::may_grow`): while the card's use with one more heap is
//! at or under the target, it may; from there a texture takes free space of
//! the heaps there are, which `crate::mips` holds free by dropping kept
//! textures. A texture that finds no room there has a heap made all the
//! same, counted: it is one the title shows. A texture larger than a heap
//! has a heap of its own, counted.
//!
//! A texture that takes 128 KiB or less at the default 64 KiB is placed
//! on 4 KiB instead where the host allows it and it then takes less
//! (`d3d12ma/shim.cpp` `on_4k`): the title streams tens of thousands of
//! textures smaller than 64 KiB, and at the default each takes that. They
//! have heaps of their own, so that their coming and going leaves the
//! larger textures' heaps whole spaces.
//! Counted with the budget's line (`crate::cardmem`).
//!
//! The layer lets a texture go only once the submissions that name
//! it have finished, so a piece is not taken again while the card may use
//! it. A piece holds what the texture before it held: the levels a
//! placement shows are uploaded before they are read
//! (`crate::texevents`).

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESOURCE_DESC, D3D12_RESOURCE_STATES, ID3D12Heap, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter, IDXGIFactory4};
use windows::core::{HRESULT, Interface};

unsafe extern "C" {
    fn larp_d3d12ma_create(
        device: *mut c_void,
        adapter: *mut c_void,
        block: u64,
        rt_priority: u32,
        streaming_priority: u32,
        heaps: *mut *mut c_void,
    ) -> HRESULT;
    fn larp_d3d12ma_texture(
        heaps: *mut c_void,
        device: *mut c_void,
        desc: *const D3D12_RESOURCE_DESC,
        state: i32,
        grow: i32,
        texture: *mut *mut c_void,
        bytes: *mut u64,
        how: *mut u32,
        saved: *mut u64,
        own_heap: *mut *mut c_void,
    ) -> HRESULT;
    fn larp_d3d12ma_bytes(heaps: *mut c_void, all: *mut u64, taken: *mut u64);
    fn larp_d3d12ma_blocks(heaps: *mut c_void, count: *mut u64, bytes: *mut u64);
}

/// Top-tier block sizes. Keep compact blocks below a 10 GiB local budget,
/// step down to 16 MiB under `PcOptimized` when the local budget is under 7 GiB,
/// keep 64 MiB on 12 GB GPUs (10–14 GiB budget) to prevent 128 MiB tail-block
/// fragmentation, and use 128 MiB streaming blocks only on >= 16 GB GPUs
/// (`>= 14 GiB` budget and `>= 4 GiB` headroom).
const BLOCK: u64 = 64 << 20;
const BLOCK_COMPACT: u64 = 32 << 20;
const BLOCK_ULTRA_COMPACT: u64 = 16 << 20;
const BLOCK_HANDHELD: u64 = 8 << 20;
const BLOCK_STREAMING: u64 = 128 << 20;

fn has_streaming_headroom(figures: Option<crate::cardmem::Figures>) -> bool {
    figures.is_some_and(|f| f.budget >= 14 << 30 && f.target().saturating_sub(f.used) >= 4 << 30)
}

fn select_block_size_for(
    override_mb: Option<&str>,
    tight_budget: bool,
    ultra_tight_budget: bool,
    pc_optimized: bool,
    handheld: bool,
    ultra_light: bool,
    pascal_4gb: bool,
    streaming_headroom: bool,
) -> u64 {
    if let Some(raw) = override_mb
        && let Ok(mb) = raw.trim().parse::<u64>()
        && (8..=256).contains(&mb)
    {
        return mb << 20;
    }
    if handheld || pascal_4gb {
        BLOCK_HANDHELD
    } else if ultra_light || (pc_optimized && ultra_tight_budget) {
        BLOCK_ULTRA_COMPACT
    } else if tight_budget {
        BLOCK_COMPACT
    } else if streaming_headroom {
        BLOCK_STREAMING
    } else {
        BLOCK
    }
}

#[cfg(test)]
fn select_block_size(
    override_mb: Option<&str>,
    tight_budget: bool,
    ultra_tight_budget: bool,
    pc_optimized: bool,
    handheld: bool,
) -> u64 {
    select_block_size_for(
        override_mb,
        tight_budget,
        ultra_tight_budget,
        pc_optimized,
        handheld,
        false,
        false,
        false,
    )
}

/// The allocator and its pools (the shim's `Heaps`), kept for the run.
struct Allocator {
    raw: *mut c_void,
    block: u64,
}
// SAFETY: D3D12 Memory Allocator's allocator is made for use from any
// thread (its own locks).
unsafe impl Send for Allocator {}
// SAFETY: as above.
unsafe impl Sync for Allocator {}

static ALLOCATOR: OnceLock<Option<Allocator>> = OnceLock::new();

fn allocator(host: &crate::host::Host) -> Option<&'static Allocator> {
    if let Some(a) = ALLOCATOR.get() {
        return a.as_ref();
    }
    // Query budget before entering `OnceLock::get_or_init` to avoid any re-entrancy
    // through `cardmem::look() -> texheap::bytes()`.
    let override_mb = std::env::var("LARP_TEX_BLOCK_MB").ok();
    let tight = crate::cardmem::tight_budget();
    let ultra_tight = crate::cardmem::ultra_tight_budget();
    let streaming_headroom = has_streaming_headroom(crate::cardmem::figures());
    let block = select_block_size_for(
        override_mb.as_deref(),
        tight,
        ultra_tight,
        true,
        crate::console::is_handheld(),
        false,
        crate::console::is_pascal_4gb(),
        streaming_headroom,
    );
    let residency_on = crate::residency::enabled();
    let (rt_priority, streaming_priority) = if residency_on {
        (
            crate::residency::ResidencyClass::CriticalRenderTarget.raw_priority(),
            crate::residency::ResidencyClass::ColdStreamingOrCopy.raw_priority(),
        )
    } else {
        (0, 0)
    };
    ALLOCATOR
        .get_or_init(|| {
            // SAFETY: plain queries and object creation; the allocator
            // holds the device and the adapter it is given.
            let made = unsafe {
                (|| -> windows::core::Result<Allocator> {
                    let adapter: IDXGIAdapter = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))?
                        .EnumAdapterByLuid(host.device.GetAdapterLuid())?;
                    let mut allocator = std::ptr::null_mut();
                    larp_d3d12ma_create(
                        host.device.as_raw(),
                        adapter.as_raw(),
                        block,
                        rt_priority,
                        streaming_priority,
                        &mut allocator,
                    )
                    .ok()?;
                    Ok(Allocator { raw: allocator, block })
                })()
            };
            match made {
                Ok(allocator) => {
                    tracing::info!(
                        residency_priority = residency_on,
                        "placed textures: host textures cut from D3D12 Memory Allocator's size-segregated pools \
                         (top block {} MiB)",
                        block >> 20
                    );
                    Some(allocator)
                }
                Err(e) => {
                    tracing::error!(error = %e, "placed textures: no allocator for their host textures: none is made");
                    None
                }
            }
        })
        .as_ref()
}

/// A host texture of `desc` (the host's layout) in `state`, placed in a
/// piece of a heap of the allocator's (module comment: whether one may be
/// made for it). `None`, said once, if the allocator or the host refuses
/// it.
#[track_caller]
pub(crate) fn texture(
    host: &crate::host::Host,
    desc: *const D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> Option<ID3D12Resource> {
    let allocator = allocator(host)?;
    let mut texture = std::ptr::null_mut();
    let mut own_heap: *mut c_void = std::ptr::null_mut();
    let (mut bytes, mut how, mut saved) = (0u64, 0u32, 0u64);
    let grow = crate::cardmem::may_grow(allocator.block);
    let residency_on = crate::residency::enabled();
    let own_heap_out = if residency_on { &mut own_heap as *mut *mut c_void } else { std::ptr::null_mut() };
    // SAFETY: the allocator and the device are live; `desc` is a whole
    // description the caller holds; the out pointers are ours.
    let made = unsafe {
        larp_d3d12ma_texture(
            allocator.raw,
            host.device.as_raw(),
            desc,
            state.0,
            grow.into(),
            &mut texture,
            &mut bytes,
            &mut how,
            &mut saved,
            own_heap_out,
        )
    };
    if made.is_err() || texture.is_null() {
        if !own_heap.is_null() {
            // SAFETY: an AddRef'd `ID3D12Heap` reference returned by `larp_d3d12ma_texture`.
            let _ = unsafe { ID3D12Heap::from_raw(own_heap) };
        }
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::error!(
                error = %windows::core::Error::from(made),
                bytes,
                "placed textures: a host texture could not be placed in a heap: none is made (said once)"
            );
        });
        return None;
    }
    if residency_on {
        // SAFETY: `desc` is valid for the duration of this call.
        let class = crate::residency::classify_resource_desc(unsafe { &*desc }, !grow);
        if !own_heap.is_null() {
            // Dedicated heap (`how == 2`): not part of a custom pool, so apply
            // explicit `ID3D12Device1::SetResidencyPriority` directly to its heap.
            // SAFETY: an AddRef'd `ID3D12Heap` reference returned by `larp_d3d12ma_texture`.
            let heap = unsafe { ID3D12Heap::from_raw(own_heap) };
            let _ = crate::residency::set_heap_priority(&host.device, &heap, class);
        } else {
            // Pooled allocation: pool-level `ResidencyPriority` was configured at
            // `larp_d3d12ma_create`; record telemetry for this placement.
            crate::residency::record_assignment(class, true);
        }
    }
    match how & 3 {
        1 => crate::cardmem::add(crate::cardmem::PAST_TARGET, 1),
        2 => crate::cardmem::add(crate::cardmem::OWN_HEAP, 1),
        _ => {}
    }
    crate::cardmem::add(crate::cardmem::PLACED, 1);
    if how & 4 != 0 {
        crate::cardmem::add(crate::cardmem::PLACED_SMALL, 1);
        crate::cardmem::add(crate::cardmem::PLACED_SMALL_SAVED, saved);
    }
    crate::made::at("texture placed in a heap", bytes);
    // SAFETY: a reference the call gave us.
    Some(unsafe { ID3D12Resource::from_raw(texture) })
}

/// The bytes of the heaps on the card and, of them, those in pieces taken
/// (the allocator's own counts); `None` before the first texture. A piece
/// given back is free space of its heap, for the next texture: the heap
/// itself goes back to the system only when it is empty, so letting
/// textures go lowers the second figure and, as a rule, not the card's
/// memory in use.
pub(crate) fn bytes() -> Option<[u64; 2]> {
    let allocator = ALLOCATOR.get()?.as_ref()?;
    let (mut heaps, mut taken) = (0u64, 0u64);
    // SAFETY: the allocator is live for the run; the out pointers are ours.
    unsafe { larp_d3d12ma_bytes(allocator.raw, &mut heaps, &mut taken) };
    Some([heaps, taken])
}

/// The pools' heaps, their count and bytes, and the bytes of all the
/// allocator's heaps (the rest are heaps of one texture); `None` before
/// the first texture. A pass over the heaps: for a line, not a frame.
pub(crate) fn blocks() -> Option<[u64; 3]> {
    let allocator = ALLOCATOR.get()?.as_ref()?;
    let (mut count, mut pooled, mut all, mut taken) = (0u64, 0u64, 0u64, 0u64);
    // SAFETY: the allocator is live for the run; the out pointers are ours.
    unsafe {
        larp_d3d12ma_blocks(allocator.raw, &mut count, &mut pooled);
        larp_d3d12ma_bytes(allocator.raw, &mut all, &mut taken);
    }
    Some([count, pooled, all])
}

#[cfg(test)]
mod tests {
    use super::{
        BLOCK, BLOCK_COMPACT, BLOCK_HANDHELD, BLOCK_STREAMING, BLOCK_ULTRA_COMPACT,
        has_streaming_headroom, select_block_size, select_block_size_for,
    };

    #[test]
    fn heap_block_override_is_bounded() {
        assert_eq!(select_block_size(None, true, false, false, false), BLOCK_COMPACT);
        assert_eq!(select_block_size(None, false, false, false, false), BLOCK);
        assert_eq!(select_block_size(None, true, true, false, false), BLOCK_COMPACT);
        assert_eq!(select_block_size(None, true, true, true, false), BLOCK_ULTRA_COMPACT);
        assert_eq!(select_block_size(None, true, false, true, false), BLOCK_COMPACT);
        assert_eq!(select_block_size(None, true, true, true, true), BLOCK_HANDHELD);
        assert_eq!(select_block_size(Some(" 8 "), false, false, false, false), 8 << 20);
        assert_eq!(select_block_size(Some("256"), true, true, true, true), 256 << 20);
        assert_eq!(select_block_size(Some("7"), true, false, false, false), BLOCK_COMPACT);
        assert_eq!(select_block_size(Some("7"), true, true, true, false), BLOCK_ULTRA_COMPACT);
        assert_eq!(select_block_size(Some("257"), false, false, false, false), BLOCK);
    }

    #[test]
    fn profile_block_sizing_uses_16mib_for_ultra_light_and_8mib_for_pascal_4gb() {
        // ultra-light -> 16 MiB regardless of tight/ultra_tight flags.
        assert_eq!(
            select_block_size_for(None, false, false, false, false, true, false, true),
            16 << 20
        );
        assert_eq!(
            select_block_size_for(None, true, false, false, false, true, false, false),
            16 << 20
        );
        assert_eq!(
            select_block_size_for(None, true, true, true, false, true, false, false),
            16 << 20
        );

        // pascal-4gb -> 8 MiB regardless of other flags.
        assert_eq!(
            select_block_size_for(None, false, false, false, false, false, true, true),
            8 << 20
        );
        assert_eq!(
            select_block_size_for(None, true, true, true, false, true, true, false),
            8 << 20
        );

        // Roomy >= 16 GB GPU (>= 14 GiB budget) -> 128 MiB streaming blocks;
        // 12 GB GPUs (10–11.5 GiB budget) stay at 64 MiB to curb tail-block slack.
        let card = |budget, used| Some(crate::cardmem::Figures { budget, used, system: 16 << 30 });
        assert!(has_streaming_headroom(card(15 << 30, 1 << 30)));
        assert!(!has_streaming_headroom(card(11 << 30, 1 << 30)));
        assert!(!has_streaming_headroom(card(10 << 30, 1 << 30)));
        assert!(!has_streaming_headroom(card(5 << 30, 0)));
        assert!(!has_streaming_headroom(card(15 << 30, 12 << 30)));
        assert!(!has_streaming_headroom(None));
        assert_eq!(
            select_block_size_for(None, false, false, true, false, false, false, true),
            BLOCK_STREAMING
        );

        // Explicit valid LARP_TEX_BLOCK_MB override wins; negative/malformed falls back.
        assert_eq!(
            select_block_size_for(Some("32"), false, false, false, false, true, false, false),
            32 << 20
        );
        for bad in ["", "   ", "0", "-8", "7", "257", "abc", "16mb"] {
            assert_eq!(
                select_block_size_for(Some(bad), false, false, false, false, true, false, false),
                16 << 20,
                "malformed `{bad}` should fall back to 16 MiB on ultra-light"
            );
            assert_eq!(
                select_block_size_for(Some(bad), false, false, false, false, false, true, false),
                8 << 20,
                "malformed `{bad}` should fall back to 8 MiB on pascal-4gb"
            );
        }
    }
}
