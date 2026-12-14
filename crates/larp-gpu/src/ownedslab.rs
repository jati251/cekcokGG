//! Host copies of memory the GPU owns outside the title's alias pool
//! (`crate::shadow`'s owned copies), placed in heaps shared by many.
//!
//! Each such copy was a committed buffer of its own. Making one is a call
//! into the kernel, 1 to 3 ms on an RTX 5060, on the title's render thread
//! that binds the view asking for it. A frame reset made about 210 of them
//! in one frame (190 to 370 ms of the reset's stall), and the world's entry
//! 2,320 (640 ms). Placing a buffer in a heap made already takes
//! microseconds.
//!
//! A copy is placed at the next free offset of the heap made last, and a
//! range is never placed twice: a heap is zeroed when it is made, so a copy
//! starts with zeroed bytes, as a committed buffer did. When a copy does not
//! fit, a new heap is made and the last one is let go here: each placed copy
//! holds its heap (`crate::poolheap::hold`), so a heap goes with the last
//! copy in it, after the card is done with that copy. A copy larger than
//! [`LARGEST`] is committed as before, and so is one whose heap or placement
//! the host refuses.
//!
//! **What heaps keep.** A copy that lives on keeps its whole heap, with the
//! ranges of copies gone before it. So the bytes of the copies alive
//! (`Counts::live`) and of the heaps they keep (`Counts::kept`) are
//! counted, and a heap is made only while the heaps kept, with it, stay
//! within twice the copies alive and [`SLACK`] ([`may_grow`]). Past that a
//! copy is committed on its own until copies are let go. So the heaps
//! kept never pass twice the most bytes of copies alive at once, the slack
//! and the heap being filled; a committed buffer each kept the bytes alive.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_CPU_PAGE_PROPERTY_WRITE_BACK, D3D12_HEAP_DESC, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_CUSTOM, D3D12_HEAP_TYPE_DEFAULT,
    D3D12_MEMORY_POOL_L0, ID3D12Heap,
};

/// The bytes of a heap.
const HEAP: u64 = 16 << 20;
/// Smaller heap under `PcOptimized` when card budget is under 7 GiB.
const HEAP_COMPACT: u64 = 8 << 20;
/// Leanest heap under `Handheld` (16 GB UMA).
const HEAP_HANDHELD: u64 = 4 << 20;
/// The largest copy placed: one heap holds 16 of them at least (8 in compact mode, 4 in handheld).
const LARGEST: u64 = 1 << 20;
/// A buffer's placement alignment.
const ALIGN: u64 = 1 << 16;
/// What the heaps kept may hold past twice the copies alive.
const SLACK: u64 = 64 << 20;
/// Tighter slack under `PcOptimized` when card budget is under 7 GiB.
const SLACK_COMPACT: u64 = 32 << 20;
/// Leanest slack under `Handheld` (16 GB UMA).
const SLACK_HANDHELD: u64 = 16 << 20;

const fn slab_limits(ultra_tight: bool, pc_optimized: bool, handheld: bool) -> (u64, u64) {
    if handheld {
        (HEAP_HANDHELD, SLACK_HANDHELD)
    } else if pc_optimized && ultra_tight {
        (HEAP_COMPACT, SLACK_COMPACT)
    } else {
        (HEAP, SLACK)
    }
}

/// The bytes of copies placed and alive, and of the heaps that hold them
/// (with the one placed in now).
#[derive(Default)]
struct Counts {
    live: AtomicU64,
    kept: AtomicU64,
}

static COUNTS: Counts = Counts {
    live: AtomicU64::new(0),
    kept: AtomicU64::new(0),
};

/// A heap's share of `Counts::kept`, given back when the last copy in it
/// and the heap's turn as the one placed in are over.
struct Book {
    counts: &'static Counts,
    heap_bytes: u64,
}

impl Drop for Book {
    fn drop(&mut self) {
        self.counts.kept.fetch_sub(self.heap_bytes, Relaxed);
    }
}

/// A copy's place: kept with the copy, it counts the copy's bytes as alive
/// and its heap as kept until the copy is let go.
pub(crate) struct Placed {
    book: Arc<Book>,
    bytes: u64,
}

impl Drop for Placed {
    fn drop(&mut self) {
        self.book.counts.live.fetch_sub(self.bytes, Relaxed);
    }
}

/// Where in a heap of `heap_size` bytes whose next free offset is `next` a
/// buffer of `size` bytes goes (the offset, and the next free one after it);
/// `None` if it does not fit.
fn fit_in(next: u64, size: u64, heap_size: u64) -> Option<(u64, u64)> {
    let at = next.checked_next_multiple_of(ALIGN)?;
    let end = at.checked_add(size.checked_next_multiple_of(ALIGN)?)?;
    (end <= heap_size).then_some((at, end))
}

#[cfg(test)]
fn fit(next: u64, size: u64) -> Option<(u64, u64)> {
    fit_in(next, size, HEAP)
}

/// Whether one more heap of `heap_size` bytes may be made for a copy of `size`
/// bytes, with `live` bytes of copies alive and `kept` bytes of heaps kept.
fn may_grow(live: u64, kept: u64, size: u64, heap_size: u64, slack: u64) -> bool {
    kept.saturating_add(heap_size)
        <= live
            .saturating_add(size)
            .saturating_mul(2)
            .saturating_add(slack)
}

/// The heap placed in now, its size, and its next free offset.
struct Now<H> {
    heap: H,
    size: u64,
    next: u64,
    book: Arc<Book>,
}

/// The heaps copies are placed in, of `H` (a host heap; a stand-in in the
/// tests).
struct Slabs<H> {
    counts: &'static Counts,
    now: Option<Now<H>>,
}

impl<H: Clone> Slabs<H> {
    /// A heap and an offset in it, never placed before, for a buffer of
    /// `size` bytes, made by `make` if the last does not hold it; `None`
    /// for a copy to commit on its own.
    #[cfg(test)]
    fn place_with_limits(
        &mut self,
        size: u64,
        heap_size: u64,
        slack: u64,
        make: impl FnOnce(u64) -> Option<H>,
    ) -> Option<(H, u64, Placed)> {
        if size == 0 || size > LARGEST {
            return None;
        }
        let bytes = size.next_multiple_of(ALIGN);
        let counts = self.counts;
        if let Some(n) = self.now.as_mut()
            && let Some((at, end)) = fit_in(n.next, bytes, n.size)
        {
            n.next = end;
            counts.live.fetch_add(bytes, Relaxed);
            let placed = Placed {
                book: n.book.clone(),
                bytes,
            };
            return Some((n.heap.clone(), at, placed));
        }
        // The last heap is let go here: the copies in it hold it.
        self.now = None;
        if !may_grow(counts.live.load(Relaxed), counts.kept.load(Relaxed), bytes, heap_size, slack) {
            return None;
        }
        let heap = make(heap_size)?;
        counts.kept.fetch_add(heap_size, Relaxed);
        let book = Arc::new(Book { counts, heap_bytes: heap_size });
        let (at, end) = fit_in(0, bytes, heap_size)?;
        counts.live.fetch_add(bytes, Relaxed);
        let placed = Placed {
            book: book.clone(),
            bytes,
        };
        self.now = Some(Now {
            heap: heap.clone(),
            size: heap_size,
            next: end,
            book,
        });
        Some((heap, at, placed))
    }

    #[cfg(test)]
    fn place(&mut self, size: u64, make: impl FnOnce() -> Option<H>) -> Option<(H, u64, Placed)> {
        self.place_with_limits(size, HEAP, SLACK, |_| make())
    }
}

static SHARED_COUNTS: Counts = Counts {
    live: AtomicU64::new(0),
    kept: AtomicU64::new(0),
};

static SLABS: Mutex<Slabs<ID3D12Heap>> = Mutex::new(Slabs {
    counts: &COUNTS,
    now: None,
});

static SHARED: Mutex<Slabs<ID3D12Heap>> = Mutex::new(Slabs {
    counts: &SHARED_COUNTS,
    now: None,
});

/// Whether owned-copy slab placement is enabled (`LARP_COPY_SLAB`, default on).
fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::perf_flags::env_bool(&ON, "LARP_COPY_SLAB", "owned-copy slab heaps")
}

/// A heap and an offset in it, never placed before, for a buffer of
/// `size` bytes, and the place to keep with the copy; `None` for a copy to
/// commit on its own.
pub(crate) fn place(size: u64) -> Option<(ID3D12Heap, u64, Placed)> {
    if !enabled() {
        return None;
    }
    place_in(&SLABS, size, false)
}

/// A small shadow buffer placed in a GPU (`shared = false`) or CPU-visible
/// write-back (`shared = true`) slab heap (`LARP_SHADOW_SLABS`, default on).
pub(crate) fn shadow_buffer(size: u64, shared: bool) -> Option<(windows::Win32::Graphics::Direct3D12::ID3D12Resource, Placed)> {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if size == 0 || size > LARGEST || !crate::perf_flags::env_bool(&ON, "LARP_SHADOW_SLABS", "pool small shadow buffers") {
        return None;
    }
    let (heap, offset, placed) = if shared {
        place_in(&SHARED, size, true)?
    } else {
        place(size)?
    };
    let buffer = crate::host::host()?.uav_buffer_from(&heap, offset, size)?;
    if !crate::poolheap::hold(&buffer, &heap) {
        return None;
    }
    crate::host::note_buffer(if shared { "shared" } else { "unordered access" }, &buffer, size);
    Some((buffer, placed))
}

fn place_in(slabs_lock: &Mutex<Slabs<ID3D12Heap>>, size: u64, shared: bool) -> Option<(ID3D12Heap, u64, Placed)> {
    if size == 0 || size > LARGEST {
        return None;
    }
    let (heap_size, slack) = slab_limits(
        crate::cardmem::ultra_tight_budget(),
        true,
        crate::console::is_handheld(),
    );
    let bytes = size.next_multiple_of(ALIGN);
    // Fast path under lock: place into the current slab if it fits; otherwise check
    // `may_grow` and release the lock before calling D3D12 `CreateHeap` (1-3 ms kernel call).
    {
        let mut slabs = slabs_lock.lock().unwrap_or_else(|e| e.into_inner());
        let counts = slabs.counts;
        if let Some(n) = slabs.now.as_mut()
            && let Some((at, end)) = fit_in(n.next, bytes, n.size)
        {
            n.next = end;
            counts.live.fetch_add(bytes, Relaxed);
            return Some((n.heap.clone(), at, Placed { book: n.book.clone(), bytes }));
        }
        slabs.now = None;
        if !may_grow(counts.live.load(Relaxed), counts.kept.load(Relaxed), bytes, heap_size, slack) {
            return None;
        }
    }
    // Create the new heap with NO lock held so concurrent threads are never stalled.
    let heap = make(heap_size, shared)?;
    let (result, unused_heap) = {
        let mut slabs = slabs_lock.lock().unwrap_or_else(|e| e.into_inner());
        let counts = slabs.counts;
        if let Some(n) = slabs.now.as_mut()
            && let Some((at, end)) = fit_in(n.next, bytes, n.size)
        {
            // Another thread created a new slab while we were in `CreateHeap`; use theirs
            // and drop our spare heap outside the lock.
            n.next = end;
            counts.live.fetch_add(bytes, Relaxed);
            (Some((n.heap.clone(), at, Placed { book: n.book.clone(), bytes })), Some(heap))
        } else {
            let (at, end) = fit_in(0, bytes, heap_size)?;
            counts.kept.fetch_add(heap_size, Relaxed);
            counts.live.fetch_add(bytes, Relaxed);
            let book = Arc::new(Book { counts, heap_bytes: heap_size });
            let placed = Placed { book: book.clone(), bytes };
            slabs.now = Some(Now {
                heap: heap.clone(),
                size: heap_size,
                next: end,
                book,
            });
            (Some((heap, at, placed)), None)
        }
    };
    drop(unused_heap);
    result
}

fn properties(shared: bool) -> D3D12_HEAP_PROPERTIES {
    if shared {
        D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        }
    } else {
        D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        }
    }
}

fn make(heap_size: u64, shared: bool) -> Option<ID3D12Heap> {
    let host = crate::host::host()?;
    let counts = if shared { &SHARED_COUNTS } else { &COUNTS };
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: heap_size,
        Properties: properties(shared),
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    let made = unsafe { host.device.CreateHeap(&desc, &mut heap) };
    let Some(heap) = made.as_ref().ok().and(heap) else {
        static SAID: [std::sync::Once; 2] = [const { std::sync::Once::new() }; 2];
        SAID[usize::from(shared)].call_once(|| {
            tracing::warn!(error = ?made.err(), shared, "host copies: no heap to place them in: each is made on its own (said once)")
        });
        return None;
    };
    crate::hostmem::heap(crate::hostmem::Pool::Copies, &heap);
    crate::host::name(&heap, || {
        if shared {
            "shared buffer copies".to_owned()
        } else {
            "GPU buffer copies".to_owned()
        }
    });
    tracing::debug!(
        heap_mb = heap_size >> 20,
        shared,
        live_mb = counts.live.load(Relaxed) >> 20,
        kept_mb = (counts.kept.load(Relaxed) + heap_size) >> 20,
        "host copies: a heap made for copies of memory"
    );
    Some(heap)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts() -> &'static Counts {
        Box::leak(Box::default())
    }

    #[test]
    fn copies_are_placed_one_after_another_on_64_kib() {
        assert_eq!(fit(0, 1), Some((0, ALIGN)));
        assert_eq!(fit(ALIGN, 3 * ALIGN), Some((ALIGN, 4 * ALIGN)));
        assert_eq!(fit(ALIGN + 1, ALIGN), Some((2 * ALIGN, 3 * ALIGN)));
    }

    #[test]
    fn a_copy_that_does_not_fit_asks_for_a_new_heap() {
        assert_eq!(fit(HEAP - ALIGN, ALIGN), Some((HEAP - ALIGN, HEAP)));
        assert_eq!(fit(HEAP - ALIGN, ALIGN + 1), None);
        assert_eq!(fit(HEAP, 1), None);
        assert_eq!(fit(u64::MAX - 1, ALIGN), None);
    }

    #[test]
    fn the_largest_copy_fits_a_fresh_heap_many_times() {
        const { assert!(LARGEST <= HEAP / 16) };
        assert_eq!(fit(0, LARGEST), Some((0, LARGEST)));
    }

    #[test]
    fn copies_and_heaps_are_counted_until_let_go() {
        let c = counts();
        let mut slabs = Slabs::<u32> {
            counts: c,
            now: None,
        };
        let a = slabs.place(1, || Some(1)).unwrap();
        let b = slabs.place(ALIGN + 1, || unreachable!()).unwrap();
        assert_eq!((a.0, a.1, b.0, b.1), (1, 0, 1, ALIGN));
        assert_eq!(
            (c.live.load(Relaxed), c.kept.load(Relaxed)),
            (3 * ALIGN, HEAP)
        );
        assert!(slabs.place(LARGEST + 1, || unreachable!()).is_none());
        drop((a, b));
        assert_eq!(c.live.load(Relaxed), 0);
        // The heap placed in now is still kept.
        assert_eq!(c.kept.load(Relaxed), HEAP);
        slabs.now = None;
        assert_eq!(c.kept.load(Relaxed), 0);
    }

    /// Places 200,000 copies of 64 KiB, the `n`th let go `life(n)` copies
    /// later (never for `None`), and checks after each that the heaps kept
    /// stay within twice the most copies alive so far, the slack and the
    /// heap being filled. Returns the copies placed, those left to commit,
    /// and the bytes of copies alive and of heaps kept at the end.
    fn churn(life: impl Fn(u32) -> Option<u32>) -> (u32, u32, u64, u64) {
        let c = counts();
        let mut slabs = Slabs::<u32> {
            counts: c,
            now: None,
        };
        let mut alive: std::collections::BTreeMap<u32, Vec<Placed>> = Default::default();
        let mut forever = Vec::new();
        let (mut placed, mut committed, mut most) = (0, 0, 0);
        for n in 0..200_000u32 {
            alive.remove(&n);
            match slabs.place(ALIGN, || Some(n)) {
                Some((_, _, p)) => {
                    placed += 1;
                    match life(n) {
                        Some(l) => alive.entry(n + l.max(1)).or_default().push(p),
                        None => forever.push(p),
                    }
                }
                None => committed += 1,
            }
            let (live, kept) = (c.live.load(Relaxed), c.kept.load(Relaxed));
            most = most.max(live);
            assert!(
                kept <= 2 * most + SLACK + HEAP,
                "kept {kept} most alive {most} at {n}"
            );
        }
        (
            placed,
            committed,
            c.live.load(Relaxed),
            c.kept.load(Relaxed),
        )
    }

    /// Copies let go after a few hundred others, as a frame's are: all are
    /// placed.
    #[test]
    fn short_lived_copies_are_all_placed() {
        let (placed, committed, _, kept) = churn(|n| Some(200 + n % 300));
        assert_eq!((placed, committed), (200_000, 0));
        // The copies of about two heaps alive at the end.
        assert!(kept <= 3 * HEAP, "kept {kept}");
    }

    /// Lifetimes from one copy to about 100,000, spread: the heaps kept stay
    /// within the bound, and every copy is placed or committed.
    #[test]
    fn staggered_lifetimes_stay_within_the_bound() {
        let (placed, committed, _, _) = churn(|n| Some(n.wrapping_mul(2_654_435_761) % 100_000));
        assert_eq!(placed + committed, 200_000);
    }

    /// One copy in seven kept for good pins every heap: past the bound the
    /// rest are committed on their own, and the heaps kept stay within it.
    #[test]
    fn copies_kept_for_good_fall_back_to_their_own_buffers() {
        let (placed, committed, _, _) = churn(|n| (n % 7 != 0).then_some(300));
        assert!(
            placed > 0 && committed > 0,
            "placed {placed} committed {committed}"
        );
    }

    #[test]
    fn pc_optimized_ultra_tight_tier_uses_eight_mib_heap_and_thirty_two_mib_slack() {
        assert_eq!(slab_limits(false, false, false), (HEAP, SLACK));
        assert_eq!(slab_limits(true, false, false), (HEAP, SLACK));
        assert_eq!(slab_limits(false, true, false), (HEAP, SLACK));
        assert_eq!(slab_limits(true, true, false), (HEAP_COMPACT, SLACK_COMPACT));
        assert_eq!(slab_limits(false, true, true), (HEAP_HANDHELD, SLACK_HANDHELD));
        assert_eq!(slab_limits(true, true, true), (HEAP_HANDHELD, SLACK_HANDHELD));

        let c = counts();
        let mut slabs = Slabs::<u32> { counts: c, now: None };
        let (heap_size, slack) = slab_limits(true, true, false);
        let p = slabs.place_with_limits(ALIGN, heap_size, slack, |sz| {
            assert_eq!(sz, HEAP_COMPACT);
            Some(1)
        });
        assert!(p.is_some());
        assert_eq!(c.kept.load(Relaxed), HEAP_COMPACT);
        drop(p);
        slabs.now = None;
        assert_eq!(c.kept.load(Relaxed), 0);

        let (handheld_heap, handheld_slack) = slab_limits(true, true, true);
        let p = slabs.place_with_limits(LARGEST, handheld_heap, handheld_slack, |sz| {
            assert_eq!(sz, HEAP_HANDHELD);
            Some(2)
        });
        assert!(p.is_some());
        assert_eq!(c.kept.load(Relaxed), HEAP_HANDHELD);
        drop(p);
        slabs.now = None;
        assert_eq!(c.kept.load(Relaxed), 0);
    }
}
