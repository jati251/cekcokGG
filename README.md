![cekcokGG Banner](assets/banner.png)

# cekcokGG v0.5.0

> [!WARNING]
> **Experimental Project:** `cekcokGG` is an experimental fork of **VODKA** (`larp`) built around **aggressive performance & RAM/VRAM optimizations** (`Low`, `Balanced`, `High` profiles, hardware VRS, DXIL shedding, and DSP bypasses). Expect occasional visual trade-offs or hardware-specific quirks compared to stock upstream builds — `Balanced` is the default.

**cekcokGG** (`v0.5.0`) is a high-efficiency Windows x64 Xbox Series compatibility layer (forked from **VODKA** / `larp`) engineered for maximum frame rates, brutal RAM/VRAM efficiency, entry-level RTX & 4 GB non-DXR GPUs, Intel Arc 16 GB UMA handhelds, and flicker-free PC gameplay.

> **No game files included.** This repository and its release archives contain no original game files, game code, game assets, saves, caches, or proprietary SDK binaries. Supply your own copy of the Xbox Series title. This project is independent of the game's developer and publisher. Replacement HLSL shaders are written by hand or adapted from the layer's own translation output — see [`shaders/replace/README.md`](shaders/replace/README.md).

## What's New in v0.5.0

- **Clean 3-Tier Performance Profiles (`low`, `balanced` [Default], `high`):** Unified labels (`Low`, `Balanced`, `High`) across F9 HUD, F10 menu, GUI Launcher, CLI, and `settings.ini`. Changing profile automatically applies each tier's default upscaler mode (`performance` 50% / `balanced` 58% / `quality` 67%) when `upscaler_mode = default`.
- **`Low (Experimental)` Built on Balanced's Healthy Foundation:** Disabled destructive desktop defaults proven to hurt FPS or visuals in live testing (`LARP_RAM_TRIM` working-set eviction that cost `-19 FPS`, `LARP_RTGI_ONLY`, `LARP_RT_LITE`, `HyperDRS` auto-on, Foveated `VRS+`, `LARP_ENABLE_NATIVE_GFX`, and tiny `32 MB` pager / `8 MiB` texheap pools). `Low` now keeps native content-aware RAGE VRS, a safe `medium` denoiser floor (`ssro_sample_count = 4`), plus safe `0.65x` tree imposters and `32`-tri non-opaque BVH micro-prop filtering.
- **Storage Isolation, DXGI VRAM Budget Events & Cleanup:** Unified launcher & game storage in `%LOCALAPPDATA%\cekcokgg\`, added event-driven DXGI VRAM budget notifications + `mips::force_trim()`, `dstorage` anti-pollution `inflate_cache` filter, `codegen-units = 1`, removed 7 unused `pascal-*`/`rage-diet` crates + `draw_cull.rs`, and documented all known traps in [`docs/THINGS_THAT_DONT_WORK.md`](docs/THINGS_THAT_DONT_WORK.md).

See [`CHANGELOG.md`](CHANGELOG.md) for the full version history.

## Console Profiles

cekcokGG offers a unified **3-tier selector** (**Low**, **Balanced [Default]**, **High**) across the F9 HUD, F10 menu, GUI Launcher, `settings.ini` (`performance_profile`), `LARP_PROFILE`, and `--console <profile>`. With `upscaler_mode = default`, each tier also picks its own render scale:

| Tier | CLI Flag | Default Upscale | What It Does |
| --- | --- | --- | --- |
| **Low** *(Experimental)* | `--console low` | Performance (50%) | Clean lightweight cuts (`85%` draw scale, `50%` crowd/traffic, `low` volumetrics/water/hair/tessellation, `post-FX` off, `0.65x` tree imposters, `32`-tri non-opaque BVH filter) on Balanced's healthy foundation (Native VRS ON, safe `medium` denoiser floor) |
| **Balanced** *(Default)* | `--console balanced` | Balanced (58%) | Smooth 50–60+ FPS with crisp `medium` visuals, `75%` density, Native RAGE VRS, zero visual artifacts |
| **High** | `--console high` | Quality (67%) | 1:1 Xbox Series X console visuals (`100%` draw/density, `high` RT/GI/volumetrics) |

Explicit settings in F10 / `settings.ini` always win over tier defaults. Low-VRAM (`<= 4.5 GB`), non-DXR, and Intel Arc UMA GPUs are handled automatically in the background without extra profile clutter.

> [!NOTE]
> All empirically proven visual/FPS traps (`LARP_RAM_TRIM`, `LARP_RTGI_ONLY`, Foveated `VRS+`, `ssro_sample_count = 1`, etc.) are tracked in [`docs/THINGS_THAT_DONT_WORK.md`](docs/THINGS_THAT_DONT_WORK.md).

## Key Environment Controls

| Variable | Values | Purpose |
| --- | --- | --- |
| `LARP_PROFILE` | `super-low` / `low` / `balanced` / `high` | Pick the performance tier without touching `settings.ini` |
| `LARP_DRS` | unset / `<fps>` / `off` | Closed-loop HyperDRS (default OFF on desktop; opt-in via `LARP_DRS=<fps>`) |
| `LARP_INTERLEAVED_PHASES` | `off` / `smart` / `safe` / `all` / `super-low` | Off-screen RenderPhase cadence (auto `super-low` on the Super Low tier) |
| `LARP_IMPOSTER_SCALE` | `0.35`–`2.0` | Tree imposter switch distance scale |
| `LARP_BVH_MICRO_FILTER` | `0`–`256` | Min triangles for non-opaque RT BVH geometry |
| `LARP_ENABLE_NATIVE_GFX` | `1` / `0` | Native DXIL graphics shader replacements |
| `LARP_TUNABLE_OVERRIDES` / `LARP_TUNABLE_LOG` | `hash=value,...` / `1` | RAGE 9 float tunable overrides & logging |
| `LARP_HOT_PIPELINES` | `1` / `0` | Smart Hot-Set startup precompile (default `1` on `Low`) |
| `LARP_AUDIO_LITE` | `1` / `0` | Acoustic convolution DSP bypass & audio worker thread caps |
| `LARP_RESIDENCY_PRIORITY` | `1` / `0` | DX12 `SetResidencyPriority` & D3D12MA pool residency diet |
| `LARP_RAM_TRIM` | `1` / `0` | Gentle background process working-set & DirectStorage scratch trim |
| `LARP_ROOT_ARG_SKIP` | `1` / `0` | Redundant `SetGraphicsRoot*` elimination (opt-in; default OFF, see known traps) |
| `LARP_VRS` | `auto` / `foveated-aggressive` / `foveated` / `on` / `off` | Auto: native content-aware RAGE VRS across `Low`, `Balanced`, and `High` (off on Intel Arc) |
| `LARP_RT_LITE` / `LARP_CHRONO_RT` | `1` / `0` | Opt-in Hybrid RT Lite & ChronoRT |
| `LARP_NO_RT_LIGHTWEIGHT` | `1` / `0` | Zero-RT Lightweight mode (24 zero-ray shaders + BVH skip) |
| `LARP_PIPELINE_WAIT_TIMEOUT_SECS` | `15` (Intel) / `0` (off) | Per-pipeline wait cap to prevent Intel `igc-default64.dll` compile deadlocks |
| `LARP_WAIT_PIPELINES` | `1` / `0` | Force wait vs non-blocking pipeline fallback on draw/dispatch |
| `LARP_PERF_OVERLAY` | `0` / `mini` / `1` | Start with F9 performance HUD Off, Simple, or Full |
| `LARP_OVERLAY_THEME` | `cekcok` / `vice` / `ember` / `obsidian` / `paper` / `zinc` / `chalk` / `ink` | Override in-game F9/F10 overlay palette |

## Requirements

- **Windows 10 or 11 x64** and an **x86-64-v3 CPU** (AVX2).
- **Direct3D 12 GPU & driver** with Shader Model 6.6 & Resource Binding Tier 3:
  - **NVIDIA GeForce RTX 20/30/40/50** (full DLSS SR/RR/FG, Reflex, hardware RTGI/ChronoRT).
  - **AMD Radeon RX 6000/7000/9000 & Ryzen Z1/Z2 APUs** (auto AMD FSR 3.1/4 + FSR Frame Generation).
  - **Intel Arc / Core Ultra UMA Handhelds** (auto-configured with Intel XeSS).
  - **4 GB / Legacy GPUs** (automatic low-VRAM / non-DXR fallback).
- **Direct3D 12 Agility SDK 1.620.2** & optional upscaler/input DLLs beside `cekcokgg.exe` — auto-downloaded before launch via `cekcokgg.exe`, the GUI Launcher, or `scripts/get-runtimes.ps1` (opt-out with `LARP_NO_AUTO_RUNTIMES=1`).

## Quick Start

### Standalone (GUI Launcher)

1. Download `cekcokgg-win64.zip` and `SHA256SUMS.txt` from the release (or build from source below), verify with `Get-FileHash -Algorithm SHA256 .\cekcokgg-win64.zip`, and extract outside your game directory.
2. Open `cekcokgg-launcher.exe` (requires Microsoft Edge WebView2) and point it to your game folder.
3. Run **PC Setup** to check pagefile/driver/GPU settings and install verified runtimes (D3D12, DLSS, Streamline, MFG-Unlocker, XeSS, FSR, SDL3).
4. Pick your profile (**Low**, **Balanced [Default]**, or **High**), optionally click **Prepare Shaders**, and click **Play**. Saves and settings live in `%LOCALAPPDATA%\cekcokgg\data` (shared by the launcher and `cekcokgg.exe`); existing LarpCity saves can be imported from the Setup tab.

> **Mods:** Place trusted `.dll` / `.asi` mods in a `mods\` folder beside `cekcokgg.exe` (or set `LARP_MODS_DIR`; set `LARP_NO_MODS=1` to disable). `.asi` files beside `vicehook.dll` are left to ViceHook.

### Standalone (Command Line)

```powershell
.\scripts\get-runtimes.ps1 -Components D3D12,DLSS,Streamline,MFG,XeSS,FSR,SDL3
.\cekcokgg.exe run 'C:\Games\Grand Theft Auto VI\game\game_scarlett_master.exe' --execute
```

- **Default profile:** `--console balanced` (omit `--console` to use default; follows `LARP_PROFILE` / `performance_profile` when set).
- **Experimental Low:** `--console low`.
- **High (1:1 Console):** `--console high`.
- **Offline shader prewarm:** `.\cekcokgg.exe prepare-shaders 'C:\Games\Grand Theft Auto VI\game' --pipelines`
- **Inspect active paths:** `.\cekcokgg.exe config` (defaults to `%LOCALAPPDATA%\cekcokgg\data` and `%LOCALAPPDATA%\cekcokgg\cache`; override with `LARP_DATA_DIR` / `LARP_CACHE_DIR`).

### Americas Launcher / Shortcut Deploy

Deploy `cekcokgg.exe` and `shader-replace\` directly into the Americas Launcher runner slot (`%LOCALAPPDATA%\AmericasLauncher\sources\custom\target\release`):

```powershell
# Compile fresh x86-64-v3 release and deploy
.\scripts\deploy-americas.ps1 -Build

# Host-tuned local build (-C target-cpu=native)
.\scripts\deploy-americas.ps1 -Build -NativeCpu

# Two-stage Fat LTO + PGO build
.\scripts\deploy-americas.ps1 -PgoGenerate -NativeCpu
# ...play a short gameplay session...
.\scripts\deploy-americas.ps1 -PgoUse target\pgo-data -NativeCpu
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

Produces `dist\cekcokgg-win64\`, `dist\cekcokgg-win64.zip`, and `dist\SHA256SUMS.txt` with Fat LTO (`-C target-cpu=x86-64-v3`), compiled replacement shaders, and `cekcokgg-launcher.exe`. Supports `-NativeCpu`, `-PgoGenerate`, `-PgoUse <path>`, `-TargetDir <path>`, `-SkipBuild`, and `-AllowDirty`.

## Controls & Overlays (F9 / F10)

cekcokGG includes native 1:1 raw mouse aiming, context-aware per-seat driving/boat/aircraft controls, surgical native RAGE actions (`H` headlights, `G` quick throw/detonate, `X` swap shoulder, `Ctrl` dive, `RMB` drive-by aim without braking, scroll-wheel weapon switching), and live auto-switching PC key-cap / PlayStation / Xbox button prompts.

> **Recommended in-game preset:** Set **Pause → Settings → Controls** to **`Classic`** so `Shift` = Sprint, `Ctrl` = Crouch, `Space` = Jump/Handbrake, `R` = Reload, `Q` = Cover, and PC key-cap prompts align out of the box.

| Key | Action |
| --- | --- |
| **`F9`** | Cycle performance HUD: **Off → Simple** (FPS, FG rate, frametime, 1% low) **→ Full** (frametime graph, GPU/CPU/busiest thread, RAM/VRAM pools, pipelines) **→ Off** |
| **`F10`** | Open in-game **cekcokGG v0.5** settings & live **Controls** rebind editor (resolution, profiles, upscaler/sharpener, HDR, post-processing, keybinds) |
| **`F5`** | Force On-Foot control context toggle |
| **`F6`** | Cursor lock / unlock |
| **`F7`** | First-Person View toggle |
| **`F8`** | Cycle vehicle camera auto-center (`auto` 1.5 s / `off` / `on`) |
| **`[` / `]`** | Adjust `AimSensitivity` live |
| **`Alt+Enter`** | Toggle Borderless Fullscreen / Windowed |

## Workspace Architecture

```mermaid
flowchart LR
    L["launcher (Tauri)"] -->|"--console tier"| A["apps/larp (cekcokgg.exe)"]
    A -->|"profile + Super Low flag"| C["larp-gpu console"]
    A --> H["hooks: RenderPhase, Tunables, Imposter, BVH"]
    A --> S["larp-hle settings: 4-tier soft defaults"]
    S --> G["RAGE 9 settings block"]
    C --> V["VRS / HyperDRS / RT TLAS / native DXIL"]
```

- `apps/larp/` — CLI/runtime entrypoint (`cekcokgg.exe`): profile resolution (`run.rs`), retail-binary hooks (`hooks.rs`: RenderPhase pruner, RAGE 9 tunables, tree imposters; `pieces.rs`: BVH geometry filter), weather/time-of-day, runtime auto-downloader.
- `crates/larp-gpu/` — D3D12 translation layer: console/tier state (`console.rs`), pipelines & cache, VRS, HyperDRS, RT/TLAS culling, DXGI VRAM budget events (`cardmem.rs`, `mips.rs`), vendor-aware queues, DLSS/FSR/XeSS, native shader replacement, F9/F10 overlay.
- `crates/larp-hle/` — Xbox Series HLE: kernel, DirectStorage (+ anti-pollution inflate cache), audio, GameInput, and the 4-tier settings engine (`settings.rs`) with F10 menu.
- `crates/larp-game/` — Title-specific tables: hook offsets, settings catalog (RAGE 9 field offsets & valid choices).
- `crates/larp-shader/` — Xbox shader translation to DXIL & bitcode optimizer.
- `crates/larp-core/` — Shared config (data/cache paths), logging, policies.
- `launcher/` — Tauri 2 + TypeScript + Vite GUI launcher (`cekcokgg-launcher.exe`).
- `shaders/replace/` — Hand-written replacement HLSL (compiled to `shader-replace\*.dxil`).
- `docs/` — Guides & audits: [`THINGS_THAT_DONT_WORK.md`](docs/THINGS_THAT_DONT_WORK.md), [`SERIES_S_CALLERS_AUDIT.md`](docs/SERIES_S_CALLERS_AUDIT.md), [`PC_OPTIMIZED_ROADMAP.md`](docs/PC_OPTIMIZED_ROADMAP.md).
- `scripts/` — Release packaging (`build-release.ps1`), Americas Launcher deployment (`deploy-americas.ps1`), and runtime fetcher (`get-runtimes.ps1`).

## License & Upstream Credits

- Forked from **VODKA** (by **skuza**) and upstream **`larp`**.
- Licensed under the terms in [`LICENSE`](LICENSE).
