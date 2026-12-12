![cekcokGG Banner](assets/banner.png)

# cekcokGG v0.4.3

> [!WARNING]
> **Experimental Project:** `cekcokGG` is an experimental fork of **VODKA** (`larp`) built around **aggressive pass/feature cuts and brutal RAM/VRAM optimizations** (`ultra-light`, `pascal-4gb`, `handheld`, DXIL shedding, working-set trims, DSP bypasses, and emergency DRS). Expect occasional visual trade-offs, hardware-specific quirks, or instability compared to stock upstream builds — use `--console balanced` / `--console series-x` if you prefer conservative defaults.

**cekcokGG** (`v0.4.3`) is a high-efficiency Windows x64 Xbox Series compatibility layer (forked from **VODKA** / `larp`) engineered for maximum frame rates, brutal RAM/VRAM efficiency, entry-level RTX & 4 GB non-DXR GPUs, Intel Arc 16 GB UMA handhelds, and flicker-free PC gameplay.

> **No game files included.** This repository and its release archives contain no original game files, game code, game assets, saves, caches, or proprietary SDK binaries. Supply your own copy of the Xbox Series title. This project is independent of the game's developer and publisher. Replacement HLSL shaders are written by hand or adapted from the layer's own translation output — see [`shaders/replace/README.md`](shaders/replace/README.md).

## What's New in v0.4.2

- **Audio Sync & Dropout Fix (`crates/larp-hle/src/modules/apu.rs`):** Expanded `LARP_AUDIO_LITE` APU Opus decoder pool from `1` thread to `2–3` high-priority threads (while keeping synchronous DSP convolution reverb bypass in `dsp.rs`), eliminating head-of-line queue stalls that caused audio dropouts and out-of-sync delayed playback.
- **Crisp Moving Asphalt & Road Surfaces (`crates/larp-gpu/src/vrs.rs`, `crates/larp-hle/src/settings.rs`):** Disabled motion-coarse VRS and restored `100%` `draw_scale` + `medium` `deepsurface` in `ultra-light` to eliminate moving asphalt pixelation.

## What's New in v0.4.1

- **Aiming / Zoom Anti-Stutter (`dstorage/inflate_cache.rs`):** 16-shard CLOCK zlib inflate cache reuses recently decoded texture payloads to eliminate recurring aiming/zoom frame spikes while keeping cekcokGG's DirectStorage RAM diet intact.
- **GPU Barrier Merge & Scoped RT UAV Barriers (`barriers.rs`, `rt.rs`):** OceanDrive global barrier merging (`LARP_BARRIER_MERGE`), scoped per-resource RT UAV barriers, `#2004` meshlet/BLAS NaN sanitization, and `#5484` deduped `rt::copied` barriers.
- **Post-Warmup DXIL Shedding & Low-RAM Pipeline Saves (`pipeline*.rs`):** Releases unneeded translated DXIL buffers after warmup (`LARP_SHED_DXIL=1`), streams pipeline cache files with 1 MiB buffers, and unlocks responsive first-menu input during startup compilation.
- **Fat LTO, Mimalloc Tuning, Thread Scheduling & DLSS Polish:** Default `lto = "fat"` release profile, Windows `mimalloc` purge/on-demand commit tuning, `ABOVE_NORMAL` relay priority (no MMCSS inversion), `heapfeed` spin backoff, `LARP_DLSS_KEEP_SR` (smooth RR↔SR cutscene switches), VRAM reclaim on mode change, and 16-pixel reflection tile alignment.

### Highlights from v0.4.0

- **Ultra-Light RAGE 9 Diet (New Default Profile — `--console ultra-light`):** Combines flicker-free **RTGI-Only + ChronoRT (`120 m` RTGI / `250 m` lean reflections)**, brutal RAM/VRAM cuts (`8/16 MiB` texheap blocks, `0/32 MiB` arena keep, `5 GB` VRAM cap, `0-byte` dropped-mip cache, continuous 30s DXCache trim), DX12 `SetResidencyPriority`, `LARP_AUDIO_LITE` convolution DSP bypass, Smart Hot-Set precompile (`LARP_HOT_PIPELINES=1`), crisp AMD RCAS sharpening (`0.6`), and **15 FPS Emergency DRS Rescue**.
- **PascalForge 4 GB / Zero-DXR (`--console pascal-4gb`):** 7 dedicated modular crates (`pascal-vram`, `pascal-mesh`, `pascal-gi`, `pascal-vrs-sw`, `pascal-scheduler`, `pascal-fg-offload`, `rage-diet`) delivering a `3.45 GB` VRAM budget, Zero-DXR Radiance Cascades GI fallback, BC7→BC1 transcoding, compute meshlet culling, and software stencil VRS. See the [Pascal 4 GB / Zero-DXR Architecture](docs/PASCAL_1050TI_ARCHITECTURE.md).
- **Intel Arc UMA Handheld Stability (`--console handheld`):** `1280×720` default resolution, `960 MiB` pager target, `8 MiB` texheap blocks, auto-disabled VRS & boot XeSS-FG watchdog protection, null-PS mesh PSO stream fix, and bounded **15s per-pipeline wait timeout** (`LARP_PIPELINE_WAIT_TIMEOUT_SECS`) so `igc-default64.dll` compiler hangs never freeze command-list threads.
- **Original cekcokGG Top Command Deck UI:** Completely redesigned Tauri Launcher layout (zero left sidebar — integrated `56px` Top Command Bar with horizontal glass pill navigation, full-width centered canvas, and floating bottom glass Command Dock) paired with Obsidian/Ember/Cyan F9/F10 in-game overlays.
- **CPU, Audio & Draw-Call Turbo:** Root-argument dirty cache (`LARP_ROOT_ARG_SKIP`), L1 `tablefill.rs` descriptor cache, 4-frame staggered compute decimation (`compute_throttle`), safe micro-geometry draw culling (`draw_cull`), `dstorage` worker/scratch RAM diet + `LARP_RAM_TRIM`, and two-stage **Fat LTO + PGO** build scripts.

See [`CHANGELOG.md`](CHANGELOG.md) for the complete `v0.4.2` release notes and full version history.

## Console Profiles

cekcokGG offers a unified 3-tier selector (**Low-End [Default]**, **Balanced**, **High**) in the F10 menu and GUI Launcher, plus full CLI profiles via `--console <profile>`:

| Profile | CLI Flag | Guest Base | Best For |
| --- | --- | --- | --- |
| **Low-End / Ultra-Light** *(Default)* | `--console ultra-light` | Series S (`0x60`) | Best FPS & lowest RAM/VRAM on RTX 20/30/40 (flicker-free RTGI-Only + ChronoRT + RAGE 9 Diet) |
| **Pascal 4 GB / Zero-DXR** | `--console pascal-4gb` | Series S (`0x60`) | 4 GB VRAM & non-DXR GPUs (PascalForge Zero-DXR stack) |
| **Handheld 720p (Intel Arc UMA)** | `--console handheld` | Series S (`0x60`) | Intel Arc Xe-LPG / 16 GB UMA handhelds (auto XeSS, VRS-off, bounded 15s PSO wait) |
| **Balanced / PC-Optimized** | `--console pc-optimized` | Series S (`0x60`) | Balanced visuals + adaptive PC tuning (Turbo, VelocityVRS, Hybrid RT Lite) |
| **Series S** | `--console series-s` | Series S (`0x60`) | Stock Series S console profile without adaptive diet |
| **High / Series X** | `--console series-x` | Series X | 12+ GB VRAM GPUs wanting higher console presets and Native/DLAA (`upscaler_mode = native`) |

## Key Environment Controls

| Variable | Values | Purpose |
| --- | --- | --- |
| `LARP_HOT_PIPELINES` | `1` / `0` | Smart Hot-Set startup precompile (default `1` in `ultra-light` / `pascal-4gb`) |
| `LARP_AUDIO_LITE` | `1` / `0` | Acoustic convolution DSP bypass & audio worker thread caps |
| `LARP_RESIDENCY_PRIORITY` | `1` / `0` | DX12 `SetResidencyPriority` & D3D12MA pool residency diet |
| `LARP_RAM_TRIM` | `1` / `0` | Gentle background process working-set & DirectStorage scratch trim |
| `LARP_ROOT_ARG_SKIP` | `auto` / `1` / `0` | Redundant `SetGraphicsRoot*` COM call elimination |
| `LARP_VRS` | `auto` / `foveated-aggressive` / `foveated` / `on` / `off` | VelocityVRS / Tier-2 Foveated VRS (auto-disabled on Intel Arc) |
| `LARP_RT_LITE` / `LARP_CHRONO_RT` | `1` / `0` | Hybrid RT Lite & ChronoRT `120 m` RTGI clamp |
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
  - **Intel Arc / Core Ultra UMA Handhelds** (supported via `--console handheld` with Intel XeSS).
  - **4 GB / Legacy GPUs** (experimental Zero-DXR path via `--console pascal-4gb`).
- **Direct3D 12 Agility SDK 1.620.2** & optional upscaler/input DLLs beside `cekcokgg.exe` — auto-downloaded before launch via `cekcokgg.exe`, the GUI Launcher, or `scripts/get-runtimes.ps1` (opt-out with `LARP_NO_AUTO_RUNTIMES=1`).

## Quick Start

### Standalone (GUI Launcher)

1. Download `cekcokgg-win64.zip` and `SHA256SUMS.txt` from the release (or build from source below), verify with `Get-FileHash -Algorithm SHA256 .\cekcokgg-win64.zip`, and extract outside your game directory.
2. Open `cekcokgg-launcher.exe` (requires Microsoft Edge WebView2) and point it to your game folder.
3. Run **PC Setup** to check pagefile/driver/GPU settings and install verified runtimes (D3D12, DLSS, Streamline, MFG-Unlocker, XeSS, FSR, SDL3).
4. Pick your profile (**Low-End [Default]**, **Balanced**, or **High**), optionally click **Prepare Shaders**, and click **Play**.

> **Mods:** Place trusted `.dll` / `.asi` mods in a `mods\` folder beside `cekcokgg.exe` (or set `LARP_MODS_DIR`; set `LARP_NO_MODS=1` to disable). `.asi` files beside `vicehook.dll` are left to ViceHook.

### Standalone (Command Line)

```powershell
.\scripts\get-runtimes.ps1 -Components D3D12,DLSS,Streamline,MFG,XeSS,FSR,SDL3
.\cekcokgg.exe run 'C:\Games\Grand Theft Auto VI\game\game_scarlett_master.exe' --execute
```

- **Default profile:** `--console ultra-light` (omit `--console` to use default).
- **Handheld (Intel Arc 16 GB UMA):**
  ```powershell
  .\cekcokgg.exe run 'C:\Games\Grand Theft Auto VI\game\game_scarlett_master.exe' --execute --console handheld --card-budget 4096
  ```
- **Pascal 4 GB / Zero-DXR:**
  ```powershell
  .\cekcokgg.exe run 'C:\Games\Grand Theft Auto VI\game\game_scarlett_master.exe' --execute --console pascal-4gb --card-budget 3532
  ```
- **Offline shader prewarm:** `.\cekcokgg.exe prepare-shaders 'C:\Games\Grand Theft Auto VI\game' --pipelines`
- **Inspect active paths:** `.\cekcokgg.exe config` (defaults to `%LOCALAPPDATA%\larp\data` and `%LOCALAPPDATA%\larp\cache`; override with `LARP_DATA_DIR` / `LARP_CACHE_DIR`).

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
| **`F10`** | Open in-game **cekcokGG v0.4** settings & live **Controls** rebind editor (resolution, profiles, upscaler/sharpener, HDR, post-processing, keybinds) |
| **`F5`** | Force On-Foot control context toggle |
| **`F6`** | Cursor lock / unlock |
| **`F7`** | First-Person View toggle |
| **`F8`** | Cycle vehicle camera auto-center (`auto` 1.5 s / `off` / `on`) |
| **`[` / `]`** | Adjust `AimSensitivity` live |
| **`Alt+Enter`** | Toggle Borderless Fullscreen / Windowed |

## Workspace Architecture

- `apps/larp/` — Main CLI/runtime entrypoint (`cekcokgg.exe`) and pre-flight runtime auto-downloader.
- `crates/larp-gpu/` — D3D12 translation layer, pipeline compiler/cache, VRS, DRS, RT/ChronoRT, XeSS/DLSS/FSR integration, and F9/F10 overlay renderer.
- `crates/larp-hle/` — Xbox Series HLE kernel/DirectStorage/Audio/GameInput/Settings & F10 menu.
- `crates/larp-shader/` — Xbox DXIL shader translation & rewriting.
- `crates/rage-diet/` — Multi-tier RAGE 9 pass pruner & surgery policies.
- `crates/pascal-{vram,mesh,gi,vrs-sw,scheduler,fg-offload}/` — Modular PascalForge 4 GB & Zero-DXR subsystems.
- `launcher/` — Tauri 2 + TypeScript + Vite GUI launcher (`cekcokgg-launcher.exe`).
- `docs/` — Deep-dive architecture guides ([Pascal 4 GB / Zero-DXR Architecture](docs/PASCAL_1050TI_ARCHITECTURE.md), [`PC_OPTIMIZED_ROADMAP.md`](docs/PC_OPTIMIZED_ROADMAP.md)).
- `scripts/` — Release packaging (`build-release.ps1`), Americas Launcher deployment (`deploy-americas.ps1`), and runtime fetcher (`get-runtimes.ps1`).

## License & Upstream Credits

- Forked from **VODKA** (by **skuza**) and upstream **`larp`**.
- Licensed under the terms in [`LICENSE`](LICENSE).
