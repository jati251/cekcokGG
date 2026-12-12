# PascalForge & Ultra-Light RAGE 9 Diet Architecture (`--console ultra-light` / `--console pascal-4gb`)

## Overview

`cekcokGG` ships with a unified, super-lightweight rendering stack that strips every heavy RAGE 9 bottleneck across **two tightly integrated profiles**:

1. **`--console ultra-light` (DEFAULT across `cekcokGG`)** — Engineered for **NVIDIA RTX 20 / 30 / 40** GPUs. Applies the extreme RAGE 9 diet (stripped volumetrics, hair/fur, tessellation, grass shadows, and heavy post-FX; RT shadows & reflections off; ultra-lean ChronoRTGI 90 m clamp or optional Zero-DXR) while **keeping hardware VRS++, Mesh Shaders, Async Compute, and DLSS + Multi-Frame Generation (MFG 2x–4x)** active on RTX silicon.
2. **`--console pascal-4gb` (`LARP_PASCAL_MODE=1`, auto-promoted from `ultra-light`)** — **PascalForge**, engineered for **NVIDIA GTX 1050 Ti (GP107, 4 GB GDDR5, 112 GB/s, SM 6.0)** and legacy `<= 4.5 GB` discrete GPUs lacking Hardware DXR, Mesh Shaders, VRS Tier 2, or Tensor Cores. Automatically promoted from default `ultra-light` at D3D12 device init whenever the host GPU lacks DXR Tier 1.1 / Mesh Shaders or has `<= 4.5 GiB` dedicated VRAM.

Users can always override the default by passing `--console pc-optimized`, `--console handheld`, `--console series-s`, `--console series-x`, `--console ultra-light`, or `--console pascal-4gb`.

---

## Quick Start & CLI Usage

```powershell
# Default launch: starts in `ultra-light` (RTX 20/30/40 RAGE Diet)
# Automatically promotes to `pascal-4gb` on GTX 1050 Ti / non-DXR / <= 4.5 GB GPUs!
cekcokgg run game.exe --execute

# Explicit RTX 20/30/40 Ultra-Light RAGE Diet (also via LARP_ULTRA_LIGHT=1 or LARP_RAGE_DIET=1)
cekcokgg run game.exe --execute --console ultra-light

# Explicit Pascal 4GB mode (also via LARP_PASCAL_MODE=1)
cekcokgg run game.exe --execute --console pascal-4gb

# Optional: 40 FPS target on 120 Hz / VRR displays in pascal-4gb mode
$env:LARP_FRAME_RATE = "40"
$env:LARP_DRS = "40"
cekcokgg run game.exe --execute --console pascal-4gb

# Optional: Zero-DXR mode on RTX 20/30/40 for maximum raw raster FPS
$env:LARP_NO_RT_LIGHTWEIGHT = "1"
$env:LARP_ZERO_DXR_GI = "1"
cekcokgg run game.exe --execute --console ultra-light
```

### Auto-Detection & Auto-Promotion

During D3D12 host device initialization (`crates/larp-gpu/src/host.rs` -> `crates/larp-gpu/src/pascal.rs`), `cekcokGG` probes:
- `D3D12_FEATURE_D3D12_OPTIONS5` (`RaytracingTier`)
- `D3D12_FEATURE_D3D12_OPTIONS7` (`MeshShaderTier`)
- `D3D12_FEATURE_D3D12_OPTIONS6` (`VariableShadingRateTier`)
- `IDXGIAdapter3::GetDesc1().DedicatedVideoMemory` & `ARCHITECTURE1::UMA`

No missing hardware feature ever aborts or crashes device creation. If the host GPU lacks Hardware DXR Tier 1.1, lacks Mesh Shaders, or is a discrete GPU (`UMA == false`) with `<= 4.5 GiB` (`4608 MiB`) dedicated VRAM:
- When running the default **`ultra-light`** profile (and `LARP_PASCAL_MODE` is not explicitly `0`/`off`), `cekcokGG` **auto-promotes** the active profile to **`pascal-4gb`** (`Console::Pascal4Gb`) and engages all five PascalForge software fallbacks.
- When running an explicit non-default profile (e.g., `--console pc-optimized`), missing-hardware software fallbacks still engage safely and a startup warning recommends `--console pascal-4gb`.

---

## Profile Comparison (`ultra-light` vs `pascal-4gb`)

| Subsystem | `--console ultra-light` (DEFAULT — RTX 20/30/40) | `--console pascal-4gb` (GTX 1050 Ti / Auto-Promoted) |
| :--- | :--- | :--- |
| **Guest Console Mode** | Series S (`0x60`, 7,776 MiB) | Series S (`0x60`, 7,776 MiB) |
| **Upscaler & Frame Gen** | **DLSS** + Streamline + **MFG 2x–4x** | **FSR 3.1 Compute** (540p/600p internal, pure FP32; Streamline/MFG disabled) |
| **Frame Pacing** | Uncapped / user cap (VRR / MFG) | **30 FPS** default (`40 FPS` selectable via `LARP_FRAME_RATE=40` / `LARP_DRS=40`) |
| **Global Illumination** | Ultra-lean **ChronoRTGI** (90 m clamp) or optional Zero-DXR | **Zero-DXR GI** (`zero_blas_mode`, Radiance Cascades + 3D SH L1 Clipmap) |
| **RT Shadows & Reflections** | **Off** (0-ray shadows/reflections) | **Off** (0-ray shadows/reflections, zero BLAS/TLAS allocation) |
| **Variable Rate Shading** | Hardware **VRS++** (`FoveatedAggressive`, Tier 2) | **Software Velocity-Stencil VRS** (`SW-VRS`, `pascal-vrs-sw`) |
| **Mesh Shaders** | **Hardware Mesh Shaders** | **Software Meshlet Emulation** (`CS -> ExecuteIndirect`, `pascal-mesh`) |
| **Command Queues** | **Dual-Queue / Async Compute ON** | **Single Direct Queue** (`single_queue_pascal_mode`, Async Compute folded) |
| **VRAM Budget Guard** | System / adapter budget | **3200 MiB soft / 3450 MiB hard**, 768 MiB streaming target |
| **RAGE 9 Diet** | Stripped volumetrics, hair/fur, tessellation, grass shadows, motion blur, DoF; 70% draw / 65% crowd & traffic | 50% ped/traffic/LOD diet, low volumetrics + 15 Hz compute throttle, `2 levels down` textures |

---

## Environment Variables

| Variable | Default (`ultra-light` / `pascal-4gb`) | Purpose |
| :--- | :--- | :--- |
| `LARP_ULTRA_LIGHT` / `LARP_RAGE_DIET` | `1` (default profile) | Activates Ultra-Light RAGE 9 Diet (`1\|on\|true\|yes`, `0\|off\|false\|no`). |
| `LARP_PASCAL_MODE` | `0` on RTX / `1` on Pascal | Forces or disables PascalForge 4 GB mode (blocks auto-promotion when `0`). |
| `LARP_UPSCALER` | `dlss` / `fsr` | Overrides upscaler (`dlss`, `fsr`, `xess`, `off`). |
| `LARP_UPSCALER_SCALE` | `0.5` (`performance`) | Internal render scale (`0.50` = 540p on 1080p, 600p on 1200p; `0.58` = Balanced). |
| `LARP_FRAME_RATE` | uncapped / `30` | Frame-rate cap (`30` or `40` recommended on 4 GB Pascal). |
| `LARP_DRS` | `off` / `30` | Closed-loop Dynamic Resolution Scaler target FPS (`30`, `40`, or `off`). |
| `LARP_ONE_QUEUE` | `0` (RTX) / `1` (Pascal) | Folds Async Compute into Direct Queue (forced ON in `pascal-4gb`). |
| `LARP_CHRONO_RT` | `1` (RTX) / `0` (Pascal) | Ultra-lean half-rate ChronoRTGI (90 m clamp) on RTX 20/30/40. |
| `LARP_NO_RT_LIGHTWEIGHT` | `0` (RTX) / `1` (Pascal) | Skips host BLAS/TLAS allocation and substitutes heavy RT shaders with 0-ray paths. |
| `LARP_ZERO_DXR_GI` | `0` (RTX) / `1` (Pascal) | Enables Zero-DXR Global Illumination fallback (Radiance Cascades + SH Clipmap). |
| `LARP_COMPUTE_THROTTLE` | `1` / `1` | Decouples volumetric local-light raymarching to half-rate (**15 Hz** at 30 FPS). |
| `--card-budget <MB>` | system / `3450` | Overrides effective card VRAM budget ceiling. |
| `--stream-budget <MB>` | auto / `768` | Overrides RAGE 9 streaming category target. |

---

## Runtime Software-Fallback Flags (`crates/larp-gpu/src/pascal.rs`)

| Flag | Active When | Effect in `larp-gpu` |
| :--- | :--- | :--- |
| `zero_blas_mode` | `pascal-4gb` OR DXR `< 1.1` | `rt.rs` skips `ID3D12Device5` setup, positions pool allocation, and all BLAS/TLAS builds. |
| `software_mesh_emulation` | `pascal-4gb` OR Mesh Tier `0` | Relaxes mesh shader capability gate; routes `DispatchMesh` to compute meshlet culling/expansion (`pascal-mesh`). |
| `software_stencil_vrs` | `pascal-4gb` OR VRS Tier `< 2` | Disables D3D12 hardware VRS Tier 2 SRI allocation; reports `SW-VRS` badge and delegates to `pascal-vrs-sw`. |
| `single_queue_pascal_mode` | `pascal-4gb` | Disables `queues::async_compute()` and forces `queues::one()` so all compute work runs on the Direct Queue. |
| `fp32_alu_guard` | `pascal-4gb` | Keeps compute/shader paths on pure FP32 ALU math (avoiding 1/64-rate FP16 and missing DP4a INT8). |

---

## Standalone Crates Integration (`crates/pascal-*` & `crates/rage-diet`)

The modular rendering, scheduling, and RAGE 9 surgery stack consists of **seven standalone workspace crates** plus SM 6.0 pure-FP32 HLSL compute shaders under `shaders/pascal/`:

```mermaid
flowchart TD
    CLI["cekcokgg (default: ultra-light)<br/>apps/larp + larp-hle Layer 4.5 / 5"] --> GPU["larp-gpu::pascal<br/>(Auto-Promote + FallbackFlags + 3200/3450 MiB Guard)"]
    GPU --> DIET["crates/rage-diet<br/>GpuTier + PassPruner + 4-Frame Stagger + RageSurgeryConfig"]
    GPU --> VRAM["crates/pascal-vram<br/>Budget + MipPager + BC7->BC1 + FormatRemapper"]
    GPU --> MESH["crates/pascal-mesh<br/>MeshletCuller + CS->ExecuteIndirect Expander"]
    GPU --> GI["crates/pascal-gi<br/>2.5D Radiance Cascades + 3D SH L1 Clipmap"]
    GPU --> VRS["crates/pascal-vrs-sw<br/>Velocity-Stencil Checkerboard VRS + Bilateral Reconstruct"]
    GPU --> SCHED["crates/pascal-scheduler<br/>SingleQueueScheduler + BarrierBatcher + MicroDrawBatcher"]
    GPU --> FG["crates/pascal-fg-offload<br/>FSR 3.1 FP32 Config + Cross-Adapter iGPU Frame Gen"]
```

### 1. `crates/rage-diet` — Cross-Tier RAGE 9 Render Surgery (Pascal + RTX 20/30/40)
- **`GpuTier` & `TierProfile` (`tiers.rs`)**: Classifies `Pascal4Gb`, `Rtx20Lite`, `Rtx30Lite`, and `Rtx40Lite` with per-tier RT, VRS, Async Compute, Upscaler, MFG, and VRAM policies.
- **`PassPruner` (`passes.rs`)**: Classifies RAGE 9 render passes into `Keep`, `HalfRate`, `QuarterRate`, `AnalyticalReplace`, or `Strip`.
- **`StaggerScheduler` (`stagger.rs`)**: 4-frame staggered phase scheduler spreading distant/volumetric/GI updates cleanly across phases `0..3`.
- **`RageSurgeryConfig` (`rage_surgery.rs`)**: Generates per-tier RAGE 9 CVar/settings overrides, backed by `shaders/pascal/rage_diet_sky_fog.hlsl` (analytical height fog + horizon scattering) and `shaders/pascal/rage_diet_quarter_rtgi_clamp.hlsl` (90 m temporal variance-clamped GI combiner).

### 2. `crates/pascal-vram` — 4 GB VRAM Budget, Paging, Transcoding & Bandwidth Compression
- **`VramBudgetManager` (`budget.rs`)**: Hysteresis state machine (`Normal` < 3200 MiB / `Pressure` 3200–3450 MiB / `Critical` >= 3650 MiB, 96 MiB hysteresis) tracking VRAM/SysRAM residency.
- **`MipPager` (`pager.rs`)**: Frustum-aware virtual mip pager evicting Mip 0 & Mip 1 to system RAM when unseen > 60 frames or under VRAM pressure, restoring cleanly when headroom returns.
- **`TranscodePolicy` & BC1 Encoder (`transcoder.rs`, `shaders/pascal/bc7_to_bc1.hlsl`)**: Live BC7 -> BC1/DXT1 down-transcoding for distant/prop/decal textures (protecting hero/UI/normal maps; 8 bpp -> 4 bpp).
- **`FormatRemapper` & `ZeroBlasPolicy` (`format.rs`)**: Remaps heavy `RGBA16F` / `RGBA32F` targets to `R11G11B10_FLOAT` / `R10G10A10A2_UNORM` / `RG16F` / `D16` for 112 GB/s GDDR5, and accounts for VRAM saved by `zero_blas_mode`.

### 3. `crates/pascal-mesh` — Software Mesh Shader Emulation
- **`MeshletCuller` (`culler.rs`)**: Two-phase frustum, backface cone, and Hi-Z occlusion culling.
- **`MeshletExpander` (`expander.rs`, `shaders/pascal/meshlet_cull_expand.hlsl`)**: Emulates Xbox Series `DispatchMesh` via SM 6.0 pure-FP32 `CS -> ExecuteIndirect(DrawIndexedInstanced)` with multi-frame ring buffering and contiguous draw coalescing.

### 4. `crates/pascal-gi` — Zero-DXR Global Illumination
- **`RadianceCascadesConfig` (`cascades.rs`, `shaders/pascal/radiance_cascades.hlsl`)**: 4-cascade 2.5D screen-space Radiance Cascades with temporal hysteresis and luminance-preserving indoor energy clamp.
- **`IrradianceClipmap` (`clipmap.rs`, `shaders/pascal/sh_clipmap_update.hlsl`)**: Sparse 32×16×32 toroidal world-space 3D SH L1 RGB clipmap with amortized 1/8-slice per-frame updates and trilinear SH evaluation.
- **`ZeroDxrLightingBridge` (`fallback.rs`)**: Coordinates Radiance Cascades, SH Clipmap, and RAGE native CSM/SSR fallbacks.

### 5. `crates/pascal-vrs-sw` — Software Velocity-Stencil Checkerboard VRS
- **`SoftwareVrsController` & `VelocityVrsProfile` (`shaders/pascal/stencil_vrs_mask.hlsl`, `shaders/pascal/bilateral_reconstruct.hlsl`)**: Foveated ellipse + angular camera velocity stencil masks (`1x1` / `2x1` / `2x2`) paired with depth-aware bilateral reconstruction.

### 6. `crates/pascal-scheduler` — Single-Queue Coalescing & Barrier/Draw Batching
- **`SingleQueueScheduler`, `BarrierBatcher`, `MicroDrawBatcher`**: Folds Async Compute + Graphics into one ordered Direct Queue, deduplicates redundant barriers, and coalesces consecutive identical-PSO micro-draws.

### 7. `crates/pascal-fg-offload` — FSR 3.1 Compute & Cross-Adapter iGPU Frame Generation
- **`Fsr3PascalConfig`, `AdapterTopology`, `OffloadMode`, `CrossAdapterRing`**: Configures pure-FP32 FSR 3.1 compute (`540p`/`600p` -> `900p`/`1080p`) and scores host DXGI adapters to pair a 4 GB Pascal GPU with an idle Intel UHD / AMD Vega iGPU for 30 -> 60 FPS cross-adapter interpolation (`CrossAdapterIgpu`), cleanly falling back to `ComputeFsr3` or `NativeLocked30`.
