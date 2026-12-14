//! Explicit DX12 residency priority management (`LARP_RESIDENCY_PRIORITY`).
//!
//! Tells WDDM / the D3D12 graphics kernel which GPU allocations must stay
//! resident in local VRAM (`CriticalRenderTarget` -> `HIGH`), which are
//! standard active geometry (`ActiveGeometry` -> `NORMAL`), and which cold
//! streaming textures or copy/staging buffers should be evicted first under
//! memory pressure (`ColdStreamingOrCopy` -> `LOW`).
//!
//! Configuration (`LARP_RESIDENCY_PRIORITY`):
//! - Unset / `"auto"`:
//!   - Default ON under `Console::UltraLight` and `Console::Pascal4Gb`.
//!   - Default OFF on other profiles.
//! - `"0"` / `"off"` / `"false"` / `"no"`: disabled.
//! - `"1"` / `"on"` / `"true"` / `"yes"`: enabled on any profile.
//! - Empty, negative, or malformed values safely fall back to the profile
//!   default.
//!
//! Safety:
//! - `ID3D12Device1` is queried once and cached via `OnceLock`.
//! - If `ID3D12Device1` is unsupported or any `SetResidencyPriority` call
//!   returns an error, the helper gracefully no-ops (never panics or removes
//!   the device).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) use crate::async_residency::settle;

use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESIDENCY_PRIORITY, D3D12_RESIDENCY_PRIORITY_HIGH, D3D12_RESIDENCY_PRIORITY_LOW,
    D3D12_RESIDENCY_PRIORITY_NORMAL, D3D12_RESOURCE_DESC, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
    D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, ID3D12Device, ID3D12Device1, ID3D12Heap,
    ID3D12Pageable, ID3D12Resource,
};
use windows::core::Interface;

#[cfg(test)]
use crate::hostmem::Pool;

/// Environment variable controlling explicit DX12 residency priority hints.
pub const ENV_VAR: &str = "LARP_RESIDENCY_PRIORITY";

/// Semantic residency tier mapped onto DX12 `D3D12_RESIDENCY_PRIORITY`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResidencyClass {
    /// Render targets and depth-stencil surfaces that must stay resident in
    /// local VRAM (`D3D12_RESIDENCY_PRIORITY_HIGH`).
    CriticalRenderTarget,
    /// Active geometry and standard GPU buffers (`D3D12_RESIDENCY_PRIORITY_NORMAL`).
    ActiveGeometry,
    /// Cold streamed textures, copy/staging buffers, or pressure-demoted
    /// resources (`D3D12_RESIDENCY_PRIORITY_LOW`).
    ColdStreamingOrCopy,
}

impl ResidencyClass {
    /// Maps this class to its DX12 `D3D12_RESIDENCY_PRIORITY` constant.
    #[inline]
    pub const fn d3d12_priority(self) -> D3D12_RESIDENCY_PRIORITY {
        match self {
            Self::CriticalRenderTarget => D3D12_RESIDENCY_PRIORITY_HIGH,
            Self::ActiveGeometry => D3D12_RESIDENCY_PRIORITY_NORMAL,
            Self::ColdStreamingOrCopy => D3D12_RESIDENCY_PRIORITY_LOW,
        }
    }

    /// Raw `u32` representation of the DX12 residency priority constant, for
    /// passing across the `d3d12ma` FFI boundary.
    #[inline]
    pub const fn raw_priority(self) -> u32 {
        self.d3d12_priority().0 as u32
    }
}

/// Snapshot of residency priority assignments recorded during this run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResidencyStats {
    pub high: u64,
    pub normal: u64,
    pub low: u64,
    pub failed: u64,
}

impl ResidencyStats {
    /// Total successful priority assignments across all classes.
    #[inline]
    pub const fn total_assigned(self) -> u64 {
        self.high + self.normal + self.low
    }
}

static ASSIGNED_HIGH: AtomicU64 = AtomicU64::new(0);
static ASSIGNED_NORMAL: AtomicU64 = AtomicU64::new(0);
static ASSIGNED_LOW: AtomicU64 = AtomicU64::new(0);
static ASSIGNED_FAILED: AtomicU64 = AtomicU64::new(0);

/// Pure parser resolving `LARP_RESIDENCY_PRIORITY` from an optional env string
/// and active console profile flags.
///
/// Default ON under `ultra-light` and `pascal-4gb`; opt-out via
/// `0|off|false|no`, opt-in via `1|on|true|yes`. Empty, negative, or malformed
/// strings fall back cleanly to the profile default.
pub fn parse_enabled(raw: Option<&str>, is_ultra_light: bool, is_pascal_4gb: bool) -> bool {
    let default_on = is_ultra_light || is_pascal_4gb;
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return default_on;
    };
    match s.to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => false,
        "1" | "on" | "true" | "yes" => true,
        "auto" => default_on,
        _ => default_on,
    }
}

/// Returns whether explicit DX12 residency priority hints are active for this
/// run (cached once via `OnceLock`).
pub fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        let raw = std::env::var(ENV_VAR).ok();
        let on = parse_enabled(
            raw.as_deref(),
            false, // Desktop Low stays on PcOptimized's default residency path (opt-in via LARP_RESIDENCY_PRIORITY=1)
            crate::console::is_pascal_4gb(),
        );
        if on {
            tracing::info!("residency priority: explicit DX12 SetResidencyPriority active");
        }
        on
    })
}

/// Pure classifier for `texheap` allocations: render/depth targets get `HIGH`,
/// while streamed non-RT textures get `LOW` (demoted so WDDM evicts cold
/// streamed mips before render targets or active geometry).
#[inline]
pub const fn classify_texheap_resource(is_rt_or_ds: bool, _under_pressure: bool) -> ResidencyClass {
    if is_rt_or_ds {
        ResidencyClass::CriticalRenderTarget
    } else {
        ResidencyClass::ColdStreamingOrCopy
    }
}

/// Pure classifier for a raw `D3D12_RESOURCE_DESC`.
#[inline]
pub fn classify_resource_desc(desc: &D3D12_RESOURCE_DESC, under_pressure: bool) -> ResidencyClass {
    let rt_ds_mask = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
    let is_rt_or_ds = (desc.Flags & rt_ds_mask).0 != 0;
    classify_texheap_resource(is_rt_or_ds, under_pressure)
}

/// Pure classifier mapping a `hostmem::Pool` and pressure state onto a
/// [`ResidencyClass`].
#[cfg(test)]
#[inline]
pub(crate) const fn classify_pool(pool: Pool, _under_pressure: bool) -> ResidencyClass {
    match pool {
        Pool::Textures
        | Pool::RayTracing
        | Pool::FrameGen
        | Pool::Sharpen
        | Pool::RayReconstruction
        | Pool::AliasPool => ResidencyClass::CriticalRenderTarget,
        Pool::Geometry | Pool::FedHeap => ResidencyClass::ActiveGeometry,
        Pool::Streamed
        | Pool::Copies
        | Pool::Bind
        | Pool::Upload
        | Pool::ReadBack
        | Pool::Diagnostics => ResidencyClass::ColdStreamingOrCopy,
    }
}

/// Records a residency priority assignment in the relaxed telemetry counters.
pub fn record_assignment(class: ResidencyClass, succeeded: bool) {
    if !succeeded {
        ASSIGNED_FAILED.fetch_add(1, Ordering::Relaxed);
        return;
    }
    match class {
        ResidencyClass::CriticalRenderTarget => {
            ASSIGNED_HIGH.fetch_add(1, Ordering::Relaxed);
        }
        ResidencyClass::ActiveGeometry => {
            ASSIGNED_NORMAL.fetch_add(1, Ordering::Relaxed);
        }
        ResidencyClass::ColdStreamingOrCopy => {
            ASSIGNED_LOW.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Returns the cumulative residency priority telemetry snapshot.
pub fn stats() -> ResidencyStats {
    ResidencyStats {
        high: ASSIGNED_HIGH.load(Ordering::Relaxed),
        normal: ASSIGNED_NORMAL.load(Ordering::Relaxed),
        low: ASSIGNED_LOW.load(Ordering::Relaxed),
        failed: ASSIGNED_FAILED.load(Ordering::Relaxed),
    }
}

/// Total successful residency priority assignments recorded.
#[inline]
pub fn total_assigned() -> u64 {
    stats().total_assigned()
}

/// Queries `ID3D12Device1` once and caches the result. Returns `None` if the
/// host D3D12 runtime does not expose `ID3D12Device1`.
fn device1(device: &ID3D12Device) -> Option<&'static ID3D12Device1> {
    static DEVICE1: OnceLock<Option<ID3D12Device1>> = OnceLock::new();
    DEVICE1
        .get_or_init(|| match device.cast::<ID3D12Device1>() {
            Ok(dev1) => Some(dev1),
            Err(e) => {
                tracing::debug!(error = %e, "residency priority: ID3D12Device1 unavailable; no-op");
                None
            }
        })
        .as_ref()
}

/// Crash-safe `ID3D12Device1::SetResidencyPriority` wrapper for any
/// `ID3D12Pageable` (heap, committed resource, descriptor heap, etc.).
///
/// Returns `true` if the priority was applied, or `false` if disabled,
/// unsupported, or if D3D12 returned an error. Never panics.
pub fn set_pageable_priority(
    device: &ID3D12Device,
    pageable: &ID3D12Pageable,
    class: ResidencyClass,
) -> bool {
    if !enabled() {
        return false;
    }
    let Some(dev1) = device1(device) else {
        return false;
    };
    let objects: [Option<ID3D12Pageable>; 1] = [Some(pageable.clone())];
    let priorities = [class.d3d12_priority()];
    // SAFETY: `objects` and `priorities` are valid 1-element arrays for the
    // duration of the call, and `dev1` is a live `ID3D12Device1`.
    let res = unsafe { dev1.SetResidencyPriority(1, objects.as_ptr(), priorities.as_ptr()) };
    match res {
        Ok(()) => {
            record_assignment(class, true);
            true
        }
        Err(e) => {
            record_assignment(class, false);
            static LOGGED_ERR: std::sync::Once = std::sync::Once::new();
            LOGGED_ERR.call_once(|| {
                tracing::debug!(
                    error = %e,
                    ?class,
                    "residency priority: SetResidencyPriority returned error (said once; continuing safely)"
                );
            });
            false
        }
    }
}

/// Crash-safe `SetResidencyPriority` helper for a committed `ID3D12Resource`.
pub fn set_resource_priority(
    device: &ID3D12Device,
    resource: &ID3D12Resource,
    class: ResidencyClass,
) -> bool {
    if !enabled() {
        return false;
    }
    let Ok(pageable) = resource.cast::<ID3D12Pageable>() else {
        record_assignment(class, false);
        return false;
    };
    set_pageable_priority(device, &pageable, class)
}

/// Crash-safe `SetResidencyPriority` helper for an `ID3D12Heap`.
pub fn set_heap_priority(
    device: &ID3D12Device,
    heap: &ID3D12Heap,
    class: ResidencyClass,
) -> bool {
    if !enabled() {
        return false;
    }
    let Ok(pageable) = heap.cast::<ID3D12Pageable>() else {
        record_assignment(class, false);
        return false;
    };
    set_pageable_priority(device, &pageable, class)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_parser_defaults_and_overrides() {
        // Unset / auto: ON in ultra-light & pascal-4gb, OFF elsewhere.
        assert!(!parse_enabled(None, false, false));
        assert!(parse_enabled(None, true, false));
        assert!(parse_enabled(None, false, true));
        assert!(parse_enabled(None, true, true));

        assert!(!parse_enabled(Some("auto"), false, false));
        assert!(parse_enabled(Some("AUTO"), true, false));
        assert!(parse_enabled(Some("  auto  "), false, true));

        // Explicit opt-out wins even on ultra-light & pascal-4gb.
        for off in ["0", "off", "OFF", "false", "False", "no", "NO", " 0 ", " off "] {
            assert!(!parse_enabled(Some(off), true, false), "opt-out `{off}` on ultra-light");
            assert!(!parse_enabled(Some(off), false, true), "opt-out `{off}` on pascal-4gb");
            assert!(!parse_enabled(Some(off), true, true), "opt-out `{off}` on both");
        }

        // Explicit opt-in wins on default/non-constrained profiles.
        for on in ["1", "on", "ON", "true", "True", "yes", "YES", " 1 ", " on "] {
            assert!(parse_enabled(Some(on), false, false), "opt-in `{on}`");
        }
    }

    #[test]
    fn env_parser_handles_empty_negative_and_malformed_safely() {
        for bad in ["", "   ", "-1", "-0", "2", "invalid", "high", "maybe", "NaN"] {
            assert!(
                !parse_enabled(Some(bad), false, false),
                "malformed `{bad}` should fall back to OFF on default profile"
            );
            assert!(
                parse_enabled(Some(bad), true, false),
                "malformed `{bad}` should fall back to ON on ultra-light"
            );
            assert!(
                parse_enabled(Some(bad), false, true),
                "malformed `{bad}` should fall back to ON on pascal-4gb"
            );
        }
    }

    #[test]
    fn residency_class_maps_to_expected_d3d12_priorities() {
        assert_eq!(
            ResidencyClass::CriticalRenderTarget.d3d12_priority(),
            D3D12_RESIDENCY_PRIORITY_HIGH
        );
        assert_eq!(
            ResidencyClass::ActiveGeometry.d3d12_priority(),
            D3D12_RESIDENCY_PRIORITY_NORMAL
        );
        assert_eq!(
            ResidencyClass::ColdStreamingOrCopy.d3d12_priority(),
            D3D12_RESIDENCY_PRIORITY_LOW
        );

        // Strict ordering: HIGH > NORMAL > LOW in unsigned DX12 priority space.
        assert!(
            ResidencyClass::CriticalRenderTarget.raw_priority()
                > ResidencyClass::ActiveGeometry.raw_priority()
        );
        assert!(
            ResidencyClass::ActiveGeometry.raw_priority()
                > ResidencyClass::ColdStreamingOrCopy.raw_priority()
        );
        assert_eq!(ResidencyClass::CriticalRenderTarget.raw_priority(), 0xA001_0000);
        assert_eq!(ResidencyClass::ActiveGeometry.raw_priority(), 0x7800_0000);
        assert_eq!(ResidencyClass::ColdStreamingOrCopy.raw_priority(), 0x5000_0000);
    }

    #[test]
    fn classifiers_map_resources_and_pools_consistently() {
        assert_eq!(
            classify_texheap_resource(true, false),
            ResidencyClass::CriticalRenderTarget
        );
        assert_eq!(
            classify_texheap_resource(true, true),
            ResidencyClass::CriticalRenderTarget
        );
        assert_eq!(
            classify_texheap_resource(false, false),
            ResidencyClass::ColdStreamingOrCopy
        );
        assert_eq!(
            classify_texheap_resource(false, true),
            ResidencyClass::ColdStreamingOrCopy
        );

        let mut rt_desc = D3D12_RESOURCE_DESC::default();
        rt_desc.Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
        assert_eq!(
            classify_resource_desc(&rt_desc, false),
            ResidencyClass::CriticalRenderTarget
        );

        let mut ds_desc = D3D12_RESOURCE_DESC::default();
        ds_desc.Flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
        assert_eq!(
            classify_resource_desc(&ds_desc, true),
            ResidencyClass::CriticalRenderTarget
        );

        let streamed_desc = D3D12_RESOURCE_DESC::default();
        assert_eq!(
            classify_resource_desc(&streamed_desc, false),
            ResidencyClass::ColdStreamingOrCopy
        );

        assert_eq!(
            classify_pool(Pool::Textures, false),
            ResidencyClass::CriticalRenderTarget
        );
        assert_eq!(
            classify_pool(Pool::Geometry, false),
            ResidencyClass::ActiveGeometry
        );
        assert_eq!(
            classify_pool(Pool::Streamed, false),
            ResidencyClass::ColdStreamingOrCopy
        );
        assert_eq!(
            classify_pool(Pool::Copies, true),
            ResidencyClass::ColdStreamingOrCopy
        );
        assert_eq!(
            classify_pool(Pool::Upload, false),
            ResidencyClass::ColdStreamingOrCopy
        );
    }

    #[test]
    fn telemetry_counters_increment_per_class() {
        let before = stats();
        record_assignment(ResidencyClass::CriticalRenderTarget, true);
        record_assignment(ResidencyClass::ActiveGeometry, true);
        record_assignment(ResidencyClass::ColdStreamingOrCopy, true);
        record_assignment(ResidencyClass::ColdStreamingOrCopy, false);
        let after = stats();

        assert!(after.high >= before.high + 1);
        assert!(after.normal >= before.normal + 1);
        assert!(after.low >= before.low + 1);
        assert!(after.failed >= before.failed + 1);
        assert!(after.total_assigned() >= before.total_assigned() + 3);
    }
}
