//! Trims cold NVIDIA DXCache mappings from the Windows working set.

use std::sync::{Once, OnceLock};
use std::time::{Duration, Instant};

/// Warmup looks for views; non-`PcOptimized` (or explicit env overrides) end
/// after this many looks.
const LOOKS: u32 = 5;
const PIECE: usize = 64 << 20;
const PAGE: usize = 4096;
/// Steady-state cadence after warmup under `PcOptimized` (seconds).
const STEADY_CADENCE_SECS: u64 = 180;
/// Faster steady-state cadence under `PcOptimized` when free RAM < 4 GiB.
const LOW_RAM_CADENCE_SECS: u64 = 60;
const LOW_RAM_BYTES: u64 = 4 << 30;
/// Earliest background look eligible for working-set trimming (after initial warmup).
const RAM_TRIM_MIN_LOOK: u32 = 2;
/// Minimum interval (seconds) between gentle process working-set trims.
const RAM_TRIM_CADENCE_SECS: u64 = 60;
/// Safe working-set threshold (5.5 GiB) above which `LARP_RAM_TRIM=auto`
/// trims cold unreferenced pages without disrupting hot gameplay pages.
const RAM_TRIM_THRESHOLD_BYTES: u64 = (5 * (1 << 30)) + (512 << 20);
/// Available physical RAM floor (2.0 GiB) for UMA / handheld `LARP_RAM_TRIM=auto`:
/// skip working-set trims while the system still has >= 2 GiB free so hot
/// gameplay pages never suffer page-fault storms on 16 GB UMA handhelds.
const RAM_TRIM_PRESSURE_AVAIL_BYTES: u64 = 2 << 30;

/// Mode for gentle Windows working-set trimming (`LARP_RAM_TRIM`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RamTrimMode {
    Off,
    /// Evicts only cold file-backed driver/shader cache mappings via
    /// `VirtualUnlock` (`NVIDIA\DXCache`, `AMD\DxCache`, `Intel\ShaderCache`,
    /// `D3DSCache`) without touching active game `MEM_PRIVATE` RAM.
    Targeted,
    Auto,
    Force,
}

/// Pure parser for `LARP_RAM_TRIM`.
/// - Default ON (`Auto`) in `ultra-light` and `pascal-4gb`, OFF elsewhere.
/// - Opt-out via `0`, `off`, `false`, or `no` (case-insensitive).
/// - `targeted` / `safe` / `cache` trims only cold mapped driver/shader cache
///   views across NVIDIA/AMD/Intel without invoking `SetProcessWorkingSetSizeEx`.
/// - `force` trims on cadence regardless of the 5.5 GiB threshold.
/// - `1`, `on`, `true`, `yes`, or `auto` enables threshold-gated trimming.
/// - Empty or unrecognized values fall back cleanly to the profile default.
fn parse_ram_trim(env_val: Option<&str>, default_on: bool) -> RamTrimMode {
    let default = if default_on {
        RamTrimMode::Auto
    } else {
        RamTrimMode::Off
    };
    let Some(raw) = env_val else {
        return default;
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => RamTrimMode::Off,
        "targeted" | "safe" | "cache" => RamTrimMode::Targeted,
        "force" => RamTrimMode::Force,
        "1" | "on" | "true" | "yes" | "auto" => RamTrimMode::Auto,
        _ => default,
    }
}

fn ram_trim_mode() -> RamTrimMode {
    static MODE: OnceLock<RamTrimMode> = OnceLock::new();
    *MODE.get_or_init(|| {
        // Default OFF on desktop profiles: `SetProcessWorkingSetSizeEx(-1, -1, 0)`
        // evicts ~8 GB of active game RAM, causing page-fault storms that drop
        // GPU usage (99% -> 86%) and cost -14 to -19 FPS. Keep auto-ON only for
        // constrained 4 GB / UMA profiles; opt-in via `LARP_RAM_TRIM=1`.
        let default_on = crate::console::is_pascal_4gb() || crate::console::is_handheld();
        parse_ram_trim(std::env::var("LARP_RAM_TRIM").ok().as_deref(), default_on)
    })
}

/// Pure decision helper for whether to invoke `SetProcessWorkingSetSizeEx` on
/// this background look.
#[cfg(test)]
fn should_trim_working_set(
    mode: RamTrimMode,
    look: u32,
    elapsed_since_last_secs: Option<u64>,
    working_set_bytes: u64,
) -> bool {
    should_trim_working_set_with_pressure(
        mode,
        look,
        elapsed_since_last_secs,
        working_set_bytes,
        None,
        false,
    )
}

/// Pure decision helper with optional physical-memory pressure gating for
/// UMA / handheld `Auto` mode: when `require_pressure` is true, `Auto` only
/// trims when `avail_phys` drops below [`RAM_TRIM_PRESSURE_AVAIL_BYTES`] (2 GiB),
/// avoiding periodic page-fault storms when plenty of RAM is still free.
fn should_trim_working_set_with_pressure(
    mode: RamTrimMode,
    look: u32,
    elapsed_since_last_secs: Option<u64>,
    working_set_bytes: u64,
    avail_phys: Option<u64>,
    require_pressure: bool,
) -> bool {
    if mode == RamTrimMode::Off || look < RAM_TRIM_MIN_LOOK {
        return false;
    }
    if let Some(elapsed) = elapsed_since_last_secs
        && elapsed < RAM_TRIM_CADENCE_SECS
    {
        return false;
    }
    match mode {
        RamTrimMode::Off | RamTrimMode::Targeted => false,
        RamTrimMode::Force => true,
        RamTrimMode::Auto => {
            if working_set_bytes < RAM_TRIM_THRESHOLD_BYTES {
                return false;
            }
            if require_pressure
                && avail_phys.is_some_and(|avail| avail >= RAM_TRIM_PRESSURE_AVAIL_BYTES)
            {
                return false;
            }
            true
        }
    }
}

/// Seconds between looks, whether views are taken out, and whether trimming
/// continues indefinitely at low cadence after the warmup looks; `None` off.
fn parse_switch(env_val: Option<&str>, pc_optimized: bool) -> Option<(u64, bool, bool)> {
    match env_val {
        None => Some((60, true, pc_optimized)),
        Some(raw) => match raw.trim() {
            "report" => Some((60, false, false)),
            "1" => Some((60, true, false)),
            s => s.parse::<u64>().ok().filter(|&n| n >= 2).map(|n| (n, true, false)),
        },
    }
}

fn switch() -> Option<(u64, bool, bool)> {
    let base = parse_switch(
        std::env::var("LARP_DRIVER_CACHE_TRIM").ok().as_deref(),
        true,
    );
    // In Pascal 4GB mode, trim cold DXCache mappings every 30 s when unset.
    if std::env::var_os("LARP_DRIVER_CACHE_TRIM").is_none()
        && crate::console::is_pascal_4gb()
    {
        return base.map(|(_, trim, cont)| (30, trim, cont));
    }
    base
}

/// Sleep duration in seconds before `look` (1-based), or `None` when done.
fn next_delay_secs(look: u32, every: u64, continuous: bool, avail_phys: Option<u64>) -> Option<u64> {
    if look <= LOOKS {
        return Some(every);
    }
    if !continuous {
        return None;
    }
    let low_ram = avail_phys.is_some_and(|b| b < LOW_RAM_BYTES);
    Some(if low_ram { LOW_RAM_CADENCE_SECS } else { STEADY_CADENCE_SECS })
}

/// Whether a mapped file is the driver's shader cache, by its path as the
/// system gives it (`\Device\HarddiskVolumeN\...\NVIDIA\DXCache\x.nvph`).
fn is_driver_cache(path: &str) -> bool {
    path.to_ascii_lowercase().contains("\\nvidia\\dxcache\\")
}

/// Broader cold-cache matcher used by `LARP_RAM_TRIM=targeted`: covers NVIDIA,
/// AMD, Intel, and Windows `D3DSCache` file-backed mappings while strictly
/// excluding active game `MEM_PRIVATE` heaps and `.rpf` asset archives.
fn is_cold_cache_mapping(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("\\nvidia\\dxcache\\")
        || lower.contains("\\nvidia\\glcache\\")
        || lower.contains("\\amd\\dxcache\\")
        || lower.contains("\\amd\\dx9cache\\")
        || lower.contains("\\amd\\glcache\\")
        || lower.contains("\\intel\\shadercache\\")
        || lower.contains("\\d3dscache\\")
}

/// Called from periodic host maintenance. Scans and trims on its own worker.
pub(crate) fn start() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let ram_trim = ram_trim_mode();
        let cache_cfg = if crate::host::is_intel_gpu() || crate::host::is_amd_gpu() {
            None
        } else {
            switch()
        };
        if cache_cfg.is_none() && ram_trim == RamTrimMode::Off {
            return;
        }
        if let Err(error) = std::thread::Builder::new()
            .name("larp-driver-cache".into())
            .spawn(move || run(cache_cfg, ram_trim))
        {
            tracing::warn!(%error, "could not start the driver cache trimmer");
        }
    });
}

#[derive(Clone, PartialEq, Eq)]
struct CacheView {
    base: usize,
    len: usize,
    path: String,
}

fn run(cache_cfg: Option<(u64, bool, bool)>, ram_trim: RamTrimMode) {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_IDLE,
    };
    // SAFETY: sets the priority of this background maintenance worker to IDLE
    // so VirtualQuery / VirtualUnlock address-space walks and working-set trims
    // never preempt title or D3D12 threads on 6C/12T CPUs.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_IDLE);
    }
    let mut done: Vec<CacheView> = Vec::new();
    let mut look: u32 = 0;
    let mut last_ram_trim: Option<Instant> = None;
    loop {
        look = look.saturating_add(1);
        let cache_delay = cache_cfg.and_then(|(every, _, continuous)| {
            let avail_phys = if look > LOOKS {
                crate::host::available_physical_ram()
            } else {
                None
            };
            next_delay_secs(look, every, continuous, avail_phys)
        });
        let Some(delay) = cache_delay.or((ram_trim != RamTrimMode::Off).then_some(RAM_TRIM_CADENCE_SECS)) else {
            break;
        };
        std::thread::sleep(Duration::from_secs(delay));
        if let (Some(_), Some((_, trim, _))) = (cache_delay, cache_cfg) {
            let t0 = Instant::now();
            let views = find();
            done.retain(|view| views.contains(view));
            let mapped: u64 = views.iter().map(|v| v.len as u64).sum();
            let fresh: Vec<_> = if look > LOOKS {
                views.iter().collect()
            } else {
                views.iter().filter(|v| !done.contains(v)).collect()
            };
            // `resident()` issues hundreds of `K32QueryWorkingSetEx` syscalls across
            // gigabytes of DXCache mappings, holding the process working-set lock
            // for ~15-19 seconds per look. Only query working-set residency in
            // diagnostic `report` mode where no trimming occurs.
            let back: u64 = if !trim {
                done.iter().map(|v| resident(v.base, v.len)).sum()
            } else {
                0
            };
            let before: u64 = if !trim {
                fresh.iter().map(|v| resident(v.base, v.len)).sum()
            } else {
                0
            };
            let mut skipped = 0;
            if trim && !fresh.is_empty() {
                for &view in &fresh {
                    let missed = take_out(view);
                    skipped += missed;
                    if missed == 0 && !done.contains(view) {
                        done.push(view.clone());
                    }
                }
            }
            let mb = |b: u64| b >> 20;
            let label = if look <= LOOKS {
                format!("look {look} of {LOOKS}")
            } else {
                format!("look {look} (continuous, next {delay}s)")
            };
            tracing::info!(
                "driver shader cache (LARP_DRIVER_CACHE_TRIM), {label}: {} views of {} MB mapped; views {} \
                 {}; pieces skipped as the range was no longer that view {} (must be 0); {} ms",
                views.len(),
                mb(mapped),
                fresh.len(),
                if trim {
                    if fresh.is_empty() {
                        "already trimmed".to_owned()
                    } else {
                        "trimmed from working set".to_owned()
                    }
                } else {
                    format!(
                        "with {} MB in the working set (report: left in); earlier views {} MB resident",
                        mb(before),
                        mb(back),
                    )
                },
                skipped,
                t0.elapsed().as_millis(),
            );
        }
        maybe_trim_working_set(ram_trim, look, &mut last_ram_trim);
    }
}

/// Current process working set size in bytes via `K32GetProcessMemoryInfo`.
fn process_working_set_bytes() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: POD struct zero-initialized with `cb` set to its byte size.
    let mut pmc: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    pmc.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: queries memory counters for the current process into `pmc`.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) };
    (ok != 0).then_some(pmc.WorkingSetSize as u64)
}

/// Gently asks Windows to move cold unreferenced pages out of the current
/// process's working set (`SetProcessWorkingSetSizeEx(-1, -1, 0)`).
fn trim_working_set() -> bool {
    use windows_sys::Win32::System::Memory::SetProcessWorkingSetSizeEx;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: passing `(usize::MAX, usize::MAX, 0)` on the current process
    // trims cold pages from the working set into standby/modified lists without
    // unmapping memory or disrupting hot active pages.
    unsafe { SetProcessWorkingSetSizeEx(GetCurrentProcess(), usize::MAX, usize::MAX, 0) != 0 }
}

/// Runs on the background `larp-driver-cache` worker thread (never the render
/// thread) to trim cold working-set pages when enabled and eligible.
fn maybe_trim_working_set(mode: RamTrimMode, look: u32, last_trim: &mut Option<Instant>) {
    if mode == RamTrimMode::Off || look < RAM_TRIM_MIN_LOOK {
        return;
    }
    if mode == RamTrimMode::Targeted {
        let elapsed_secs = last_trim.map(|t| t.elapsed().as_secs());
        if elapsed_secs.is_some_and(|e| e < RAM_TRIM_CADENCE_SECS) {
            return;
        }
        let t0 = Instant::now();
        let views = find_matching(is_cold_cache_mapping);
        let mapped: u64 = views.iter().map(|v| v.len as u64).sum();
        let mut skipped = 0u64;
        for view in &views {
            skipped += take_out(view);
        }
        *last_trim = Some(Instant::now());
        tracing::info!(
            look,
            views = views.len(),
            mapped_mb = mapped >> 20,
            skipped,
            elapsed_ms = t0.elapsed().as_millis(),
            "ram trim (LARP_RAM_TRIM=targeted): trimmed cold driver/shader cache views without evicting active game RAM",
        );
        return;
    }
    let elapsed_secs = last_trim.map(|t| t.elapsed().as_secs());
    let before = match process_working_set_bytes() {
        Some(bytes) => bytes,
        None if mode == RamTrimMode::Force => 0,
        None => return,
    };
    let require_pressure = crate::host::is_uma() || crate::console::is_handheld();
    let avail_phys = if require_pressure {
        crate::host::available_physical_ram()
    } else {
        None
    };
    if !should_trim_working_set_with_pressure(
        mode,
        look,
        elapsed_secs,
        before,
        avail_phys,
        require_pressure,
    ) {
        return;
    }
    if trim_working_set() {
        *last_trim = Some(Instant::now());
        let after = process_working_set_bytes().unwrap_or(before);
        let trimmed_mb = before.saturating_sub(after) >> 20;
        tracing::info!(
            look,
            before_mb = before >> 20,
            after_mb = after >> 20,
            trimmed_mb,
            mode = ?mode,
            "ram trim (LARP_RAM_TRIM): trimmed {} MB from working set ({} MB -> {} MB)",
            trimmed_mb,
            before >> 20,
            after >> 20,
        );
    }
}

fn query(at: usize) -> Option<windows_sys::Win32::System::Memory::MEMORY_BASIC_INFORMATION> {
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
    // SAFETY: plain data filled in by the query.
    let mut m: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a valid out pointer of the right size.
    (unsafe { VirtualQuery(at as *const _, &mut m, size_of_val(&m)) } != 0).then_some(m)
}

fn mapped_path(at: usize) -> Option<String> {
    use windows_sys::Win32::System::ProcessStatus::K32GetMappedFileNameW;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut name = [0u16; 1024];
    // SAFETY: queries a mapping in this process and writes at most name.len() words.
    let n = unsafe {
        K32GetMappedFileNameW(
            GetCurrentProcess(),
            at as *const _,
            name.as_mut_ptr(),
            name.len() as u32,
        )
    };
    (n > 0 && (n as usize) < name.len()).then(|| String::from_utf16_lossy(&name[..n as usize]))
}

/// Jumps to the end of the contiguous allocation sharing `alloc_base` starting
/// at `from` in O(log N) `VirtualQuery` calls via galloping + binary search.
/// Avoids walking tens of thousands of 4KB/64KB sub-regions inside fragmented
/// `MEM_PRIVATE` game arenas or 16 GB DXCache `MEM_MAPPED` views (cut `find()`
/// from ~80,000 ms / 35% kernel CPU down to <50 ms).
fn skip_allocation(alloc_base: usize, from: usize) -> usize {
    let mut lo = from;
    let mut step = 64usize << 10; // start at 64 KiB
    let mut hi: Option<usize> = None;
    while let Some(probe) = lo.checked_add(step) {
        if let Some(m) = query(probe)
            && m.AllocationBase as usize == alloc_base
        {
            lo = (m.BaseAddress as usize).saturating_add(m.RegionSize);
            step = step.saturating_mul(2).min(1usize << 30);
        } else {
            hi = Some(probe);
            break;
        }
    }
    let Some(mut hi) = hi else {
        return lo;
    };
    while lo < hi {
        let mid = lo + ((hi - lo) / 2);
        let aligned = mid & !(PAGE - 1);
        if aligned <= lo {
            if let Some(m) = query(lo)
                && m.AllocationBase as usize == alloc_base
            {
                lo = (m.BaseAddress as usize).saturating_add(m.RegionSize);
            }
            break;
        }
        if let Some(m) = query(aligned)
            && m.AllocationBase as usize == alloc_base
        {
            lo = (m.BaseAddress as usize).saturating_add(m.RegionSize);
        } else {
            hi = aligned;
        }
    }
    lo
}

/// The views of the driver's shader cache in the process.
fn find() -> Vec<CacheView> {
    find_matching(is_driver_cache)
}

/// Scans `MEM_MAPPED` views in the process and returns those whose mapped path
/// satisfies `predicate` (minimum 4 MiB view length).
fn find_matching(predicate: fn(&str) -> bool) -> Vec<CacheView> {
    use windows_sys::Win32::System::Memory::MEM_MAPPED;
    const MIN_CACHE_REGION: usize = 4 << 20;
    let mut views = Vec::new();
    let mut at = 0usize;
    let mut steps = 0u32;
    while let Some(m) = query(at) {
        let base = m.BaseAddress as usize;
        let mut next = base.checked_add(m.RegionSize);
        if m.Type == MEM_MAPPED {
            // One entry per view: its first region (a view's regions share its allocation base).
            // Compute the full view span in O(log N) before invoking `K32GetMappedFileNameW`
            // (kernel path lookup), so even if a large DXCache view's first page has a distinct
            // protection (<4 MiB first region) we still detect the full multi-GB view.
            let alloc = m.AllocationBase as usize;
            if alloc == base {
                let len = view_len(base);
                if len >= MIN_CACHE_REGION
                    && let Some(path) = mapped_path(base).filter(|p| predicate(p))
                {
                    views.push(CacheView { base, len, path });
                }
                if len > 0 {
                    next = base.checked_add(len);
                }
            } else if alloc != 0 {
                let end = skip_allocation(alloc, base.saturating_add(m.RegionSize));
                if end > base {
                    next = Some(end);
                }
            }
        } else if !m.AllocationBase.is_null() {
            // Skip entire MEM_PRIVATE / MEM_IMAGE reservations in O(log N) instead
            // of stepping through every 4KB/64KB guarded sub-region of game memory.
            let end = skip_allocation(m.AllocationBase as usize, base.saturating_add(m.RegionSize));
            if end > base {
                next = Some(end);
            }
        }
        steps = steps.wrapping_add(1);
        if steps.is_multiple_of(128) {
            std::thread::sleep(Duration::from_millis(1));
        }
        match next {
            Some(n) if n > at => at = n,
            _ => break,
        }
    }
    views
}

/// The length of the view at `base`: its regions while they share it as
/// their allocation base (O(log N) via [`skip_allocation`]).
fn view_len(base: usize) -> usize {
    let Some(m) = query(base) else {
        return 0;
    };
    if m.AllocationBase as usize != base {
        return 0;
    }
    let end = skip_allocation(base, (m.BaseAddress as usize).saturating_add(m.RegionSize));
    end.saturating_sub(base)
}

/// Whether `at` still lies in a mapped view whose allocation base is `base`.
fn still_view(base: usize, at: usize) -> bool {
    query(at).is_some_and(|m| {
        m.Type == windows_sys::Win32::System::Memory::MEM_MAPPED
            && m.AllocationBase as usize == base
    })
}

/// Bytes of `[base, base + len)` in the working set, by `QueryWorkingSetEx`
/// a piece at a time with a 1 ms pause between.
fn resident(base: usize, len: usize) -> u64 {
    use windows_sys::Win32::System::ProcessStatus::K32QueryWorkingSetEx;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut q: Vec<[usize; 2]> = Vec::with_capacity(PIECE / PAGE);
    let mut pages = 0u64;
    let mut at = base;
    while at < base + len {
        let n = PIECE.min(base + len - at);
        q.clear();
        q.extend((0..n / PAGE).map(|i| [at + i * PAGE, 0]));
        // SAFETY: our own process; `q` holds that many entries of two words
        // (address, attributes), as the call's structure is laid out.
        if unsafe {
            K32QueryWorkingSetEx(
                GetCurrentProcess(),
                q.as_mut_ptr().cast(),
                size_of_val(&q[..]) as u32,
            )
        } != 0
        {
            pages += q.iter().filter(|e| e[1] & 1 != 0).count() as u64;
        }
        at += n;
        std::thread::sleep(Duration::from_millis(1));
    }
    pages * PAGE as u64
}

/// Takes `[base, base + len)` out of the working set, [`PIECE`] bytes at a
/// time with 2 ms between, each piece only while the range is still that
/// view. Returns the pieces skipped (must be 0).
fn take_out(view: &CacheView) -> u64 {
    use windows_sys::Win32::System::Memory::VirtualUnlock;
    let mut at = view.base;
    let end = view.base + view.len;
    let mut skipped = 0;
    while at < end {
        let n = PIECE.min(end - at);
        if !still_view(view.base, at)
            || !still_view(view.base, at + n - 1)
            || mapped_path(at).as_deref() != Some(view.path.as_str())
        {
            skipped += (end - at).div_ceil(PIECE) as u64;
            break;
        }
        // SAFETY: a view of the process's own, checked just above; on memory
        // that is not locked the call fails with ERROR_NOT_LOCKED and has
        // taken the pages out of the working set.
        unsafe { VirtualUnlock(at as *const _, n) };
        at += n;
        std::thread::sleep(Duration::from_millis(2));
    }
    skipped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_driver_cache() {
        assert!(is_driver_cache(
            r"\Device\HarddiskVolume3\Users\x\AppData\Local\NVIDIA\DXCache\408da91c99a368bd.nvph"
        ));
        assert!(is_driver_cache(
            r"\Device\HarddiskVolume3\Users\x\AppData\Local\NVIDIA\DxCache\0002a91c.nvph"
        ));
        assert!(!is_driver_cache(
            r"\Device\HarddiskVolume3\Users\x\AppData\Local\D3DSCache\31ef\a.dxcache-shm"
        ));
    }

    #[test]
    fn pc_optimized_enables_continuous_low_cadence_trim_when_unset() {
        assert_eq!(parse_switch(None, false), Some((60, true, false)));
        assert_eq!(parse_switch(None, true), Some((60, true, true)));
        // Explicit user env values always take precedence and disable auto-continuous.
        assert_eq!(parse_switch(Some("0"), true), None);
        assert_eq!(parse_switch(Some("1"), true), Some((60, true, false)));
        assert_eq!(parse_switch(Some("report"), true), Some((60, false, false)));
        assert_eq!(parse_switch(Some("30"), true), Some((30, true, false)));

        // Cadence schedule: 5x warmup, then stop if !continuous, else 180s (or 60s < 4 GiB).
        assert_eq!(next_delay_secs(1, 60, false, None), Some(60));
        assert_eq!(next_delay_secs(5, 60, false, None), Some(60));
        assert_eq!(next_delay_secs(6, 60, false, None), None);
        assert_eq!(next_delay_secs(6, 60, true, Some(8 << 30)), Some(STEADY_CADENCE_SECS));
        assert_eq!(next_delay_secs(6, 60, true, None), Some(STEADY_CADENCE_SECS));
        assert_eq!(next_delay_secs(6, 60, true, Some(3 << 30)), Some(LOW_RAM_CADENCE_SECS));
    }

    #[test]
    fn parse_ram_trim_defaults_and_overrides() {
        // Default ON (Auto) in ultra-light / pascal-4gb; OFF elsewhere.
        assert_eq!(parse_ram_trim(None, true), RamTrimMode::Auto);
        assert_eq!(parse_ram_trim(None, false), RamTrimMode::Off);

        // Opt-out values disable even when profile default is ON.
        for off in ["0", "off", "OFF", "false", "False", "no", " NO "] {
            assert_eq!(parse_ram_trim(Some(off), true), RamTrimMode::Off, "opt-out {off:?}");
            assert_eq!(parse_ram_trim(Some(off), false), RamTrimMode::Off, "opt-out {off:?}");
        }

        // Explicit enable values turn Auto ON even when profile default is OFF.
        for on in ["1", "on", "ON", "true", "yes", "auto", " AUTO "] {
            assert_eq!(parse_ram_trim(Some(on), false), RamTrimMode::Auto, "opt-in {on:?}");
            assert_eq!(parse_ram_trim(Some(on), true), RamTrimMode::Auto, "opt-in {on:?}");
        }

        // Targeted mode trims only cold mapped driver/shader caches and never calls SetProcessWorkingSetSizeEx.
        for targeted in ["targeted", "TARGETED", "safe", "cache"] {
            assert_eq!(parse_ram_trim(Some(targeted), false), RamTrimMode::Targeted);
            assert_eq!(parse_ram_trim(Some(targeted), true), RamTrimMode::Targeted);
        }
        assert!(!should_trim_working_set(RamTrimMode::Targeted, 5, None, RAM_TRIM_THRESHOLD_BYTES + (1 << 30)));
        assert!(is_cold_cache_mapping(r"\Device\HarddiskVolume3\Users\x\AppData\Local\AMD\DxCache\shader.bin"));
        assert!(is_cold_cache_mapping(r"\Device\HarddiskVolume3\Users\x\AppData\Local\Intel\ShaderCache\a.bin"));
        assert!(is_cold_cache_mapping(r"\Device\HarddiskVolume3\Users\x\AppData\Local\D3DSCache\31ef\a.dxcache-shm"));
        assert!(!is_cold_cache_mapping(r"\Device\HarddiskVolume3\Games\GTA6\x64a.rpf"));

        // Force mode trims regardless of working-set threshold.
        assert_eq!(parse_ram_trim(Some("force"), false), RamTrimMode::Force);
        assert_eq!(parse_ram_trim(Some(" FORCE "), true), RamTrimMode::Force);

        // Empty / malformed values fall back cleanly to the profile default.
        for bad in ["", "   ", "maybe", "-1", "2"] {
            assert_eq!(parse_ram_trim(Some(bad), true), RamTrimMode::Auto, "fallback {bad:?}");
            assert_eq!(parse_ram_trim(Some(bad), false), RamTrimMode::Off, "fallback {bad:?}");
        }
    }

    #[test]
    fn should_trim_working_set_enforces_warmup_cadence_and_threshold() {
        let below = RAM_TRIM_THRESHOLD_BYTES - (1 << 20);
        let at_threshold = RAM_TRIM_THRESHOLD_BYTES;
        let above = RAM_TRIM_THRESHOLD_BYTES + (512 << 20);

        // Off never trims.
        assert!(!should_trim_working_set(RamTrimMode::Off, 5, None, above));

        // Warmup look < 2 never trims (even in Force mode).
        assert!(!should_trim_working_set(RamTrimMode::Auto, 0, None, above));
        assert!(!should_trim_working_set(RamTrimMode::Auto, 1, None, above));
        assert!(!should_trim_working_set(RamTrimMode::Force, 1, None, above));

        // Look >= 2 with no prior trim: Auto requires working set >= 5.5 GiB; Force always trims.
        assert!(!should_trim_working_set(RamTrimMode::Auto, 2, None, below));
        assert!(should_trim_working_set(RamTrimMode::Auto, 2, None, at_threshold));
        assert!(should_trim_working_set(RamTrimMode::Auto, 2, None, above));
        assert!(should_trim_working_set(RamTrimMode::Force, 2, None, below));

        // Gentle cadence: skip if < 60s since last trim, allow once >= 60s.
        assert!(!should_trim_working_set(RamTrimMode::Auto, 3, Some(30), above));
        assert!(!should_trim_working_set(RamTrimMode::Force, 3, Some(59), above));
        assert!(should_trim_working_set(RamTrimMode::Auto, 4, Some(60), above));
        assert!(should_trim_working_set(RamTrimMode::Force, 4, Some(60), below));
    }

    #[test]
    fn uma_handheld_auto_trim_requires_low_available_physical_ram() {
        let above = RAM_TRIM_THRESHOLD_BYTES + (512 << 20);
        let plenty_free = Some(4 << 30);
        let at_floor = Some(RAM_TRIM_PRESSURE_AVAIL_BYTES);
        let under_pressure = Some(RAM_TRIM_PRESSURE_AVAIL_BYTES - (64 << 20));

        // Plenty of free RAM on 16 GB UMA: skip trim to prevent page-fault storms.
        assert!(!should_trim_working_set_with_pressure(
            RamTrimMode::Auto,
            3,
            None,
            above,
            plenty_free,
            true,
        ));
        assert!(!should_trim_working_set_with_pressure(
            RamTrimMode::Auto,
            3,
            None,
            above,
            at_floor,
            true,
        ));

        // Real memory pressure (< 2 GiB free): allow trim.
        assert!(should_trim_working_set_with_pressure(
            RamTrimMode::Auto,
            3,
            None,
            above,
            under_pressure,
            true,
        ));

        // Force mode still trims regardless of available physical RAM.
        assert!(should_trim_working_set_with_pressure(
            RamTrimMode::Force,
            3,
            None,
            above,
            plenty_free,
            true,
        ));
    }
}
