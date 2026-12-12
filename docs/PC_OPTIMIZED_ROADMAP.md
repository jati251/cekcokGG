# cekcokGG — PC-Optimized Architecture & Engineering Roadmap

> **Document Purpose:** Technical research baseline, design specification, safety guardrails, and phased engineering roadmap for **cekcokGG**'s 3rd console/profile mode (`--console pc-optimized`) and future low-end / high-FPS PC optimizations — with a strict **Visual Authenticity First** guarantee.

---

## 1. Executive Summary & Core Architecture

### Why `Series X` vs `Series S` Exists Today
The supplied game binary (`game_scarlett_master.exe`) is a retail **Xbox Series (Scarlett) GDK build**, not a native PC build. At boot, RAGE queries the emulated OS registry key:

- `HKLM\Software\Microsoft\Windows NT\CurrentVersion\OEM\ConsoleMode` (`crates/larp-hle/src/modules/xsystem.rs`)
  - **`0x64` — Xbox Series X (Anaconda):** Exposes `(10 GiB GPU-optimal, 3.5 GiB standard)`. Heavy preset (denser RTGI, wider draw/LOD distances, larger shadow/reflection targets, higher baseline VRAM).
  - **`0x60` — Xbox Series S (Lockhart):** Exposes `(0, 7,776 MiB standard)`. Lean preset (lower draw calls, smaller baseline render targets, ~6 GB VRAM footprint while keeping full hardware RTGI and Rockstar's core lighting/art direction intact).
- A missing key routes into unsupported PC branches that this Scarlett binary is not packaged for. The binary also contains hardcoded 2-row console tables (`wc_heap`, `alias_pages`, `backbuffer_budget` in `crates/larp-game/src/hooks.rs`).

### The `cekcokGG` 3rd-Mode Solution: `Console::PcOptimized`
Rather than forcing users to pick between two static console profiles (or blurring textures permanently via static `-2 levels` on 6 GB cards), **cekcokGG** introduces a 3rd profile: **`pc-optimized` (`PC-Optimized (cekcokGG)`)**.

```
┌─────────────────────────────────────────────────────────────────────────┐
│                    cekcokGG --console pc-optimized                      │
├───────────────────────────────────┬─────────────────────────────────────┤
│        Guest Identity (RAGE)      │     Host Adaptive Engine (PC)       │
├───────────────────────────────────┼─────────────────────────────────────┤
│ • ConsoleMode = 0x60 (Series S)   │ • Hardware-adaptive CPU threading   │
│ • Title Memory = 7,776 MiB        │   (preserves RAGE Async Compute!)   │
│ • Series S DLAA guard active      │ • Adaptive deferred command lists   │
│ • Full hardware RTGI preserved    │ • Tiered <7 GiB / <10 GiB VRAM caps │
│ • Original post-FX & art intact   │ • Closed-loop hysteresis auto-tex   │
│                                   │ • Continuous DXCache RAM trimmer    │
│                                   │ • Auto-soft mip bias + RCAS synergy │
└───────────────────────────────────┴─────────────────────────────────────┘
```

**Design Rule:** Every `pc-optimized` adjustment is a **smart default** — any explicit user `LARP_*` environment variable or `settings.ini` setting **always takes precedence**.

---

## 2. Codebase Map: Console & Memory Consumers

| Subsystem | Key Files | Role in `cekcokGG` |
|---|---|---|
| Profile state | `crates/larp-gpu/src/console.rs` | `Console::{SeriesX, SeriesS, PcOptimized}` backed by `AtomicU8`; helpers `is_series_s_guest()`, `is_pc_optimized()`, & `is_turbo()` (default on in `pc-optimized`, override via `LARP_TURBO=0\|1`) |
| Guest OS identity | `crates/larp-hle/src/modules/xsystem.rs`, `xmem.rs` | Maps `SeriesS \| PcOptimized => 0x60` and `7,776 MiB` title memory |
| CLI & launcher | `apps/larp/src/main.rs`, `run.rs`, `launcher/src-tauri/src/{config,process,pcsetup,runtimes,hardware}.rs`, `launcher/src/{controls,main,setup-view,types}.ts` | Exposes `--console pc-optimized` / `--console handheld`, `Auto` subrender workers (`0`), ChronoRT toggle, Intel Arc UMA PC Setup recommendation & XeSS auto-runtimes |
| Recording threads | `apps/larp/src/subrender.rs` | Controls RAGE's 5..8 recording threads (and critically whether RAGE's native async compute stays enabled) |
| Deferred command lists | `crates/larp-gpu/src/list/thin.rs`, `thin/adapt.rs` | Multi-threaded D3D12 list recording + closed-loop frame-time/hitch adaptive controller |
| VRAM budget & pressure | `crates/larp-gpu/src/cardmem.rs`, `cardmem/placeline.rs`, `apps/larp/src/hooks.rs` | Per-frame DXGI `QueryVideoMemoryInfo(LOCAL)`, placement caps, lazy VRAM promotion, and hysteresis auto texture-drop |
| VRAM sub-allocators | `texheap.rs`, `mips.rs`, `shadow.rs`, `ownedslab.rs`, `rt.rs`, `poolheap.rs` | D3D12MA texture blocks, streamed mip retention cache, shadow buffer caps, owned slabs, sparse RT positions |
| Host RAM & streaming | `pager.rs`, `drivercache.rs`, `pipeline/make.rs`, `dstorage.rs` | Streaming category budgets, arena retention, NVIDIA DXCache working-set trimmer, shader compile concurrency |
| Upscaling & samplers | `dlss.rs`, `mip_bias.rs`, `streamline.rs`, `crates/larp-hle/src/settings/menu.rs` | DLSS/FSR/XeSS scale clamping, Series S DLAA crash guard, sampler LOD bias |
| RAGE settings block | `crates/larp-game/src/settings.rs`, `crates/larp-hle/src/settings.rs` | Detours `frame_settings_mgr_apply` to override 80+ fields inside RAGE's `0x6F8`-byte settings block + Layer 1 `pc-optimized`, Layer 2 `RT Lite`, & Layer 3 `Turbo` soft-default layers |
| Hardware VRS & VRS+/VRS++ | `crates/larp-gpu/src/vrs.rs`, `list.rs`, `draw.rs`, `host.rs` | Forwards RAGE's `RSSetShadingRate` & layers Tier-2 Foveated / Aggressive Foveated Shading Rate Image (`LARP_VRS=auto\|foveated-aggressive\|foveated\|on\|off`) |
| Live HUD | `crates/larp-gpu/src/overlay/perf.rs` | F9 performance overlay showing active profile (`PC-Opt`), `VRS++`/`VRS+`/`VRS`, `TURBO`/`RT-Lite`, and live VRAM relief status |

---

## 3. Implemented Baseline (`v0.1.0` — Phase 1 & Phase 2)

These optimizations have **zero visual downgrade under normal load** and form the foundation of `pc-optimized`:

### Phase 1 — Hardware-Adaptive CPU, GPU & Tiered VRAM Shield
1. **CPU-Aware `subrender_workers` (`apps/larp/src/subrender.rs`):**
   - **Root bottleneck discovered:** Hardcoding `8` recording workers on 4C/8T or 6C/12T CPUs not only oversubscribes cores, it triggers `subrender.rs:926`, which **disables RAGE's native async compute** (because the engine only has 12 context-tracking slots: `1 render + 5 × 2 = 11`).
   - **Fix in `pc-optimized`:** When `LARP_SUBRENDER_WORKERS` is unset (or Launcher = `Auto`), `<= 12` logical CPUs run at **5 workers** (freeing 3 CPU threads **and** preserving RAGE's native async compute), while `>= 13` logical CPUs scale to **8 workers**.
2. **Closed-Loop Adaptive Deferred Lists (`crates/larp-gpu/src/list/thin.rs`):**
   - On `<= 12` logical CPUs, defaults `LARP_DEFER_LISTS` to **`auto`** (activating `thin/adapt.rs`'s closed-loop frametime + hitch controller) instead of static `ON`, and tightens `LARP_THIN_THREADS` (`2–3` on `<=8T`, `4` on `<=12T`).
3. **Tiered Tight-VRAM Shield (~400–800 MiB VRAM Slack Reclaimed on 6–8 GB Cards):**
   - `texheap.rs`: `16 MiB` D3D12MA block size (`BLOCK_ULTRA_COMPACT`) on `< 7 GiB` GPUs (vs `32 MiB`).
   - `shadow.rs`: Budget-scaled `CARD_MOST` (`512 MiB` on `< 7 GiB`, `768 MiB` on `< 10 GiB`, `1024 MiB` on `>= 10 GiB` — avoiding >1.5 GiB blowup with `before` twins).
   - `mips.rs`: Lowered `kept_limit` floor (`32 MiB` on `< 7 GiB`, `64 MiB` on `< 10 GiB`) + proactive eviction ramping smoothly toward `0` once VRAM usage exceeds `85%` of budget.
   - `ownedslab.rs`: Compact `8 MiB` heap / `32 MiB` slack on `< 7 GiB`.
   - `rt.rs`: `256 KiB` sparse `POOL_CHUNK` (4 × 64 KiB tiles) on `< 7 GiB`.
   - `cardmem.rs`: Tightened `placement_cap` from `80%` to `72%` on `< 7 GiB` GPUs so critical pools (RT BVH, render targets, DLSS/FG) avoid WDDM paging.
4. **Long-Session RAM & Low-RAM Guards:**
   - `drivercache.rs`: Continuous low-cadence NVIDIA DXCache working-set trimming (every `180 s` after the initial 5×60 s warmup, or every `60 s` when available physical RAM `< 4 GiB`, at `THREAD_PRIORITY_IDLE`).
   - `pager.rs`: Lowers default `LARP_ARENA_KEEP` from `256 MiB` to `96 MiB` on `<= 16 GiB` RAM PCs.
   - `pipeline/make.rs`: Caps shader/PSO compile workers to `2` when available physical RAM `< 12 GiB` to stop pagefile thrashing.
5. **Upscaler Sharpness Synergy (`mip_bias.rs`):**
   - Defaults `LARP_MIP_BIAS` to **`AutoSoft`** (`log2(render/display)`) instead of `Off`, recovering native texture sharpness under DLSS/FSR/XeSS without the shimmer or bandwidth overhead of aggressive `Auto` (`log2 - 1`).

### Phase 2 — Closed-Loop Hysteresis Auto Texture-Drop Valve (`cardmem.rs` + `hooks.rs`)
Instead of permanently blurring textures via static `2 levels down` on 6 GB cards:
- Starts at **`auto_drop = 0`** (100% full original texture detail).
- Monitors `used / budget` once per frame in `cardmem::refresh_look()`:
  - **Escalation 0 → 1:** `used > 93%` of budget sustained for **≥ 120 consecutive frames** (~2–4 s) → steps down 1 mip band (smoothly frees ~75% of nearest streamed mip VRAM via the title's own mip jobs, zero retry storm).
  - **Emergency 1 → 2:** `used > 97%` of budget sustained for **≥ 60 consecutive frames** → prevents WDDM slideshow / `0x887A0005` TDR crash.
  - **Recovery 2 → 1 → 0:** `used < 82%` of budget sustained for **≥ 600 consecutive frames** (~10–20 s) → restores original texture sharpness cleanly with hysteresis (zero oscillation/mip-thrashing).
- Always computes effective drop as `user_drop.max(auto_drop)` and exposes live status on the **F9 Performance HUD** (`VRAM relief -1/-2`).

---

## 3B. Implemented Breakthroughs (`v0.2.0` — Low-Usage GPU & VRAM Suite)

All `v0.2.0` milestones below are **implemented and verified**:

1. **Hardware VRS Forwarding & Dynamic Foveated VRS+ (`crates/larp-gpu/src/vrs.rs`, `list.rs`, `draw.rs`, `host.rs`) — `[IMPLEMENTED]`:**
   - Replaced the dropped `RSSetShadingRate` vtable stub (`list.rs`) with full `ID3D12GraphicsCommandList5` forwarding and `draw::State` tracking.
   - Added Tier-2 Foveated Shading Rate Image (`R8_UINT`, `D3D12_RESOURCE_STATE_SHADING_RATE_SOURCE`): `1×1` native resolution inside the central ~68% focus ellipse, `2×1`/`1×2` across the 68%–86% mid-periphery ring, and `2×2` in the outer borders (>86%).
   - Controlled via `LARP_VRS=auto|foveated|on|off` (and **Settings → Graphics → Variable Rate Shading (VRS)**); `auto` activates `foveated` in `pc-optimized` and `on` on stock profiles. Strictly guarded against shadow/depth passes, sub-75% targets, and oversized UI planes.
2. **Visual-Safe RAGE Engine Soft-Defaults (`crates/larp-hle/src/settings.rs`) — `[IMPLEMENTED]`:**
   - Layer 1 soft-defaults active in `pc-optimized` (opt-out via `LARP_PC_OPT_RAGE_TUNING=0`): `vrs_enabled = on`, `volumetrics_raymarch_resolution_unclamped = off`, `shadow_particle_shadows = off`, `rt_lod_light_shadows = off`, `max_tex_upgrades_per_frame = 8`, `lens_flares_screen_res_div_exponent = 2`.
   - Always yields to explicit user `settings.ini` or `LARP_*` values and never alters RTGI or art-direction post-FX.
3. **Hybrid "RT Lite" Mode (`LARP_RT_LITE=1`) & Smart 256 MiB RT Positions Cap (`crates/larp-gpu/src/rt.rs`, `crates/larp-hle/src/settings.rs`, `overlay/perf.rs`) — `[IMPLEMENTED]`:**
   - Keeps hardware RTGI **ON** at `global_illumination_quality = low` (zero indoor bloom bugs) while shifting secondary RT shadows/reflections to RAGE's native raster and screen-space fallbacks (`bvh_quality = low`, `rt_directional_shadows = low`, `rt_local_shadows = low`, `rt_lod_light_shadows = off`, `rt_dynamic_shadows = off`, `reflection_quality = low`, `ssro_sample_count = 2`, `water_reflection_res_x = 512`, `water_reflection_res_y = 256`, `vehicle_hd_count = 3`).
   - Lowers the default sparse RT positions virtual cap from `512 MiB` to `256 MiB` on `< 7 GiB` GPUs or when `LARP_RT_LITE=1` in `pc-optimized` mode (explicit `LARP_RT_POSITIONS_MB` always wins).
   - Exposed in the Launcher (**Quick Settings** & **Settings → Graphics**), recommended by **PC Setup** on `< 7 GB` GPUs, and displayed as an `RT-Lite` badge in the F9 HUD.
4. **RT Alpha-Test Candidate Cap & Shader Micro-Optimizations (`shaders/replace/`) — `[IMPLEMENTED]`:**
   - Tightened `trace_shadow_rays.hlsli` alpha-test `Proceed()` traversal ceiling from `0xFFFF` (65,535) to a visually identical cap to cut foliage/fence RT warp divergence, plus DXC-verified ray-flag and shader optimizations.
5. **Host-Tuned `-NativeCpu` Build Pipeline (`scripts/build-release.ps1`, `scripts/deploy-americas.ps1`) — `[IMPLEMENTED]`:**
   - Added `-NativeCpu` (`-C target-cpu=native`) for maximum host-CPU instruction-set and scheduler tuning while keeping `x86-64-v3` default for portable release ZIPs.

---

## 3C. Implemented Breakthroughs (`v0.2.1` — Turbo / Max-FPS & Aggressive Foveated VRS++)

All `v0.2.1` milestones below are **implemented and verified**:

1. **Turbo / Max-FPS Mode (`LARP_TURBO`, Default On in `pc-optimized`) — `[IMPLEMENTED]`:**
   - Enabled by default when running `--console pc-optimized` (opt-out via the Launcher's **Turbo / Max-FPS Mode** toggle which emits `LARP_TURBO=0`, or via CLI `LARP_TURBO=0`; opt-in on stock profiles via `LARP_TURBO=1`).
   - Adds **Layer 3 — Turbo** soft-defaults in `crates/larp-hle/src/settings.rs` (strict precedence: `LARP_*` env > explicit `settings.ini`/F10 > Layer 3 Turbo > Layer 2 RT Lite > Layer 1 `pc-optimized` > stock title): `tree_tessellation_enabled = off`, `shadow_grass_shadows = off`, `draw_scale = 85%`, `volumetrics_quality = low`, `hair_simulation_quality = low`, `deepsurface_quality = low`, `imposter_quality = low`, `decal_quality = low`, `particle_quality = low`.
   - Automatically engages **Hybrid RT Lite** (`crates/larp-gpu/src/rt.rs`) unless explicitly opted out (`LARP_RT_LITE=0`), keeping hardware RTGI **ON** with zero indoor bloom bugs.
   - Displays a compact `VRS++·TB` / `TURBO` badge in the F9 performance HUD (`crates/larp-gpu/src/overlay/perf.rs`) and exposes a dedicated **Turbo / Max-FPS Mode** toggle in both **Quick Settings** and **Settings → Graphics**.
2. **Aggressive Foveated VRS++ (`LARP_VRS=foveated-aggressive`) — `[IMPLEMENTED]`:**
   - Tightened Tier-2 Foveated Shading Rate Image profile in `crates/larp-gpu/src/vrs.rs`: `1×1` native sharpness across the central `0.55` focus ellipse, `2×1`/`1×2` across `0.55..=0.76`, and `2×2` coarse shading beyond `0.76`.
   - Automatically selected by `LARP_VRS=auto` whenever Turbo is active (falling back to `foveated` in non-Turbo `pc-optimized` and `on` on stock profiles), exposed as **Dynamic VRS++ (Aggressive Foveated)** in the Launcher's VRS selector, and badged as `VRS++` on the F9 HUD.

---

## 3D. Project MSI Claw (Intel Core Ultra 5 135H / Intel Arc Xe-LPG / 16 GB UMA 1080p) — `--console handheld`

**Goal:** Run GTA VI stably at **1080p output** on the **MSI Claw** (Intel Core Ultra 5 135H — 4 P-cores + 8 E-cores, **Intel Arc Xe-LPG iGPU with 7 RTUs** + **16 GB LPDDR5 unified memory**) — a fully shared-memory (UMA) handheld where the CPU, GPU, Windows, and the streaming pager all fight over the same 16 GB, using the **Handheld 1080p (MSI Claw / Intel Arc UMA)** profile (`--console handheld`, `Console::Handheld`).

```
┌───────────────────────────────────────────────────────────────────────────────────────┐
│                    cekcokGG --console handheld                          │
├─────────────────────────────────────┬───────────────────────────────────────────┤
│ Guest Identity (RAGE)             │ Host Engine (Intel Arc UMA)         │
├─────────────────────────────────────┼───────────────────────────────────────────┤
│ • ConsoleMode = 0x60 (Series S)   │ • UMA-aware adapter memory (no 128 MB)│
│ • Title Memory = 7,776 MiB        │ • 16 GB UMA memory diet               │
│ • Series S DLAA guard active      │ • Intel XeSS + XeSS-FG 2× + XeLL      │
│ • Full hardware RTGI preserved    │ • Layer 4 Handheld 1080p cuts         │
│                                   │ • ChronoRT half-rate RT               │
└─────────────────────────────────┴───────────────────────────────────────────────┘
```

**Design Rule (unchanged):** `handheld` inherits `pc-optimized` (`console::is_pc_optimized()` is true for both) and every adjustment is a **soft default** — any explicit `LARP_*` environment variable or `settings.ini` value **always wins**. RTGI stays hardware-ON (Guardrail #1).

### 3D.1 UMA 128 MB Bug Fix (`crates/larp-gpu/src/host.rs`, `crates/larp-gpu/src/pager.rs`)
- **Root cause:** On a UMA iGPU, DXGI reports only a tiny driver carveout as `DXGI_ADAPTER_DESC1::DedicatedVideoMemory` (**128 MiB** on the Claw). `Host::adapter_memory()` trusted it as "VRAM", so `pager.rs` choked the streaming budgets down to **~42 MB** and the title starved on textures/geometry.
- **Fix:** Detect UMA (`D3D12_FEATURE_DATA_ARCHITECTURE1.UMA`, or Intel vendor `0x8086` with `DedicatedVideoMemory < 512 MiB` while `SharedSystemMemory >= 2 GiB`) and use the real shared pool (`QueryVideoMemoryInfo(LOCAL)` budget / `SharedSystemMemory`) instead. Exposed as `host::is_uma()` / `host::is_intel_gpu()` and logged on boot.
- **Launcher side:** `hardware.rs` now also reports `sharedVramBytes`, `ramBytes`, `vendorId`, and `isUma`; **PC Setup** (`pcsetup.rs`) recognizes a UMA iGPU, shows it as `<name> · 16 GB UMA (8 GB shared)` instead of "0 GB VRAM", and recommends **Handheld 1080p + Texture Detail −2 levels** (`recommended_preset` returns `("handheld", "2 levels down")` below 4 GB dedicated VRAM).
- **Intel is no longer "NVIDIA only":** the **Graphics card** check now reports Intel Arc DXR 1.1 as **supported** via Handheld 1080p UMA mode and points to **Intel XeSS Performance + XeSS-FG 2× + XeLL**.

### 3D.2 16 GB UMA Memory Diet
When `--console handheld` (or `LARP_HANDHELD=1`) is active, the GPU-memory subsystems are tightened so Windows + CPU + GPU never OOM the 16 GB LPDDR5 pool (each yields to its explicit `LARP_*` / `--card-budget` / `--stream-budget` override):

| Subsystem | Handheld default |
|---|---|
| `cardmem.rs` | Effective card budget ≤ **4,800 MiB**, `placement_cap` **65%** |
| `pager.rs` | Lean **~1,400 MiB** streaming category budget, `LARP_ARENA_KEEP` **32 MiB** |
| `mips.rs` | `kept_limit = 0` (no cached dropped mips) |
| `shadow.rs` / `ownedslab.rs` | `CARD_MOST` **256 MiB**; **4 MiB** heap / **16 MiB** slack |
| `rt.rs` | Compact sparse RT positions cap **128 MiB** |
| `sampler.rs` | Default `MaxAnisotropy` **4** (saves LPDDR5 bandwidth on 7 Xe-Cores) |
| `dstorage.rs` | **2** decompression workers on the E-cores, **4 MiB** scratch retention (all P-cores stay free for GTA VI) |

### 3D.3 Intel XeSS + XeSS-FG 2× + XeLL Auto-Stack
- **Upscaler:** with no explicit upscaler and no DLSS available, handheld/Intel Arc prefers **Intel XeSS** over stock TAA2, defaulting to **Performance** (`0.50` → **960×540 internal** for 1080p output).
- **Frame generation:** XeSS-FG defaults to **2×** (with **XeLL** low-latency) when `libxess_fg.dll` + `libxell.dll` are present; Intel Arc may go 2×–4× via the manual selector.
- **Auto-runtimes (`launcher/src-tauri/src/runtimes.rs`, `apps/larp/src/runtimes.rs`):** for `console == "handheld"` the pre-flight requires **`d3d12` (Agility SDK) + `sdl3` + `xess`** (`libxess.dll`, `libxess_fg.dll`, `libxell.dll`) instead of NVIDIA `dlss` / `streamline` / `mfg`, unless the user explicitly picks DLSS. The built-in MFG-Unlocker is not loaded under Handheld unless DLSS frame generation is explicitly selected.
- **Launcher UX:** the Quick Settings and **Settings → Graphics** Console Profile selector gains **Handheld 1080p (MSI Claw / Intel Arc UMA)**; Native / DLAA is hidden (Series S guest, same as `pc-optimized`); the Intel "Apply Best Setup" button applies **XeSS Performance + XeSS-FG 2×**.

### 3D.4 Layer 4 — Handheld 1080p "Potato" RAGE Soft-Defaults (`crates/larp-hle/src/settings.rs`)
Stacked **above Layer 3 Turbo** (strict precedence: `LARP_*` env > explicit `settings.ini`/F10 > **Layer 4 Handheld** > Layer 3 Turbo > Layer 2 RT Lite > Layer 1 `pc-optimized` > stock title):

| Setting | Handheld value |
|---|---|
| `resolution` | `1920x1080` |
| `upscaler` / `upscaler_mode` | `xess` / `performance` (960×540 internal) |
| `frame_generator` / `frame_generation` | `xess` / `2x` |
| `texture_detail` | `2 levels down` |
| `draw_scale` | `50%` |
| `crowd_density` / `traffic_density` | `40%` / `40%` |
| `water_reflection_res_x` / `_y` | `256` / `128` |
| `vehicle_hd_count` / `ssro_sample_count` | `1` / `1` |
| `shadow_long_shadows` | `off` |

Inherits Layer 3 Turbo + Layer 2 Hybrid RT Lite, so `global_illumination_quality = low` keeps hardware RTGI **ON** — **zero indoor bloom bugs**.

### 3D.5 ChronoRT — Half-Rate RT (`LARP_CHRONO_RT`)
- **Mechanism:** half-rate checkerboard RT shadows plus tightened RT ray budgets (`ScreenProbes_TraceRays*`, `RTShadowTrace32TemporalHQ_Tiled`) cut RT GPU load by **~35–50%** on weak RT silicon (the Claw's **7 Arc RTUs**, RTX 2060 / 3050) while keeping `ScreenProbes_TraceRays*` / `IrradianceCache_ShadowTrace*` hitting walls and roofs so interiors never blow out to sky (the `LARP_RT=off` failure mode from Phase 4C).
- **Control:** `console::is_chrono_rt()` — **default ON under `Console::Handheld`**, OFF elsewhere; `LARP_CHRONO_RT=1|0` always wins.
- **Launcher:** new **ChronoRT (Half-Rate RT)** toggle in Quick Settings and **Settings → Graphics** (`LaunchOptions.chrono_rt` / `chronoRt`, default `false`). When on it emits `LARP_CHRONO_RT=1` on any profile; when off the variable is omitted so Handheld's engine default (ON) still applies. `LARP_HANDHELD` / `LARP_CHRONO_RT` are managed keys (cleared from the launcher's environment before each launch).

### 3D.6 Verification Checklist (MSI Claw)
1. PC Setup → Graphics card: Intel Arc shows **OK**, `16 GB UMA`, and the Handheld 1080p / XeSS / XeSS-FG / XeLL tip; "Settings for your VRAM" recommends **Handheld 1080p + −2 levels**.
2. Play with `--console handheld`: boot log shows Intel Arc / UMA detected; pager budgets are **not** ~42 MB.
3. F9 HUD: `cekcokGG · Handheld` with `CHRONO`; 960×540 internal → 1080p XeSS output, XeSS-FG 2× active.
4. Scene C (night / interior / rain) side-by-side vs `series-s`: lighting, bloom, and indoor GI unchanged.

---

## 4. Long-Term Breakthrough Vision (`v0.2.0+` — Cetak Sejarah)

To push PC performance and efficiency far beyond what a stock Xbox Series translation layer can achieve — without ever compromising GTA VI's visual authenticity — **cekcokGG** is structured around **6 flagship breakthrough technologies**:

| # | Breakthrough | Status | Core Mechanism | Target Gain |
|---|---|---|---|---|
| **1** | **ChronoRT** | *Initial Handheld Implementation (`LARP_CHRONO_RT`, default ON in `--console handheld`)* → *Full temporal reprojection (`v0.3.0+`)* | Checkerboard / temporal half-rate RTGI & RT Shadows: traces alternating 2×2/checkerboard pixels on odd/even frames and reprojects missing samples via RAGE motion vectors + depth/normal disocclusion rejection before feeding title denoisers or DLSS Ray Reconstruction. | **+25–45% GPU FPS** in RT-bound city/night scenes |
| **2** | **Dynamic VRS+ / VRS++** | **`v0.2.0` + `v0.2.1` Shipped** *(Foveated & Aggressive VRS++)* → *Dynamic Velocity/Luma (`v0.3.0`)* | Hardware Tier-2 Variable Rate Shading forwarding native RAGE VRS + injecting a foveated Shading Rate Image (`VRS+`: `0.68`/`0.86`; `VRS++`: `0.55`/`0.76` auto-enabled in Turbo). Next evolution drives tile rates dynamically from camera turn velocity, frametime budget, and luminance variance. | **+8–22% GPU pixel-shading relief** |
| **3** | **HyperDRS** | *Planned (`v0.3.0+`)* | Closed-loop frametime gearbox: monitors rolling GPU/CPU frametime & 1% lows every frame and smoothly coordinates internal upscaler render scale, Dynamic VRS+ aggressiveness, and streaming LOD budgets to lock target frame pacing (30/40/60+ FPS) with hysteresis and zero stutter. | **Rock-solid 1% lows & target FPS lock** |
| **4** | **NativeCore** | *In Progress (`v0.2.0` RT Alpha Cap)* → *Top-10 Shaders (`v0.3.0+`)* | Hand-engineered HLSL/SM 6.6 rewrites of the top-10 GPU-heaviest console shaders (`CS_BatchCullMeshlets*`, RT traversal/shadow loops, deferred lighting, volumetrics, foliage/PBR mesh shaders) replacing emulated RDNA patterns with native PC wave intrinsics, `GatherRed`, `SV_CullPrimitive`, and safe `min16float`. | **+15–30% GPU shader efficiency**, 0% visual loss |
| **5** | **Hybrid RT Lite & Turbo Max-FPS** | **`v0.2.0` + `v0.2.1` Shipped** *(Turbo Default On in PC-Opt)* | Entry-RTX / 6–8 GB VRAM + Max-FPS breakthrough: keeps hardware RTGI **ON** (zero indoor lighting or bloom bugs) while shifting heavy secondary RT shadows & reflections to RAGE's native raster/SS fallbacks + `256 MiB` RT positions cap, stacked in `v0.2.1` Turbo (`LARP_TURBO=1`) with imperceptible RAGE Layer 3 cuts & Aggressive VRS++. | **+20–45% FPS**, **−300–600 MiB VRAM** |
| **6** | **Split-Cadence 30 Hz Aux Passes** | *Planned (`v0.3.0+`)* | Interleaved half-rate scheduling via `frame_render_phase_invoke` for distant shadow cascades (`25`/`26`), environment-map probes (`18`), and distant/hair auxiliary passes after pinning persistent render targets outside the transient alias pool. | **+4–10% combined CPU + GPU gain** |

---

## 5. Detailed Phased Engineering Roadmap

### Phase 3 — Visual-Safe RAGE Engine Settings Layer *(Core Shipped in `v0.2.0`; Remaining Items Under A/B QA)*

**Goal:** Trim hidden/micro-cost GPU work inside RAGE's `0x6F8`-byte settings block (`crates/larp-game/src/settings.rs`) while leaving RTGI, primary shadows, reflections, materials, and lighting mood 100% authentic.

> **Important:** Most of these fields are currently under `Page::Untested` in `settings.rs`. Each candidate MUST be tested individually in-game (Prologue + Dense Open-World City + Night/Rain/Interior) before promoting into `pc-optimized`'s default soft-override layer!

| Priority | RAGE Setting Field | Block Offset | Target Value | Expected Benefit | Visual Parity Risk | Validation Check |
|---|---|---|---|---|---|---|
| **3.1** | `vrs_enabled` | `+0x619` | `on` | **High** (+8–15% GPU pixel shading on RTX 20/30/40/50) | Very Low (1×2 / 2×2 coarse shading on low-contrast surfaces) | Verify no PSO/pipeline validation error or UI/text blur |
| **3.2** | `volumetrics_raymarch_resolution_unclamped` | `+0x5e8` | `off` | **Medium–High** (cuts fog/cloud raymarch cost at 1080p/1440p) | Very Low | Check sunrise fog, headlights in mist, coastal haze |
| **3.3** | `rt_lod_light_shadows` | `+0x590` | `off` | **Medium** (cuts distant LOD light RT shadow rays while keeping local/directional/dynamic RT shadows ON) | Very Low (distant background lights only) | Compare night city street lighting & distant skyline |
| **3.4** | `shadow_particle_shadows` | `+0x5a9` | `off` | **Low–Medium** (cuts smoke/debris shadow pass spikes) | Very Low | Check explosions, tire smoke, coastal spray |
| **3.5** | `ssro_sample_count` | `+0x5b8` | `2` | **Low–Medium** (reduces screen-space reflection/occlusion samples) | Low | Check wet roads, puddles, glossy car paint |
| **3.6** | `water_reflection_res_x` / `y` | `+0x5f0` / `+0x5f4` | `512` × `256` | **Medium** (cuts heavy outdoor/water draw band cost) | Low | Check Vice Beach ocean, canals, bridges |
| **3.7** | `max_tex_upgrades_per_frame` | `+0x560` | `8` | **Low–Medium** (smooths 1% low streaming stutters when driving fast) | None (slightly steadier mip pop-in) | Fast highway driving test |
| **3.8** | `vehicle_hd_count` | `+0x5dc` | `3` | **Low–Medium** (saves VRAM + mesh draws in dense traffic) | Very Low (player + nearest cars stay HD) | Dense downtown traffic jam test |
| **3.9** | `lens_flares_screen_res_div_exponent` | `+0x568` | `2` | **Low** (cheaper post-pass flare resolve) | Negligible | Night headlights & sunset glare |
| **3.10** | `crowd_density` / `traffic_density` | `hooks.rs` | `85%` on `<=8T` CPUs only | **Medium** (CPU frame-prep relief on 4C/8T CPUs) | Low (city still feels alive) | CPU-bound city square walk/drive test |

**Implementation Pattern for Phase 3:**
- Add a clean `pc_optimized_soft_defaults()` table in `crates/larp-hle/src/settings.rs` applied only when `console::is_pc_optimized()` is true AND the user did not explicitly set that key in `settings.ini` or environment variables.
- Expose an opt-out env var `LARP_PC_OPT_RAGE_TUNING=0` so users and A/B benchmarks can toggle Phase 3 cleanly without rebuilding.

---

### Phase 4 — Deep CPU/GPU Pipeline, Compiler & Streaming Optimizations *(Zero Visual Loss)*

| Item | Target Bottleneck | Concrete Engineering Task | Files |
|---|---|---|---|
| **4.1** | **Fed-Heap Upload Overhead** (2,000–3,100 `CopyBufferRegion` calls/frame) | Benchmark `LARP_HEAP_SCATTER=1` (compute shader scatter upload already implemented in `host.rs:3142-3195`, currently OFF by default). Measure CPU frame-prep ms & GPU compute overlap on 6C/12T + RTX 30/40; if net positive, enable by default in `pc-optimized`. | `crates/larp-gpu/src/host.rs` |
| **4.2** | **Command Submission Overhead on `<=8T` CPUs** | **`[IMPLEMENTED in v0.3.x]`** — Tuned `sendprep::min_weight` to **`768`** on `<= 8` logical CPUs (keeping `256` on `> 8` CPUs, overridable via `LARP_SEND_AS_PREPARED_MIN_WEIGHT`) so 4C/8T CPUs stop wasting cycles splitting small command batches. | `crates/larp-gpu/src/host/sendprep.rs` |
| **4.3** | **Native CPU Microarchitecture + PGO Build Pipeline** | **`[IMPLEMENTED in v0.3.x]`** — `-NativeCpu` shipped in `v0.2.0`; added two-stage Fat LTO + PGO flags **`-PgoGenerate`** (`-Cprofile-generate=<dir>`) and **`-PgoUse <profdata\|dir>`** (auto-merges `.profraw` via `llvm-profdata`, compiles with `-Cprofile-use` + Fat LTO + `x86-64-v3`/`-NativeCpu`) to both release and deploy scripts. | `scripts/build-release.ps1`, `scripts/deploy-americas.ps1` |
| **4.4** | **Weighted Per-Category Streaming Budgets** | Reverse-engineer and log telemetry for all 10 indices of `g_mem_stream_category_budgets` in `pager.rs:244-263`. Replace uniform scaling with weighted scaling: protect hero characters, vehicles, and lighting textures while trimming distant SLOD/prop categories more aggressively on 6–8 GB cards. | `crates/larp-gpu/src/pager.rs` |
| **4.5** | **Shader Translation & DXIL Micro-Passes** | Audit `crates/larp-shader/src/emit/` for additional redundant instruction patterns (e.g., dead-code/algebraic folds, wave-intrinsic lowering, safe `min16float` promotion in non-position/non-depth passes) while preserving bit-exact unfused `SV_Position` invariance. | `crates/larp-shader/src/emit/` |
| **4.6** | **Graphics Root-Argument Redundancy Elimination** | **`[IMPLEMENTED in v0.3.x]`** — Gated graphics root-argument shadow-cache skipping behind `LARP_ROOT_ARG_SKIP=auto\|1\|0` (default ON in `pc-optimized`/`handheld`, opt-out `0`/`off`) with explicit invalidation on `clear()`, `mark_replay_needed()`, root signature change (`host_roots[0]`), foreign pass (`after_foreign`), and list cut. | `crates/larp-gpu/src/draw.rs` |

---

### Phase 4B — Core Renderer, Hardware VRS & Culling Research Findings

#### Reality Check: Horizon Zero Dawn (Decima)–Style Frustum Culling
- **RAGE already runs GPU-driven frustum + 4×4 Hi-Z depth-pyramid + meshlet culling natively** (`CS_BatchCullMeshlets*`, `CS_Prop/Tree/Grass/Slod_BatchCull`), protected against frame-skipping by `crates/larp-gpu/src/cullfirst.rs`.
- **Per-object frustum culling in `larp-gpu/src/draw.rs` is architecturally impossible:** at `ExecuteIndirect(MESH)` / `DrawIndexedInstanced` time, `larp-gpu` sees raw bindless buffers and GPU-written indirect counts without per-object AABBs or world matrices.
- **Blindly culling behind-camera geometry breaks GTA VI's visuals:** Hardware RTGI bounces light from buildings/lights behind the camera, RT reflections & car mirrors reflect the rear 180° hemisphere, and fast 1:1 PC mouse flicks cause 1-frame Hi-Z pop-in if occlusion is tightened aggressively.

#### High-Impact Core-Renderer Interventions Actually Feasible in `cekcokGG`
1. **Wire Up Hardware Variable Rate Shading (`RSSetShadingRate` / `RSSetShadingRateImage`) — `[IMPLEMENTED in v0.2.0]`:**
   - **Shipped:** Forwarded `RSSetShadingRate` to `ID3D12GraphicsCommandList5` + added Tier-2 Foveated **Dynamic VRS+** (`crates/larp-gpu/src/vrs.rs`, `LARP_VRS=auto|foveated|on|off`). Next evolution: velocity/luminance-adaptive per-tile shading rate image.
2. **Fix & Re-Enable `shaders/disabled/` Foliage/PBR Mesh Shaders + `SV_CullPrimitive` / Sub-Pixel Culling:**
   - 4 hand-written foliage/ground-cover/PBR mesh shader replacements are parked in `shaders/disabled/` due to a single diagnosed `packShift != 0` bug. Fixing it + emitting genuine DXIL `SV_CullPrimitive` in `crates/larp-shader/src/emit/lower.rs:15402-15471` and rejecting sub-pixel (<1 px) / zero-area triangles yields **+5% to +12% GPU gain** with **0% visual loss**.
3. **RT Alpha-Test Candidate Cap `[IMPLEMENTED in v0.2.0]` & Conservative Behind-Camera TLAS Filtering:**
   - `shaders/replace/trace_shadow_rays.hlsli` alpha-test `Proceed()` loop ceiling tightened in `v0.2.0` from `0xFFFF` to prevent heavy RT warp divergence on foliage/fences.
   - Next: `crates/larp-gpu/src/rt.rs:4519-4571` (`INSTANCES` compute shader) sees every 64-byte `D3D12_RAYTRACING_INSTANCE_DESC` including exact world XYZ (`d0.w, d1.w, d2.w`) and `InstanceMask`. Opt-in conservative filtering can prune tiny distant props/foliage >60–80 m behind the camera while keeping all buildings/terrain intact for RTGI & reflections (**+8% to +20% GPU** in RT-heavy scenes).
4. **Interleaved Off-Screen Render Phases (`apps/larp/src/hooks.rs:920-963`):**
   - Unconditionally enabling `frame_render_phase_invoke` allows testing 30 Hz interleaved updates on distant CSM cascades (`25`/`26`), envmap (`18`), or hair cascade shadows (`48`) after verifying target persistence outside the transient alias pool (**+4% to +10% CPU+GPU**).
5. **Sub-Pixel Meshlet Culling in `CS_BatchCull*` Replacements:**
   - Replacing RAGE's native `CS_BatchCullMeshlets*` shaders to cull <1.0–1.5 px projected meshlets and replace emulated 4-tap `image_gather4_l` with native `GatherRed` (**+3% to +8% GPU**, high engineering effort).

---

### Phase 4C — Hardware Ray Tracing Analysis, Older Cards & "Hybrid RT Lite" Research

#### Why Hardware RT Is Mandatory in GTA VI
- GTA VI uses **64 inline DXR 1.1 `RayQuery` (`TraceRayInline`) compute shaders**: **17** RTGI (`ScreenProbes_TraceRays*`, `IrradianceCache_*`, `ComputeClosestDepth`), **11** RT Reflections (`RaytraceVBuffer_*`, `DeferredGather_*`, `PPR_Raytrace`), **35** RT Shadows (`RTShadowTrace32*`, `RTDistantShadowTrace*`, `CS_TraceShadowRays_*`), and **1** RT Particle Collision (`CollisionRaytraced`).
- Rockstar **did not author baked lightmaps** or static indoor/outdoor visibility volumes for GTA VI's 100% dynamic time-of-day world. `global_illumination_quality` (`settings.rs:706`) has only `low / medium / high / ultra` — no `"off"` path exists.
- **Exact root cause of `LARP_RT=off` broken interiors & blown-out bloom:** `rt.rs` binds an **empty TLAS** so 100% of rays return `COMMITTED_NOTHING` (miss):
  1. `IrradianceCache_ShadowTrace_WithFar` (`f607780aa8e502d0.compute.hlsl:282`) writes `0.5f` (full unoccluded direct sunlight) to every indoor probe.
  2. `ScreenProbes_TraceRays_*` (`f22a76fcb967ee59.compute.hlsl`) hits zero walls/ceilings; downstream GI sampling (`2dc364df5d3278b8.compute.hlsl:558-590`) treats missed rays as open HDR sky.
  3. Indoor surfaces receive full outdoor HDR sky + sun luminance against indoor exposure, blasting past the bloom threshold into white-out interiors.

#### Hard Silicon Reality for Older GPUs (Beyond Ray Tracing)
| GPU Class | SM 6.6 + Binding Tier 3 | Hardware Mesh Shaders (`ms_6_6`, **24,813 world pipelines**) | DXR 1.1 (`RayQuery`) | Feasibility Verdict |
| --- | --- | --- | --- | --- |
| **GTX 10xx (Pascal: 1060–1080 Ti)** | Yes | **NO (Hard Silicon Blocker — invisible world)** | **NO** | **Impossible / Dead-End** — missing both HW Mesh Shaders (`pipeline/host.rs:839`, `created.rs:7-9`) and DXR 1.1. |
| **GTX 16xx (Turing: 1660 / Super / Ti)** | Yes | **YES (`Tier 1`)** | **NO** | **No defect-free RT-Off possible.** Software BVH in compute collapses to ~3–10 FPS; a custom non-DXR shader-replace + SSGI/heightfield hack in `2dc364df` could fix white-out bloom (~25–40 FPS) but yields flat/leaky interiors (violates visual authenticity) and takes months of shader work. |
| **Entry RTX (RTX 2060 / 3050 / 3060)** | Yes | **YES (`Tier 1`)** | **YES** | **Best Target → Hybrid "RT Lite" Preset!** |

#### Hybrid "RT Lite" Preset for Entry-Level RTX Cards (`+15–35% FPS`, `−300–600 MiB VRAM`, 90–98% Authentic Visuals) — `[IMPLEMENTED in v0.2.0]`
Unlike RTGI, RAGE **does** ship native raster & screen-space fallbacks for shadows and reflections:
- **Sun Shadows:** 4-cascade raster CSM (`cascade shadows 0..3`) + screen-space contact shadows (`directional_screen_space_shadow_quality`).
- **Local Light Shadows:** Paraboloid raster shadow maps + dedicated screen-space shader (`CS_TraceShadowRays_ScreenSpaceOnlyFullRes`, `eb9a057a81d18c42`).
- **Reflections:** Raster `reflection map` + `mirror reflection` + `ssro` + `water_reflection_ssr`.

**Shipped Hybrid "RT Lite" Recipe (`LARP_RT_LITE=1` + Launcher Toggle):**
1. **Keeps RTGI ON** at `global_illumination_quality = low` (100% preserves authentic indoor/outdoor occlusion & bounce light, zero bloom blowups).
2. **Shifts secondary RT to RAGE's native raster/SS fallbacks:** `rt_local_shadows = low`, `rt_directional_shadows = low`, `rt_lod_light_shadows = off`, `rt_dynamic_shadows = off`, `reflection_quality = low`, `bvh_quality = low`, `ssro_sample_count = 2`, `water_reflection_res = 512×256`, `vehicle_hd_count = 3`.
3. **Smart VRAM bonus:** Lowers the sparse RT positions virtual cap from `512 MiB` to `256 MiB` in `rt.rs` on `< 7 GiB` GPUs / RT Lite (future `v0.3.0` work can optionally bypass `TRIANGLES` positions entirely when RT reflections are disabled to reclaim the full 512 MiB).

---

### Phase 5 — True PC Graphics Presets & Telemetry UX

Once Phase 3 & Phase 4 are validated:
1. **Launcher PC Presets Bar:** Let users pick high-level PC presets on top of `cekcokGG` without needing to learn Xbox console internals:
   - **`PC-Optimized` (Default, 6–12 GB)** — Series S base + all validated Phase 1–4 optimizations + Auto VRAM relief.
   - **`PC-High / Hybrid` (12–16 GB)** — Series X base + adaptive CPU/VRAM/DXCache guards + validated Phase 3/4 wins.
   - **`PC-Ultra` (16 GB+)** — Series X base + DLAA/Quality + generous `LARP_KEPT_MIPS_MB` (`1024–2048 MiB`).
   - *(Keep raw `Xbox Series S` and `Xbox Series X` available for purists & debugging.)*
2. **Built-In A/B Benchmark Mode (`cekcokgg bench` / CSV export):**
   - Lightweight frametime logger capturing **Median FPS, Mean FPS, 1% Low, 0.1% Low, CPU Frame Prep ms, Peak VRAM, and Auto-Drop triggers** into `logs/bench-<timestamp>.csv` so every future commit can be verified objectively before merging!

---

## 6. Visual Authenticity Matrix & Hard Guardrails (NEVER Violate)

These hard constraints were discovered during codebase auditing. Violating them causes crashes, visual corruption, or measurable FPS regressions:

| # | Guardrail | Why (Evidence in Codebase) |
|---|---|---|
| **1** | **NEVER disable `LARP_RT` (`rt = off`)** | GTA VI relies on hardware RTGI/reflections; disabling RT breaks indoor lighting and produces blown-out bloom (`launcher/src-tauri/src/process.rs:447`). |
| **2** | **NEVER disable `LARP_TITLE_DENOISERS`** | Causes red/salmon car-window reflection artifacts AND **16–34% GPU performance regressions** in reflective scenes (`apps/larp/src/run.rs:340-344`). |
| **3** | **NEVER strip Rockstar's art-direction post-FX by default** | `depth_of_field`, `vignette`, `aim_vignette`, `dark_edges`, `heat_haze`, and `timecycle_quality` stay **ON** by default in `pc-optimized` (opt-out only for user preference). |
| **4** | **NEVER allow Native / DLAA (`scale >= 0.98`) on a `0x60` (Series S) guest** | Title hard-asserts at `title+0x2219650` (`crates/larp-gpu/src/dlss.rs:144-157`, `crates/larp-hle/src/settings/menu.rs:147-155`). Always gate on `console::is_series_s_guest()`. |
| **5** | **NEVER omit or invent unknown `ConsoleMode` values** | Must remain `0x60` (Series S) or `0x64` (Series X) in `crates/larp-hle/src/modules/xsystem.rs`. |
| **6** | **NEVER leave ≥ 2 MiB unused in the back-buffer budget** | Title asserts at `title+0x247AF2D` (`apps/larp/src/hooks.rs:355-438`). Always keep `hooks::backbuffer_budget` + `ui_layout` intact. |
| **7** | **NEVER lower `g_mem_stream_pool_budget`** | Deadlocks required non-evictable loads (map, phone) and triggers tens of thousands of streaming retries/frame (`pager.rs:192-197`, `cardmem.rs:33-35`). Only adjust category budgets or `stream_band_choice`. |
| **8** | **NEVER call `SetResidencyPriority` on D3D12MA placed mip textures** | Placed resources forbid `SetResidencyPriority` and fail with `DXGI_ERROR_INVALID_CALL` (`0x887A0001`) (`mips.rs:1865-1868`). Only alias-pool heaps (`poolheap.rs:568`) may use it. |
| **9** | **NEVER force `LARP_RT_FAST_TRACE=all` on 6–8 GB GPUs** | Inflates static BLAS size **~1.47×** on NVIDIA, overflowing fixed title RT pools and leaving holes in RT shadows (`rt.rs:2918-2922`, upstream issue `#66`). Keep default `TlasOnly`. |
| **10** | **NEVER clamp `THREAD_PRIORITY_TIME_CRITICAL` or throttle `"D3D Background Thread"`** | Clamping `>= 15` causes audio crackling on 6C CPUs (`placement.rs:627-642`); throttling NVIDIA's compiler thread causes multi-second priority-inversion stalls (`pipeline/make.rs:1738-1742`). |
| **11** | **NEVER blindly enable `renderopt.rs` flags** | `LARP_OPT_RELEASE_HELD`, `LARP_VIEW_STRIPES`, `LARP_OPT_VIEW_MIRROR` benchmarked **-4.1 FPS slower** on Ryzen 5 7600 + RTX 3070 (`renderopt.rs:8-11`). |

---

## 7. Verification & A/B Benchmarking Protocol (For All Future PRs)

Before promoting any Phase 3 / Phase 4 / Phase 5 optimization into `pc-optimized`:

1. **Static & Unit Checks (Zero Warnings):**
   ```powershell
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   cd launcher; pnpm build; cd src-tauri; cargo clippy --all-targets -- -D warnings; cargo test
   ```
2. **Warm-Cache Back-to-Back Benchmark (Same Save, Same Path, Same Resolution & Upscaler):**
   - **Scene A — Prologue Cutscene (Deterministic):** Measures CPU prep + shader efficiency without traffic RNG.
   - **Scene B — Dense Open-World City (15 s warmup + 120 s run, 7,000+ draws):** Measures 1% lows, VRAM stability, streaming, and auto-texture-drop behavior.
   - **Scene C — Night / Interior / Water / Rain (Visual Parity Check):** Side-by-side screenshots against stock `series-s` to verify zero lighting, shadow, reflection, or art-direction regression.
3. **Acceptance Criteria:**
   - **≥ +3% gain** in Median FPS, 1% Low, CPU Frame Prep, or **≥ 150 MiB** Peak VRAM reduction,
   - **0 new crashes / 0 TDR resets** over a 30-minute session on 6–8 GB VRAM,
   - **Indistinguishable visual authenticity** in Scene C side-by-side comparison.
