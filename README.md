![cekcokGG Banner](assets/banner.png)

# cekcokGG v0.3.0 (forked from VODKA)

**cekcokGG** (`v0.3.0`) is a custom Windows x64 fork of **VODKA** (by **skuza**, forked from `larp`), an Xbox Series compatibility layer focused on maximum frame rates, low-VRAM/entry-RTX & Intel Arc 16 GB UMA handheld (MSI Claw) efficiency, adaptive PC stability, and smooth gameplay.

> **No game files included.** This repository and its release archives contain no original game files, game code, game assets, saves, caches, or proprietary SDK binaries. Supply your own copy of the Xbox Series title. This project is independent of the game's developer and publisher. Replacement HLSL shaders are written by hand or adapted from the layer's own translation output — see [`shaders/replace/README.md`](shaders/replace/README.md).

## Overview

- **High-throughput D3D12 runtime (`cekcokgg.exe`)** built with Fat LTO (`x86-64-v3` for portable ZIPs, or `-NativeCpu` for host-tuned local builds), Warm Pipeline Manifest (`warm-manifest-v1.bin`) for ~10 s warm launches, multi-threaded deferred command lists, async compute, and **PC-Optimized Mode** (`--console pc-optimized`).
- **v0.3.0 Highlights (Project MSI Claw, VelocityVRS, ChronoRT, UI Redesign & Auto-Runtimes):**
  - **Handheld 1080p Mode (`--console handheld`):** Full Intel Arc Xe-LPG / 16 GB UMA support (MSI Claw Ultra 5 135H) with UMA 128 MB bug fix, 16 GB memory diet, auto Intel XeSS Performance + XeSS-FG 2× + XeLL, and Layer 4 potato cuts with RTGI intact.
  - **VelocityVRS & ChronoRT (`LARP_CHRONO_RT`):** 3-tier motion-adaptive VRS++ (`2×4`/`4×2` outer corners) + zero-lock `sync_vrs()`, plus 23 tightened RT shaders & dynamic ChronoRT indoor-safe `120 m` RTGI clamp.
  - **AAA Engine Stack:** Native Async Compute restored on 8+ core CPUs, vectorized `Load4/Store4` `HEAP_SCATTER`, Reflex hardware FPS limiter, E-core background isolation, zero-alloc `dstorage`, `LARP_MAX_ANISO`, and exact `dx.viewIdState` + `PSV0`.
  - **Full cekcokGG UI Redesign, F10 Resolution & Pre-Flight Auto-Runtimes:** Obsidian/Ember/Cyan theme for F9/F10 & Launcher, `Resolution` inside F10, and automatic missing-runtime downloading across Americas Launcher, CLI, and GUI Launcher.
- **v0.2.2 Low-Usage, Slim-Cache & Max-FPS Breakthroughs:**
  - **Smart Hot-Set Pipeline Precompile (`LARP_HOT_PIPELINES`, default ON in `PC-Optimized`):** Precompiles all ~2,682 compute pipelines + only actually-drawn graphics pipelines (`hot-pipelines.txt`), skipping ~85,000+ unused cold permutations to slash startup compile time and pipeline disk cache by **>90%**.
  - **Turbo / Max-FPS Mode (`LARP_TURBO=1`, Default On in `PC-Optimized`):** Enabled by default under `PC-Optimized` (opt-out via the Launcher toggle or `LARP_TURBO=0`) — applies imperceptible RAGE visual cuts (`tree_tessellation_enabled = off`, `shadow_grass_shadows = off`, `draw_scale = 85%`, low volumetrics/hair/deepsurface/imposter/decal/particles) and automatically stacks **Hybrid RT Lite** + **Dynamic VRS++** for maximum FPS while keeping authentic hardware RTGI **ON** (zero indoor bloom bugs). Explicit `settings.ini` or `LARP_*` overrides always win.
  - **Dynamic VRS+ & Aggressive VRS++ (`LARP_VRS=auto|foveated-aggressive|foveated|on|off`):** Forwards RAGE's native Hardware VRS and layers a Tier-2 Foveated Shading Rate Image (`auto` enables **Dynamic VRS++** in Turbo mode with a `0.55`/`0.76` foveated profile, or **Dynamic VRS+** in non-Turbo `PC-Optimized` with `0.68`/`0.86`).
  - **Hybrid "RT Lite" (`LARP_RT_LITE=1`):** Tailored for entry-level RTX GPUs (RTX 2060 / 3050 6 GB) and auto-engaged by Turbo — keeps hardware RTGI **ON** (zero indoor bloom bugs) while shifting secondary RT shadows & reflections to RAGE's native raster/screen-space fallbacks (**+15–35% FPS**, **−300–600 MB VRAM**). Explicit `LARP_RT_LITE=0` opts out even in Turbo mode.
  - **RT Alpha-Test Cap & Visual-Safe RAGE Soft-Defaults:** Eliminates runaway `0xFFFF` alpha-test RT shadow traversal on foliage/fences and applies visual-safe RAGE engine micro-optimizations without overriding user `settings.ini` choices.
- **Upscaling & Frame Generation:** NVIDIA DLSS (with Ray Reconstruction & built-in **MFG-Unlocker** for native Streamline 2×–4× DLSS FG + Reflex on RTX 20/30/40/50), Intel XeSS 3.0.2 (SR & FG), AMD FidelityFX FSR, and HDR-safe AMD RCAS/CAS sharpening.
- **Display & Visuals:** Borderless Fullscreen default, HDR10, built-in **VI-Ultrawide** (21:9, 32:9, and 16:10 presets), and optional post-processing toggles (Motion Blur, Depth of Field, Vignette, Aim/Speed Vignette, Dark Screen Edges, Heat Haze).
- **GUI Launcher (`cekcokgg-launcher.exe`):** Tauri + WebView2 launcher with 1-click SHA-256-verified runtime downloads, **Turbo / Max-FPS**, **VRS / VRS++**, & **Hybrid RT Lite** controls, **PC Setup** diagnostics (pagefile, NVIDIA profile, GPU preference, LarpCity save import), 12-language UI, theme sync to in-game overlays, and `.dll`/`.asi` mod loading (`mods\`).

See [`CHANGELOG.md`](CHANGELOG.md) for the full v0.3.0 release notes and upstream VODKA history.

## Console Profiles & PC-Optimized Mode

cekcokGG supports three console profiles via `--console <profile>` (or **Console Profile** in the GUI launcher):

| Profile | CLI Flag | Guest Base | Best For |
| --- | --- | --- | --- |
| **PC-Optimized (cekcokGG)** *(Default)* | `--console pc-optimized` | Series S (`0x60`) | Most PCs, especially 6–10 GB VRAM GPUs and 4C/6C–8C+ CPUs |
| **Series S** | `--console series-s` | Series S (`0x60`) | Stock Series S console profile without PC-Optimized adaptive tuning |
| **Series X** | `--console series-x` | Series X | 12+ GB VRAM GPUs wanting higher console presets and Native/DLAA (`upscaler_mode = native`) |

### What PC-Optimized Mode (`--console pc-optimized`) Does

- **Turbo / Max-FPS Mode (`LARP_TURBO`, Default On in `PC-Optimized`):** Enabled by default under `pc-optimized` (opt-out via the Launcher's **Turbo / Max-FPS Mode** toggle or `LARP_TURBO=0`; opt-in on stock profiles via `LARP_TURBO=1`). Applies Layer 3 imperceptible RAGE visual cuts (tree tessellation & grass shadows off, `85%` draw scale, low volumetrics/hair/deepsurface/imposter/decal/particles) and automatically engages **Hybrid RT Lite** + **Dynamic VRS++** while keeping hardware RTGI **ON** and honoring every explicit `settings.ini` / `LARP_*` override.
- **Dynamic VRS+ / VRS++ & Native VRS forwarding (`LARP_VRS`):** Automatically enables Hardware Tier-2 Foveated Variable Rate Shading alongside RAGE's native VRS (`vrs_enabled = on`): **Dynamic VRS++ (`foveated-aggressive`)** when Turbo is active (`0.55` `1×1` focus ellipse, `0.55..0.76` `2×1`/`1×2` ring, `>0.76` `2×2` periphery) or **Dynamic VRS+ (`foveated`)** in non-Turbo `pc-optimized` (`0.68`/`0.86`).
- **Visual-safe RAGE engine soft-defaults (`LARP_PC_OPT_RAGE_TUNING`):** Trims hidden micro-costs (unclamped volumetrics, particle shadows, distant LOD light RT shadows, lens-flare resolve) whenever unset by the user, while always honoring explicit `settings.ini` overrides.
- **Hybrid "RT Lite" (`LARP_RT_LITE`):** Engaged automatically under Turbo (opt-out with `LARP_RT_LITE=0`), or toggled independently via the Launcher / `LARP_RT_LITE=1` — keeps authentic hardware RTGI ON while shifting heavy secondary RT shadows & reflections to raster/screen-space fallbacks and lowering the sparse RT positions cap to `256 MiB`.
- **Hardware-adaptive CPU threading (preserving RAGE async compute):** When `Subrender Workers` is set to **Auto** (`LARP_SUBRENDER_WORKERS` unset), `pc-optimized` automatically selects **5** command-recording threads on CPUs with `≤ 12` logical threads (leaving RAGE's native async compute intact and preventing 4C/6C CPU oversubscription) and **8** threads on CPUs with `≥ 13` logical threads. Setting `LARP_SUBRENDER_WORKERS` (`5–8`) explicitly always overrides Auto.
- **Tiered tight-VRAM shield:** Dynamically tightens memory headroom thresholds on 6–10 GB GPUs to prevent `0x887A0005` device resets and late-session VRAM exhaustion while leaving larger GPUs unconstrained.
- **Hysteresis auto texture-drop:** Instead of forcing a permanent static `-2 levels` texture downgrade on 6–8 GB cards, `pc-optimized` applies temporary texture mip relief only under sustained VRAM pressure and cleanly restores sharp textures once memory pressure recedes.
- **Continuous DXCache trimmer:** Periodically trims NVIDIA shader-cache working-set bloat during long sessions to sustain smooth frame times and 1% lows.
- **Visual authenticity guarantees:** Preserves original RTGI, lighting, reflections, and full-detail textures whenever headroom is available, while enforcing the Series S guest guard against unsupported Native/DLAA modes.

## Requirements

- **NVIDIA GeForce RTX GPU.** cekcokGG (like upstream VODKA) is built and tested on NVIDIA only. AMD and Intel GPUs are not supported; on AMD, use [LarpCity's AMD build](https://github.com/larpcity/larp/releases).
- **Windows 10 or 11 x64** and an **x86-64-v3 CPU** (AVX2).
- **Direct3D 12 GPU & driver** with Shader Model 6.6, Resource Binding Tier 3 (direct descriptor indexing), 32-lane wave support, and DXR for hardware ray tracing. See [Direct3D 12 descriptor indexing requirements](https://microsoft.github.io/DirectX-Specs/d3d/HLSL_SM_6_6_DynamicResources.html#device-capability).
- **Microsoft Direct3D 12 Agility SDK 1.620.2** beside `cekcokgg.exe` (installed automatically via the launcher or `scripts/get-runtimes.ps1`, alongside optional DLSS, Streamline, MFG-Unlocker, XeSS, FidelityFX, and SDL3).

## Quick Start

### Standalone (GUI Launcher)

1. Download `cekcokgg-win64.zip` and `SHA256SUMS.txt` from the same release (or build from source below). Verify the hash with `Get-FileHash -Algorithm SHA256 .\cekcokgg-win64.zip` and extract to a writable folder outside your game directory.
2. Keep `cekcokgg-launcher.exe` beside `cekcokgg.exe` and open it (requires Microsoft Edge WebView2).
3. Point the launcher to your game folder, run **PC Setup** to verify pagefile/driver/NVIDIA settings, and install the verified runtimes (D3D12, DLSS, Streamline, MFG-Unlocker, XeSS, FSR, SDL3).
4. Adjust graphics, upscaling/frame generation, Ultrawide/16:10, or keybinds, then click **Prepare Shaders** (optional offline prewarm) and **Play**.

> **Mods:** Place trusted `.dll` / `.asi` mods in a `mods\` folder beside `cekcokgg.exe` (or set `LARP_MODS_DIR`; set `LARP_NO_MODS=1` to disable). `.asi` files beside `vicehook.dll` are left to ViceHook.

### Standalone (Command Line)

Open PowerShell in the extracted release folder to download SHA-256-verified runtimes and launch directly:

```powershell
.\scripts\get-runtimes.ps1 -Components D3D12,DLSS,Streamline,MFG,XeSS,FSR,SDL3
$env:LARP_DLSS_PATH = Join-Path $PWD.Path 'dlss'
$env:LARP_STREAMLINE_DIR = Join-Path $PWD.Path 'streamline'
$env:LARP_MFG_UNLOCKER = Join-Path $PWD.Path 'mfg\MFGUnlocker.dll'
$env:LARP_FSR_PATH = Join-Path $PWD.Path 'fsr'
$env:LARP_RESOLUTION = '1920x1080'
$env:LARP_FRAME_RATE = '60'
# Optional v0.2.1 Turbo / VRS++ / RT Lite controls (Turbo is ON by default in pc-optimized):
# $env:LARP_TURBO = '0'                    # 1 (default in pc-optimized) | 0 (disable Turbo layer)
# $env:LARP_VRS = 'foveated-aggressive'    # auto (VRS++ in Turbo, VRS+ in PC-Opt) | foveated-aggressive | foveated | on | off
# $env:LARP_RT_LITE = '1'                  # auto-enabled in Turbo; set '0' to opt out or '1' to force
.\cekcokgg.exe run 'F:\Games\Xbox Series Title\game_scarlett_master.exe' --execute --console pc-optimized
```

*(Pass `--console pc-optimized` for the default cekcokGG adaptive profile, or `--console series-s` / `--console series-x` for stock console profiles.)*

- **Offline shader prewarm:** `.\cekcokgg.exe prepare-shaders 'F:\Games\Xbox Series Title' --pipelines`
- **Inspect active paths:** `.\cekcokgg.exe config` (defaults to `%LOCALAPPDATA%\larp\data` and `%LOCALAPPDATA%\larp\cache`; override with `LARP_DATA_DIR` and `LARP_CACHE_DIR`).
- **Native DLSS Frame Generation (`settings.ini`):**
  ```ini
  upscaler = dlss
  upscaler_mode = quality
  frame_generator = dlss
  frame_generation = 2x
  reflex = on
  ```
  `upscaler_mode` accepts `native` (DLAA, Series X only), `ultra quality`, `quality`, `balanced`, `performance`, or `ultra performance`. `frame_generator` also supports `xess` (Intel XeSS 3.0.2 FG) and `fsr`.

### Americas Launcher

To deploy a built `cekcokgg.exe` and `shader-replace\` directly into the Americas Launcher `cekcokgg` runner (`%LOCALAPPDATA%\AmericasLauncher\sources\cekcokgg\target\release`):

```powershell
# Deploy an existing build from dist\cekcokgg-win64 or target\*\release
.\scripts\deploy-americas.ps1

# Or compile a fresh x86-64-v3 release build first and deploy it
.\scripts\deploy-americas.ps1 -Build

# Or compile tuned for this exact host CPU (-C target-cpu=native) and deploy it
.\scripts\deploy-americas.ps1 -Build -NativeCpu
```

## Build from Source

### Prerequisites

- **Rust** via `rustup` (toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml))
- **Visual Studio Build Tools** with the C++ x64 workload and Windows SDK
- **x64 DirectX Shader Compiler (`dxc.exe`)** — auto-detected from `$env:DXC`, Windows Kits, `C:\VulkanSDK`, or `PATH`
- **Node.js**, **pnpm** (or `corepack`), and **WebView2** (for `cekcokgg-launcher.exe`)

### Build & Package

```powershell
.\scripts\build-release.ps1
```

This builds `cekcokgg.exe` with Fat LTO (`-C target-cpu=x86-64-v3`), compiles the replacement shaders, builds `cekcokgg-launcher.exe`, verifies matching build IDs across both binaries, and writes `dist\cekcokgg-win64\`, `dist\cekcokgg-win64.zip`, and `dist\SHA256SUMS.txt`.

Useful flags:
- `-TargetDir <path>` — override Cargo output directory (defaults to `$env:CARGO_TARGET_DIR` or `target\`).
- `-NativeCpu` — compile `cekcokgg.exe` with `-C target-cpu=native` instead of portable `x86-64-v3` to optimize for your exact local CPU microarchitecture & instruction set.
- `-SkipBuild` — repackage existing compatible release builds for the current commit.
- `-AllowDirty` — package a checkout with uncommitted changes (for local test builds).

## Controls & Overlays (F9 / F10)

cekcokGG includes native 1:1 raw mouse aiming, context-aware per-seat driving/boat/aircraft controls, surgical native RAGE actions (`H` headlights, `G` quick throw/detonate, `X` swap shoulder, `Ctrl` dive, `RMB` drive-by aim without braking, scroll-wheel weapon switching), and live auto-switching PC key-cap / PlayStation / Xbox button prompts.

> **Recommended in-game preset:** Set the game's controller scheme (**Pause → Settings → Controls**) to **`Classic`** so `Shift` = Sprint, `Ctrl` = Crouch, `Space` = Jump/Handbrake, `R` = Reload, `Q` = Cover, and PC key-cap prompts align out of the box.

### Live Hotkeys

| Key | Action |
| --- | --- |
| **`F9`** | Cycle performance HUD: **Off → Simple** (FPS, FG rate, frametime, 1% low) **→ Full** (frametime graph, GPU/CPU/busiest thread, RAM/VRAM, pipelines) **→ Off** (`LARP_PERF_OVERLAY=mini` starts in Simple mode) |
| **`F10`** | Open in-game settings & live **Controls** rebind editor (graphics, FPS cap, upscaler/sharpener, HDR, post-processing, keybinds) |
| **`F5`** | Force On-Foot control context toggle |
| **`F6`** | Cursor lock / unlock |
| **`F7`** | First-Person View toggle |
| **`F8`** | Cycle vehicle camera auto-center (`auto` 1.5 s / `off` / `on`) |
| **`[` / `]`** | Adjust `AimSensitivity` live |
| **`Alt+Enter`** | Toggle Borderless Fullscreen / Windowed |

## License & Upstream Credits

**cekcokGG** is licensed under **GPL-3.0-or-later**. Third-party sources retain their upstream notices. Any binary distribution must provide equivalent access to the complete corresponding source for that exact build at no additional charge, including build scripts, shader sources, and launcher sources. See [`LICENSE`](LICENSE) and [GPLv3 Section 6](https://www.gnu.org/licenses/gpl-3.0.html#section6).

cekcokGG builds directly on the work of the following upstream projects and contributors:

- **VODKA**, by **skuza** and contributors — the direct upstream project for cekcokGG (performance optimizations, launcher, PC Setup, Streamline/XeSS integration, and stability fixes). [VODKA on Fluxer](https://fluxer.gg/KWtkSeP9) · [Support skuza on Ko-fi](https://ko-fi.com/skuza)
- **VIctory**, by Marvisak and contributors — original Xbox Series compatibility layer. [VIctory](https://github.com/Marvisak/VIctory)
- **XCL**, by ivall and contributors — reference for title behavior whose fixes were implemented in VIctory's codebase. [XCL](https://github.com/ivall/xcl)
- **Darner**, by TrustNo1 and contributors — mouse and keyboard bindings, 1:1 mouse look, map/menu hooks, and post-processing shader/hook toggles (`depth_of_field`, `vignette`, `aim_vignette`, `dark_edges`, originally by way of VIda and ZiZc3's VI-Patch). [Darner](https://git.gtahub.st/TrustNo1/Darner)
- **larp (CNF build)** and its contributors — direct source lineage for VODKA. [CNF-larp-GTA-6](https://github.com/roystonfernz21/CNF-larp-GTA-6)
- **Upstream `larpcity/larp`** contributors (GPL-3.0-or-later) — warm pipeline manifest, live button prompts, DualSense haptics/triggers, shader/DXR/CPU/GPU stability fixes, and dozens of ported PRs. [larpcity/larp](https://github.com/larpcity/larp)
- **Community Enhanced larp** (`gamingwithhomie/larp`) — save recovery, indirect-record validation, BC7 dictionary decoding, GPU buffer sync, upload deduplication, and screen-effect wiring. [gamingwithhomie/larp](https://github.com/gamingwithhomie/larp)
- **VI-Ultrawide**, by **outcome** — built-in ultrawide and arbitrary/16:10 resolution support with scaled HUD (`v0.1.9`, `crates/larp-ultrawide`). [outcome/VI-Ultrawide](https://github.com/outcome/VI-Ultrawide)
- **Universal MFG-Unlocker** (`dashdogy/MFG-Unlocker`) — downloaded on demand with pinned SHA-256 verification to unlock native Streamline DLSS Frame Generation on RTX 20/30/40 GPUs. [dashdogy/MFG-Unlocker](https://github.com/dashdogy/MFG-Unlocker)
- **OceanDrive**, by SpaYco and contributors (GPL-3.0) — async PSO compilation, slow PSO stall diagnostics, Series S native TAAU fallback, and NVIDIA shader-heap profile setup. [OceanDrive](https://oceanport.site/SpaYco/OceanDrive)
- **GIMZZY** (`GimzzyLarpSrcV3.0.0`, GPL-3.0-or-later) — audio crackling fix suite, NVIDIA DXCache working-set trimmer, RAM/VRAM leak fixes, GPU overlap/RT improvements, and `larp-shader` passes.
- **DropItLikeItsHot** (`RicerBoy/DropItLikeItsHot`), **MiniXS** (`Androtim/MiniXS`), and **Boxon** (`CaullenOmdahl/Boxon`) (GPL-3.0-or-later) — `LARP_FILLED_LEVELS`, descriptor remake fixes, 64-way address-striped `watch.rs`, hybrid `frame.rs` spin-sleep, and dynamic MMCSS worker boost.
