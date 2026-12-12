//! PascalForge (GTX 1050 Ti / 4 GB GDDR5 / GP107) capability detection and
//! software-fallback policy flags.
//!
//! Pascal GPUs lack hardware DXR (Raytracing Tier 1.1), Mesh Shaders,
//! Hardware Variable Rate Shading (Tier 1/2), Tensor Cores, and true
//! zero-overhead Async Compute preemption. This module records the host GPU's
//! probed feature tiers at device creation time without aborting, exposes
//! clean software-fallback flags for the rest of `larp-gpu`, and emits an
//! auto-detection hint recommending `--console pascal-4gb` / `LARP_PASCAL_MODE=1`
//! when the host adapter lacks modern hardware features or has `<= 4.5 GiB`
//! dedicated VRAM.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

// Re-export the standalone PascalForge & RAGE-Diet rendering stack crates so
// callers in `larp-gpu` and `apps/larp` can access them from a single entry point.
pub use pascal_fg_offload as fg_offload;
pub use pascal_gi as gi;
pub use pascal_mesh as mesh;
pub use pascal_scheduler as scheduler;
pub use pascal_vram as vram;
pub use pascal_vrs_sw as vrs_sw;
pub use rage_diet;

/// Soft VRAM budget ceiling (3,200 MiB) in `pascal-4gb` mode: cache eviction
/// and mip shedding begin above this threshold to leave OS/WDDM headroom.
pub const VRAM_SOFT_LIMIT_MIB: u64 = 3_200;
pub const VRAM_SOFT_LIMIT_BYTES: u64 = VRAM_SOFT_LIMIT_MIB << 20;

/// Hard VRAM budget ceiling (3,450 MiB) in `pascal-4gb` mode: effective card
/// memory budget cap when `--card-budget` is not explicitly specified.
pub const VRAM_HARD_CEILING_MIB: u64 = 3_450;
pub const VRAM_HARD_CEILING_BYTES: u64 = VRAM_HARD_CEILING_MIB << 20;

/// Dedicated VRAM threshold (4.5 GiB = 4,608 MiB) at or below which discrete
/// GPUs trigger the `pascal-4gb` auto-detection recommendation.
pub const AUTO_DETECT_MAX_DEDICATED_VRAM_MIB: u64 = 4_608;

/// Default target frame rate (30 FPS) in `pascal-4gb` mode (40 FPS is also
/// supported via `LARP_FRAME_RATE=40` / `LARP_DRS=40`).
pub const DEFAULT_TARGET_FPS: u32 = 30;

/// Default FSR 3.1 compute internal render scale (`0.50` = 540p internal on
/// 1080p output, 600p internal on 1200p output).
pub const DEFAULT_FSR_SCALE: f32 = 0.50;

/// Probed host D3D12 hardware capabilities relevant to PascalForge fallbacks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HostCapabilities {
    /// `D3D12_RAYTRACING_TIER` raw value (`0` = NotSupported, `10` = 1.0, `11` = 1.1).
    pub raytracing_tier: u32,
    /// `D3D12_MESH_SHADER_TIER` raw value (`0` = NotSupported, `10` = Tier 1).
    pub mesh_shader_tier: u32,
    /// `D3D12_VARIABLE_SHADING_RATE_TIER` (`0` = NotSupported, `1` = Tier 1, `2` = Tier 2).
    pub vrs_tier: u8,
    /// Adapter `DedicatedVideoMemory` in MiB.
    pub dedicated_vram_mb: u64,
    /// True when the adapter reports `D3D12_FEATURE_DATA_ARCHITECTURE1::UMA`.
    pub uma: bool,
}

impl HostCapabilities {
    /// True when the host GPU supports inline ray queries (DXR Tier 1.1+).
    #[inline]
    pub const fn has_dxr_tier_1_1(self) -> bool {
        self.raytracing_tier >= 11
    }

    /// True when the host GPU supports D3D12 Mesh Shaders (Tier 1+).
    #[inline]
    pub const fn has_mesh_shaders(self) -> bool {
        self.mesh_shader_tier > 0
    }

    /// True when the host GPU supports Hardware VRS Tier 2 (Shading Rate Image).
    #[inline]
    pub const fn has_vrs_tier_2(self) -> bool {
        self.vrs_tier >= 2
    }

    /// True when the host is a discrete GPU with `<= 4.5 GiB` dedicated VRAM.
    #[inline]
    pub const fn is_low_vram_discrete(self) -> bool {
        !self.uma && self.dedicated_vram_mb > 0 && self.dedicated_vram_mb <= AUTO_DETECT_MAX_DEDICATED_VRAM_MIB
    }
}

/// Software-fallback policy flags active for the host GPU / console profile.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FallbackFlags {
    /// Skip all host BLAS/TLAS acceleration structure allocations and builds,
    /// keeping DXR bindings safe and engaging Zero-DXR GI fallback.
    pub zero_blas_mode: bool,
    /// Route Xbox Series `DispatchMesh` workloads through compute meshlet
    /// culling/expansion (`CS -> ExecuteIndirect`) instead of native Mesh Shaders.
    pub software_mesh_emulation: bool,
    /// Emulate foveated/velocity Variable Rate Shading via software
    /// velocity-stencil checkerboard masks + bilateral reconstruction.
    pub software_stencil_vrs: bool,
    /// Fold Async Compute + Graphics command streams into a single ordered
    /// Direct Queue to avoid Pascal GP107 preemption stalls.
    pub single_queue_pascal_mode: bool,
    /// Guard shader emission & compute passes for Pascal GP107 pure-FP32 ALU
    /// throughput (avoiding 1/64-rate FP16 / missing DP4a INT8 paths).
    pub fp32_alu_guard: bool,
}

/// Returns `true` when the host GPU lacks Hardware DXR Tier 1.1, lacks Mesh
/// Shaders, or is a discrete GPU with `<= 4.5 GiB` dedicated VRAM.
pub const fn should_recommend_pascal_mode(caps: HostCapabilities) -> bool {
    !caps.has_dxr_tier_1_1() || !caps.has_mesh_shaders() || caps.is_low_vram_discrete()
}

/// Resolves the active software-fallback flags from probed host capabilities
/// and whether `pascal-4gb` (`--console pascal-4gb` / `LARP_PASCAL_MODE=1`) is
/// enabled.
pub const fn resolve_fallback_flags(caps: HostCapabilities, pascal_mode: bool) -> FallbackFlags {
    FallbackFlags {
        zero_blas_mode: pascal_mode || !caps.has_dxr_tier_1_1(),
        software_mesh_emulation: pascal_mode || !caps.has_mesh_shaders(),
        software_stencil_vrs: pascal_mode || !caps.has_vrs_tier_2(),
        single_queue_pascal_mode: pascal_mode,
        fp32_alu_guard: pascal_mode,
    }
}

static HOST_CAPS: OnceLock<HostCapabilities> = OnceLock::new();
static ZERO_BLAS: AtomicBool = AtomicBool::new(false);
static SW_MESH: AtomicBool = AtomicBool::new(false);
static SW_VRS: AtomicBool = AtomicBool::new(false);
static SINGLE_QUEUE: AtomicBool = AtomicBool::new(false);
static FP32_GUARD: AtomicBool = AtomicBool::new(false);

/// Returns `true` when the active console profile (`Console::UltraLight`, the
/// default) should be automatically promoted to `Console::Pascal4Gb` because
/// the host GPU lacks DXR Tier 1.1, lacks Mesh Shaders, or has `<= 4.5 GiB`
/// dedicated VRAM (unless the user explicitly disabled `LARP_PASCAL_MODE=0`).
pub const fn should_auto_promote_to_pascal(
    console: crate::console::Console,
    caps: HostCapabilities,
    explicit_pascal_env: Option<bool>,
) -> bool {
    matches!(console, crate::console::Console::UltraLight)
        && should_recommend_pascal_mode(caps)
        && !matches!(explicit_pascal_env, Some(false))
}

/// Records probed host D3D12 capabilities once during host device creation,
/// auto-promotes default `UltraLight` -> `Pascal4Gb` on Pascal / <= 4.5 GB
/// GPUs, updates the atomic software-fallback flags, and logs diagnostics.
pub(crate) fn init_host_capabilities(caps: HostCapabilities, adapter_name: &str) {
    let _ = HOST_CAPS.set(caps);
    let explicit_pascal_env =
        crate::console::parse_turbo_env(std::env::var("LARP_PASCAL_MODE").ok().as_deref());
    let mut auto_promoted = false;
    if should_auto_promote_to_pascal(crate::console::current(), caps, explicit_pascal_env) {
        auto_promoted = crate::console::promote_to_pascal_4gb();
    }
    let pascal_mode = crate::console::is_pascal_4gb();
    let flags = resolve_fallback_flags(caps, pascal_mode);

    ZERO_BLAS.store(flags.zero_blas_mode, Ordering::Release);
    SW_MESH.store(flags.software_mesh_emulation, Ordering::Release);
    SW_VRS.store(flags.software_stencil_vrs, Ordering::Release);
    SINGLE_QUEUE.store(flags.single_queue_pascal_mode, Ordering::Release);
    FP32_GUARD.store(flags.fp32_alu_guard, Ordering::Release);

    if auto_promoted {
        tracing::info!(
            adapter = adapter_name,
            dedicated_vram_mb = caps.dedicated_vram_mb,
            dxr_tier = caps.raytracing_tier,
            mesh_tier = caps.mesh_shader_tier,
            vrs_tier = caps.vrs_tier,
            vram_soft_mb = VRAM_SOFT_LIMIT_MIB,
            vram_hard_mb = VRAM_HARD_CEILING_MIB,
            "host device: auto-promoted default ultra-light -> pascal-4gb (GPU lacks DXR / Mesh Shaders or has <= 4.5 GB VRAM)"
        );
    } else if pascal_mode {
        tracing::info!(
            adapter = adapter_name,
            dedicated_vram_mb = caps.dedicated_vram_mb,
            dxr_tier = caps.raytracing_tier,
            mesh_tier = caps.mesh_shader_tier,
            vrs_tier = caps.vrs_tier,
            zero_blas_mode = flags.zero_blas_mode,
            software_mesh_emulation = flags.software_mesh_emulation,
            software_stencil_vrs = flags.software_stencil_vrs,
            single_queue_pascal_mode = flags.single_queue_pascal_mode,
            fp32_alu_guard = flags.fp32_alu_guard,
            vram_soft_mb = VRAM_SOFT_LIMIT_MIB,
            vram_hard_mb = VRAM_HARD_CEILING_MIB,
            "pascal-4gb: PascalForge mode active (single direct queue, Zero-BLAS, FSR 3.1 compute, 3200/3450 MiB VRAM guard)"
        );
    } else if should_recommend_pascal_mode(caps) {
        tracing::warn!(
            adapter = adapter_name,
            dedicated_vram_mb = caps.dedicated_vram_mb,
            dxr_tier = caps.raytracing_tier,
            mesh_tier = caps.mesh_shader_tier,
            vrs_tier = caps.vrs_tier,
            zero_blas_mode = flags.zero_blas_mode,
            software_mesh_emulation = flags.software_mesh_emulation,
            software_stencil_vrs = flags.software_stencil_vrs,
            "host device: GPU lacks Hardware DXR / Mesh Shaders or has <= 4.5 GB VRAM — software fallbacks engaged; launch with `--console pascal-4gb` or `LARP_PASCAL_MODE=1` for full 4 GB PascalForge tuning"
        );
    }
}

/// Returns the probed host GPU capabilities if device creation has run.
pub fn host_capabilities() -> Option<HostCapabilities> {
    HOST_CAPS.get().copied()
}

/// Returns the current software-fallback flags, honoring `Console::Pascal4Gb` /
/// `LARP_PASCAL_MODE=1` even before host D3D12 device initialization.
pub fn fallback_flags() -> FallbackFlags {
    let pascal_mode = crate::console::is_pascal_4gb();
    if let Some(caps) = HOST_CAPS.get().copied() {
        resolve_fallback_flags(caps, pascal_mode)
    } else {
        FallbackFlags {
            zero_blas_mode: pascal_mode || ZERO_BLAS.load(Ordering::Acquire),
            software_mesh_emulation: pascal_mode || SW_MESH.load(Ordering::Acquire),
            software_stencil_vrs: pascal_mode || SW_VRS.load(Ordering::Acquire),
            single_queue_pascal_mode: pascal_mode || SINGLE_QUEUE.load(Ordering::Acquire),
            fp32_alu_guard: pascal_mode || FP32_GUARD.load(Ordering::Acquire),
        }
    }
}

/// True when host BLAS/TLAS allocations and ray-tracing builds should be skipped.
#[inline]
pub fn zero_blas_mode() -> bool {
    crate::console::is_pascal_4gb() || ZERO_BLAS.load(Ordering::Acquire)
}

/// True when Mesh Shaders are unavailable or `pascal-4gb` software meshlet emulation is active.
#[inline]
pub fn software_mesh_emulation() -> bool {
    crate::console::is_pascal_4gb() || SW_MESH.load(Ordering::Acquire)
}

/// True when Hardware VRS Tier 2 is unavailable or `pascal-4gb` software stencil VRS is active.
#[inline]
pub fn software_stencil_vrs() -> bool {
    crate::console::is_pascal_4gb() || SW_VRS.load(Ordering::Acquire)
}

/// True when Pascal single-queue coalescing (folding Async Compute into Direct Queue) is active.
#[inline]
pub fn single_queue_pascal_mode() -> bool {
    crate::console::is_pascal_4gb() || SINGLE_QUEUE.load(Ordering::Acquire)
}

/// True when GP107 pure-FP32 ALU guard is active.
#[inline]
pub fn fp32_alu_guard() -> bool {
    crate::console::is_pascal_4gb() || FP32_GUARD.load(Ordering::Acquire)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GTX_1050_TI: HostCapabilities = HostCapabilities {
        raytracing_tier: 0,
        mesh_shader_tier: 0,
        vrs_tier: 0,
        dedicated_vram_mb: 4_096,
        uma: false,
    };

    const RTX_4070: HostCapabilities = HostCapabilities {
        raytracing_tier: 11,
        mesh_shader_tier: 10,
        vrs_tier: 2,
        dedicated_vram_mb: 12_288,
        uma: false,
    };

    const INTEL_ARC_UMA: HostCapabilities = HostCapabilities {
        raytracing_tier: 11,
        mesh_shader_tier: 10,
        vrs_tier: 2,
        dedicated_vram_mb: 128,
        uma: true,
    };

    #[test]
    fn auto_detect_recommends_pascal_mode_for_gtx_1050_ti_and_low_vram_discrete() {
        assert!(should_recommend_pascal_mode(GTX_1050_TI));
        assert!(!should_recommend_pascal_mode(RTX_4070));
        // UMA iGPUs report tiny BIOS carveout in DedicatedVideoMemory; must not trip discrete 4.5 GB check.
        assert!(!should_recommend_pascal_mode(INTEL_ARC_UMA));

        // Discrete GPU with DXR + Mesh Shaders but <= 4.5 GB VRAM (e.g. RTX 3050 4GB laptop) still gets hint.
        let rtx_3050_4gb = HostCapabilities {
            dedicated_vram_mb: 4_096,
            ..RTX_4070
        };
        assert!(should_recommend_pascal_mode(rtx_3050_4gb));

        // Discrete GPU missing only Mesh Shaders (e.g. GTX 1080 Ti 11 GB) gets hint.
        let gtx_1080_ti = HostCapabilities {
            raytracing_tier: 0,
            mesh_shader_tier: 0,
            vrs_tier: 0,
            dedicated_vram_mb: 11_264,
            uma: false,
        };
        assert!(should_recommend_pascal_mode(gtx_1080_ti));
    }

    #[test]
    fn resolve_fallback_flags_enables_all_five_in_pascal_mode_and_only_missing_hw_otherwise() {
        let pascal_flags = resolve_fallback_flags(GTX_1050_TI, true);
        assert!(pascal_flags.zero_blas_mode);
        assert!(pascal_flags.software_mesh_emulation);
        assert!(pascal_flags.software_stencil_vrs);
        assert!(pascal_flags.single_queue_pascal_mode);
        assert!(pascal_flags.fp32_alu_guard);

        // Even on an RTX 4070, explicit `--console pascal-4gb` enables all PascalForge guards for testing.
        let forced_pascal = resolve_fallback_flags(RTX_4070, true);
        assert!(forced_pascal.zero_blas_mode);
        assert!(forced_pascal.software_mesh_emulation);
        assert!(forced_pascal.software_stencil_vrs);
        assert!(forced_pascal.single_queue_pascal_mode);
        assert!(forced_pascal.fp32_alu_guard);

        // Modern RTX GPU in normal mode has all fallbacks off.
        let modern = resolve_fallback_flags(RTX_4070, false);
        assert!(!modern.zero_blas_mode);
        assert!(!modern.software_mesh_emulation);
        assert!(!modern.software_stencil_vrs);
        assert!(!modern.single_queue_pascal_mode);
        assert!(!modern.fp32_alu_guard);

        // Pascal GPU in non-pascal profile still enables hardware-missing fallbacks safely without crashing.
        let legacy_auto = resolve_fallback_flags(GTX_1050_TI, false);
        assert!(legacy_auto.zero_blas_mode);
        assert!(legacy_auto.software_mesh_emulation);
        assert!(legacy_auto.software_stencil_vrs);
        assert!(!legacy_auto.single_queue_pascal_mode);
        assert!(!legacy_auto.fp32_alu_guard);
    }

    #[test]
    fn ultra_light_auto_promotes_to_pascal_4gb_only_on_pascal_or_4gb_gpus() {
        use crate::console::Console;
        assert!(should_auto_promote_to_pascal(Console::UltraLight, GTX_1050_TI, None));
        assert!(!should_auto_promote_to_pascal(Console::UltraLight, RTX_4070, None));
        assert!(!should_auto_promote_to_pascal(Console::UltraLight, INTEL_ARC_UMA, None));
        // Explicit LARP_PASCAL_MODE=0 blocks auto-promotion.
        assert!(!should_auto_promote_to_pascal(Console::UltraLight, GTX_1050_TI, Some(false)));
        // Explicit non-default profiles (e.g. pc-optimized, series-s) are not auto-promoted.
        assert!(!should_auto_promote_to_pascal(Console::PcOptimized, GTX_1050_TI, None));
        assert!(!should_auto_promote_to_pascal(Console::SeriesS, GTX_1050_TI, None));
    }

    #[test]
    fn negative_cases_zero_vram_and_forced_no_pascal_on_legacy_hw_stay_safe() {
        // Broken/virtual adapter reporting 0 MiB VRAM + no DXR/Mesh must still
        // safely engage hardware-missing fallbacks without panicking or dividing by zero.
        let zero_vram_adapter = HostCapabilities {
            raytracing_tier: 0,
            mesh_shader_tier: 0,
            vrs_tier: 0,
            dedicated_vram_mb: 0,
            uma: false,
        };
        assert!(!zero_vram_adapter.is_low_vram_discrete());
        assert!(should_recommend_pascal_mode(zero_vram_adapter));
        let flags = resolve_fallback_flags(zero_vram_adapter, false);
        assert!(flags.zero_blas_mode, "missing DXR must still force zero_blas_mode");
        assert!(flags.software_mesh_emulation, "missing Mesh Shaders must still force software emulation");
        assert!(flags.software_stencil_vrs, "missing VRS Tier 2 must still force software stencil VRS");

        // Even if user explicitly passes LARP_PASCAL_MODE=0 on GTX 1050 Ti, hardware
        // capability guards still protect against DXR / Mesh / VRS crashes.
        let forced_off = resolve_fallback_flags(GTX_1050_TI, false);
        assert!(forced_off.zero_blas_mode);
        assert!(forced_off.software_mesh_emulation);
        assert!(forced_off.software_stencil_vrs);
    }
}
