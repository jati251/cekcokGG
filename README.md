<div align="center">

![cekcokGG Banner](assets/banner.png)

# cekcokGG `v0.6.2`

**High-efficiency Windows x64 Xbox Series compatibility layer** (forked from **VODKA** / `larp`) engineered for maximum frame rates, brutal RAM/VRAM efficiency, NVIDIA RTX, AMD Radeon, Intel Arc UMA handhelds, experimental Linux (Proton/Wine), and built-in Bahasa Indonesia (`id-ID`) localization.

[![Version](https://img.shields.io/badge/version-v0.6.2-6366f1?style=flat-square)](CHANGELOG.md)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64%20%7C%20Linux%20(Proton%2FWine)-0ea5e9?style=flat-square)](#requirements)
[![GPU](https://img.shields.io/badge/GPU-NVIDIA%20%7C%20AMD%20Radeon%20%7C%20Intel%20Arc-10b981?style=flat-square)](#requirements)
[![Localization](https://img.shields.io/badge/id--ID-566%2C857%20entries-f59e0b?style=flat-square)](lang/id-ID)
[![License](https://img.shields.io/badge/license-see%20LICENSE-64748b?style=flat-square)](LICENSE)

---

### Navigation

[**What's New**](#whats-new-in-v062) &nbsp;·&nbsp;
[**Profiles**](#console-profiles) &nbsp;·&nbsp;
[**Requirements**](#requirements) &nbsp;·&nbsp;
[**Setup Guide**](#how-to-setup-properly) &nbsp;·&nbsp;
[**Linux**](#4-option-d--linux-experimental) &nbsp;·&nbsp;
[**Controls (F9/F10)**](#controls--overlays-f9--f10) &nbsp;·&nbsp;
[**Env Controls**](#key-environment-controls) &nbsp;·&nbsp;
[**Build**](#build-from-source) &nbsp;·&nbsp;
[**Architecture**](#workspace-architecture) &nbsp;·&nbsp;
[**Changelog**](CHANGELOG.md)

</div>

---

> [!WARNING]
> **Experimental Project:** `cekcokGG` is an experimental fork of **VODKA** (`larp`) built around **aggressive PC performance & RAM/VRAM optimizations** (`Low`, `Xbox S`, `Xbox X` profiles, hardware VRS, DXIL shedding, RT/shader optimizations, and Indonesian localization mod). `Xbox S` is the default.

> [!IMPORTANT]
> **No game files included.** This repository and its release archives contain no original game files, game code, game assets, saves, caches, or proprietary SDK binaries. Supply your own copy of the Xbox Series title. This project is independent of the game's developer and publisher. Replacement HLSL shaders are written by hand or adapted from the layer's own translation output — see [`shaders/replace/README.md`](shaders/replace/README.md).

---

## What's New in v0.6.2

- **AMD Radeon & Experimental Linux Support (Ported from VODKA v0.7.0–v0.7.1):**
  - Added AMD Radeon shader/pipeline policies (`LARP_PLAIN_INTS`, `LARP_COHERENT_VIEWS`, `LARP_BVH_FENCES`, `LARP_HEAP_FIRST_LANE`, `LARP_NO_LIVE_QUADS`, `LARP_KILLS_GO_ON`, `LARP_AMD_FAST_FP`, `LARP_CLASSIFIER_UINT`, `LARP_HEAP_NONUNIFORM`, RDNA 2 / RX 9000 car glass prepass skip, `amdxc64.dll` SEH compiler guard, Wave64→Wave32 fallback, and Wave64 Proton/Wine facial animation shader).
  - Added the Linux Python/Tk desktop launcher, Proton/Wine CLI wrappers in [`linux/`](linux/README.md), and `--prepare-mode` (`full` / `balanced` / `fast`).
- **Massive Indonesian (`id-ID`) Localization Expansion (`566,857` Entries):** Hooked `CTextObject::SetResolvedText` (`0x00C3FA80`) for Help Tips & action prompts and expanded [`lang/id-ID/`](lang/id-ID) to 86 modular files (`566,857` total entries across `story000` & `story_extra`).
- **Engine, Shader, FSR & Launcher Polish:** Added `LARP_TEXTURE_AT_CACHE`, `LARP_RECORD_PRIORITY`, `fog_tile_bounds`, `fold_scaled_integer_guards`, `share_view_shift_bounds`, FSR reset tracking, and updated Launcher setup/UI.
- **Core Foundation (`v0.6.0–v0.6.1`):** 3-tier console profiles (`Low` / `Xbox S` / `Xbox X`), 4-phase engine/RT/shader surge (`106k → 8k` warm startup pipelines), redesigned Launcher Home & F9/F10 overlay, and GTA VI internals documentation in [`docs/game/`](docs/game/README.md).

See [`CHANGELOG.md`](CHANGELOG.md) for the full version history. &nbsp;|&nbsp; [↑ Top](#cekcokgg-v062)

---

## Console Profiles

cekcokGG offers a unified **3-tier selector** (**Low**, **Xbox S [Default]**, **Xbox X**) across the F9 HUD, F10 menu, GUI Launcher, `settings.ini` (`performance_profile`), `LARP_PROFILE`, and `--console <profile>`:

| Tier | CLI Flag | Default Upscale | What It Does |
| --- | --- | --- | --- |
| **Low** | `--console low` | Performance (50%) | Lightweight RAGE 9 cuts (`85%` draw scale, `50%` crowd/traffic, `low` BVH/RT shadows/volumetrics/water/hair/tessellation, `0.65x` tree imposters, Turbo ON) for constrained GPUs |
| **Xbox S** *(Default)* | `--console xbox-s` | Balanced (58%) | 100% original Xbox Series S visual defaults paired with core PC engine/VRAM/RT optimizations |
| **Xbox X** | `--console xbox-x` | Quality (67%) | 100% original Xbox Series X visual defaults paired with core PC engine/VRAM/RT optimizations |

Explicit settings in F10 / `settings.ini` always win over tier defaults. Low-VRAM (`<= 4.5 GB`), non-DXR, and Intel Arc UMA GPUs are handled automatically in the background without extra profile clutter.

> [!NOTE]
> All empirically proven visual/FPS traps (`LARP_RAM_TRIM`, `LARP_RTGI_ONLY`, Foveated `VRS+`, `ssro_sample_count = 1`, etc.) are tracked in [`docs/THINGS_THAT_DONT_WORK.md`](docs/THINGS_THAT_DONT_WORK.md).

[↑ Top](#cekcokgg-v062)

---

## Requirements

- **OS:** Windows 10 or 11 x64 *(or experimental x86-64 Linux via Proton / Wine + vkd3d-proton — see [`linux/README.md`](linux/README.md))*.
- **CPU:** **x86-64-v3** (AVX2).
- **GPU & Driver:** Direct3D 12 with Shader Model 6.6 & Resource Binding Tier 3:
  - **NVIDIA GeForce RTX 20/30/40/50** — full DLSS SR/RR/FG, Reflex, hardware RTGI/ChronoRT.
  - **AMD Radeon RX 6000/7000/9000 & Ryzen Z1/Z2 APUs** — auto AMD FSR 3.1/4 + FSR Frame Generation + Radeon shader/compiler guards.
  - **Intel Arc / Core Ultra UMA Handhelds** — auto-configured with Intel XeSS.
  - **4 GB / Legacy GPUs** — automatic low-VRAM / non-DXR fallback.
- **Runtimes:** Direct3D 12 Agility SDK `1.620.2` & optional upscaler/input DLLs beside `cekcokgg.exe` — auto-downloaded before launch via `cekcokgg.exe`, the GUI Launcher, or `scripts/get-runtimes.ps1` (opt-out with `LARP_NO_AUTO_RUNTIMES=1`).

[↑ Top](#cekcokgg-v062)

---

## How to Setup Properly

### 1. Extract & Prepare Folder

1. Download `cekcokgg-win64.zip` and `SHA256SUMS.txt` from the release (or [build from source](#build-from-source)).
2. Verify the archive hash in PowerShell:
   ```powershell
   Get-FileHash -Algorithm SHA256 .\cekcokgg-win64.zip
   ```
3. Extract `cekcokgg-win64.zip` to a **dedicated folder outside your game directory** (e.g. `C:\Games\cekcokGG\`). **Never** extract directly into your GTA VI game folder or overwrite original game files.
4. Make sure the extracted folder keeps `shader-replace\`, `lang\id-ID\`, and `scripts\get-runtimes.ps1` alongside `cekcokgg.exe` and `cekcokgg-launcher.exe`.

### 2. Option A — GUI Launcher (`cekcokgg-launcher.exe`, Recommended)

1. Open `cekcokgg-launcher.exe`.
2. In **First-Time Setup** (or **Settings**), select your game folder containing `game_scarlett_master.exe` (for example `C:\Games\Grand Theft Auto VI\game`).
3. Open the **Setup** tab (**PC Setup**) and fix any flagged items (such as Windows pagefile / virtual memory size or GPU driver checks).
4. Open **Runtimes** (or use **PC Setup**) to download and verify required DLLs beside `cekcokgg.exe`:
   - **D3D12 Agility SDK (`1.620.2`)** *(required)*
   - **SDL3** *(input)*
   - **Upscalers / Frame Gen:** **DLSS** / **Streamline** / **MFG** (NVIDIA RTX), **FSR** (AMD Radeon), or **XeSS** (Intel Arc)
5. Pick your **Game Language** (`English` or `Bahasa Indonesia (Mod)` powered by `lang\id-ID\*.json`).
   > [!NOTE]
   > **Launcher-only feature:** Game Language selection (`Bahasa Indonesia (Mod)` / `id-ID`) **only works when launching through `cekcokgg-launcher.exe`** (it is not active when running `cekcokgg.exe` directly from CLI or Americas Launcher).
6. Pick your **Console Profile** (`Low`, `Xbox S` *(Default)*, or `Xbox X`).
7. *(Optional, recommended before first play)* Click **Prepare Shaders** to pre-translate/compile shaders and minimize in-game stutter.
8. Click **Play**.

### 3. Option B — Command Line (`cekcokgg.exe`)

1. Install the verified runtime DLLs into the build folder:
   ```powershell
   .\scripts\get-runtimes.ps1 -Components D3D12,DLSS,Streamline,MFG,XeSS,FSR,SDL3
   ```
   *(If skipped, `cekcokgg.exe` auto-downloads missing runtimes before launch unless `LARP_NO_AUTO_RUNTIMES=1` is set.)*
2. *(Optional)* Pre-warm shaders offline:
   ```powershell
   .\cekcokgg.exe prepare-shaders 'C:\Games\Grand Theft Auto VI\game' --pipelines
   ```
3. Launch the game:
   ```powershell
   .\cekcokgg.exe run 'C:\Games\Grand Theft Auto VI\game\game_scarlett_master.exe' --execute
   ```
   - **Profiles:** `--console low`, `--console xbox-s` *(default)*, `--console xbox-x` (or set `LARP_PROFILE`).
   - **Inspect active paths:** `.\cekcokgg.exe config`
   - **Language note:** `Bahasa Indonesia (Mod)` (`id-ID`) **only works when launched via `cekcokgg-launcher.exe`**.

### 4. Option C — Americas Launcher / Local Deploy

Deploy `cekcokgg.exe`, `shader-replace\`, `lang\id-ID\`, and `README.md` directly into the Americas Launcher runner slot (`%LOCALAPPDATA%\AmericasLauncher\sources\custom\target\release`):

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

Or deploy both CLI + Launcher to local portable/shortcut targets using `npm run deploy:all` (`scripts\deploy.ps1 -Launcher`).

### 5. Option D — Linux (Experimental)

Linux x86-64 is supported experimentally via **Proton (umu-launcher)** or **Wine + vkd3d-proton** with a native Python/Tk desktop launcher (`linux/launcher.py`) and CLI wrappers (`linux/run.sh`, `linux/setup.sh`). See [`linux/README.md`](linux/README.md) for setup, shader preparation (`--prepare full|balanced|fast`), and troubleshooting.

### 6. Recommended In-Game Setup, Saves & Mods

- **In-Game Controls Preset:** Set **Pause → Settings → Controls** to **`Classic`** so `Shift` = Sprint, `Ctrl` = Crouch, `Space` = Jump/Handbrake, `R` = Reload, `Q` = Cover, and PC key-cap prompts align out of the box.
- **Overlays:** Press **`F9`** to cycle the performance HUD and **`F10`** to open the in-game settings & live keybind editor.
- **Saves, Settings & Caches:** Stored in `%LOCALAPPDATA%\cekcokgg\data` and `%LOCALAPPDATA%\cekcokgg\cache` (shared by the launcher and `cekcokgg.exe`; override with `LARP_DATA_DIR` / `LARP_CACHE_DIR`). Existing LarpCity saves can be imported from the Launcher **Setup** tab.
- **Mods:** Place trusted `.dll` / `.asi` mods in a `mods\` folder beside `cekcokgg.exe` (or set `LARP_MODS_DIR`; set `LARP_NO_MODS=1` to disable). `.asi` files beside `vicehook.dll` are left to ViceHook.

[↑ Top](#cekcokgg-v062)

---

## Controls & Overlays (F9 / F10)

cekcokGG includes native 1:1 raw mouse aiming, context-aware per-seat driving/boat/aircraft controls, surgical native RAGE actions (`H` headlights, `G` quick throw/detonate, `X` swap shoulder, `Ctrl` dive, `RMB` drive-by aim without braking, scroll-wheel weapon switching), and live auto-switching PC key-cap / PlayStation / Xbox button prompts.

| Key | Action |
| --- | --- |
| **`F9`** | Cycle performance HUD: **Off → Simple** (FPS, FG rate, frametime, 1% low) **→ Full** (frametime graph, GPU/CPU/busiest thread, RAM/VRAM pools, pipelines) **→ Off** |
| **`F10`** | Open in-game **cekcokGG v0.6.2** settings & live **Controls** rebind editor (resolution, profiles, upscaler/sharpener, HDR, post-processing, keybinds) |
| **`F5`** | Force On-Foot control context toggle |
| **`F6`** | Cursor lock / unlock |
| **`F7`** | First-Person View toggle |
| **`F8`** | Cycle vehicle camera auto-center (`auto` 1.5 s / `off` / `on`) |
| **`[` / `]`** | Adjust `AimSensitivity` live |
| **`Alt+Enter`** | Toggle Borderless Fullscreen / Windowed |

[↑ Top](#cekcokgg-v062)

---

## Key Environment Controls

<details>
<summary>Expand full environment variable reference (profiles, RT/VRS, VRAM, AMD Radeon, overlay)</summary>

| Variable | Values | Purpose |
| --- | --- | --- |
| `LARP_PROFILE` | `low` / `xbox-s` / `xbox-x` | Pick the console profile without touching `settings.ini` (aliases: `balanced`→`xbox-s`, `high`→`xbox-x`) |
| `LARP_DRS` | unset / `<fps>` / `off` | Closed-loop HyperDRS (default OFF on desktop; opt-in via `LARP_DRS=<fps>`) |
| `LARP_INTERLEAVED_PHASES` | `off` / `smart` / `safe` / `all` / `super-low` | Off-screen RenderPhase cadence |
| `LARP_IMPOSTER_SCALE` | `0.35`–`2.0` | Tree imposter switch distance scale |
| `LARP_BVH_MICRO_FILTER` | `0`–`256` | Min triangles for non-opaque RT BVH geometry |
| `LARP_ENABLE_NATIVE_GFX` | `1` / `0` | Native DXIL graphics shader replacements |
| `LARP_TUNABLE_OVERRIDES` / `LARP_TUNABLE_LOG` | `hash=value,...` / `1` | RAGE 9 float tunable overrides & logging |
| `LARP_HOT_PIPELINES` | `1` / `0` | Smart Hot-Set startup precompile (default `1` on `Low`) |
| `LARP_AUDIO_LITE` | `1` / `0` | Acoustic convolution DSP bypass & audio worker thread caps |
| `LARP_RESIDENCY_PRIORITY` | `1` / `0` | DX12 `SetResidencyPriority` & D3D12MA pool residency diet |
| `LARP_RAM_TRIM` | `1` / `0` | Gentle background process working-set & DirectStorage scratch trim |
| `LARP_ROOT_ARG_SKIP` | `1` / `0` | Redundant `SetGraphicsRoot*` elimination (opt-in; default OFF, see known traps) |
| `LARP_VRS` | `auto` / `foveated-aggressive` / `foveated` / `on` / `off` | Auto: native content-aware RAGE VRS (off on Intel Arc) |
| `LARP_RT_LITE` / `LARP_CHRONO_RT` | `1` / `0` | Opt-in Hybrid RT Lite & ChronoRT |
| `LARP_NO_RT_LIGHTWEIGHT` | `1` / `0` | Zero-RT Lightweight mode (24 zero-ray shaders + BVH skip) |
| `LARP_PIPELINE_WAIT_TIMEOUT_SECS` | `15` (Intel) / `0` (off) | Per-pipeline wait cap to prevent Intel `igc-default64.dll` compile deadlocks |
| `LARP_WAIT_PIPELINES` | `1` / `0` | Force wait vs non-blocking pipeline fallback on draw/dispatch |
| `LARP_TEXTURE_AT_CACHE` / `LARP_RECORD_PRIORITY` | `1` / `0` | Opt-in worker texture lookup cache / recording thread priority boost |
| `LARP_KILLS_GO_ON` / `LARP_AMD_FAST_FP` / `LARP_AMD_GLASS_PREPASS` | `all`/`rdna-exclusions`/`0` · `0`/`1` | AMD Radeon shader kill policy, fast-FP toggle, and car glass prepass override |
| `LARP_COMPILER_GUARD` / `LARP_COPY_SLAB` | `1` / `0` | AMD `amdxc64.dll` SEH compiler guard (default ON on native AMD) / owned-copy slab placement |
| `LARP_PERF_OVERLAY` | `0` / `mini` / `1` | Start with F9 performance HUD Off, Simple, or Full |
| `LARP_OVERLAY_THEME` | `cekcok` / `vice` / `ember` / `obsidian` / `paper` / `zinc` / `chalk` / `ink` | Override in-game F9/F10 overlay palette |

</details>

[↑ Top](#cekcokgg-v062)

---

## Build from Source

<details>
<summary>Expand build prerequisites & release packaging instructions</summary>

### Prerequisites

- **Rust** via `rustup` (toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml))
- **Visual Studio Build Tools** with the C++ x64 workload and Windows SDK
- **x64 DirectX Shader Compiler (`dxc.exe`)** — auto-detected from `$env:DXC`, Windows Kits, `C:\VulkanSDK`, or `PATH`
- **Node.js** and **pnpm** (or `corepack`) for `cekcokgg-launcher.exe`

### Build & Package

```powershell
.\scripts\build-release.ps1
```

Produces `dist\cekcokgg-win64\`, `dist\cekcokgg-win64.zip`, and `dist\SHA256SUMS.txt` with Fat LTO (`-C target-cpu=x86-64-v3`), compiled replacement shaders, and `cekcokgg-launcher.exe`. Supports `-NativeCpu`, `-PgoGenerate`, `-PgoUse <path>`, `-TargetDir <path>`, `-SkipBuild`, and `-AllowDirty`.

For cross-building the Windows CLI on Linux, see [`linux/README.md`](linux/README.md) (`bash linux/build.sh`).

</details>

[↑ Top](#cekcokgg-v062)

---

## Workspace Architecture

<details>
<summary>Expand workspace crates & architecture diagram</summary>

```mermaid
flowchart LR
    L["launcher (Tauri)"] -->|"--console tier"| A["apps/larp (cekcokgg.exe)"]
    A -->|"profile + Low flag"| C["larp-gpu console"]
    A --> H["hooks: RenderPhase, Tunables, Imposter, BVH, Localize"]
    A --> S["larp-hle settings: 3-tier defaults"]
    S --> G["RAGE 9 settings block"]
    C --> V["VRS / HyperDRS / RT TLAS / native DXIL"]
```

- `apps/larp/` — CLI/runtime entrypoint (`cekcokgg.exe`): profile resolution (`run.rs`), retail-binary hooks (`hooks.rs`: RenderPhase pruner, RAGE 9 tunables, tree imposters; `pieces.rs`: BVH geometry filter), weather/time-of-day, runtime auto-downloader.
- `crates/larp-gpu/` — D3D12 translation layer: console/tier state (`console.rs`), pipelines & cache, VRS, HyperDRS, RT/TLAS culling, DXGI VRAM budget events (`cardmem.rs`, `mips.rs`), vendor-aware queues, DLSS/FSR/XeSS, AMD SEH compiler guard, native shader replacement, F9/F10 overlay.
- `crates/larp-hle/` — Xbox Series HLE: kernel, DirectStorage (+ anti-pollution inflate cache), audio, GameInput, and the 3-tier settings engine (`settings.rs`) with F10 menu.
- `crates/larp-game/` — Title-specific tables: hook offsets, Indonesian localization (`localize.rs`), settings catalog (RAGE 9 field offsets & valid choices).
- `crates/larp-shader/` — Xbox shader translation to DXIL, AMD Radeon workarounds, & bitcode optimizer.
- `crates/larp-core/` — Shared config (data/cache paths), logging, policies.
- `launcher/` — Tauri 2 + TypeScript + Vite GUI launcher (`cekcokgg-launcher.exe`).
- `linux/` — Experimental Linux Python/Tk launcher & Proton/Wine wrappers.
- `shaders/replace/` — Hand-written replacement HLSL (compiled to `shader-replace\*.dxil`).
- `docs/` — Guides & audits: [`THINGS_THAT_DONT_WORK.md`](docs/THINGS_THAT_DONT_WORK.md), [`SERIES_S_CALLERS_AUDIT.md`](docs/SERIES_S_CALLERS_AUDIT.md), [`PC_OPTIMIZED_ROADMAP.md`](docs/PC_OPTIMIZED_ROADMAP.md), [`docs/game/`](docs/game/README.md).
- `scripts/` — Release packaging (`build-release.ps1`), Americas Launcher deployment (`deploy-americas.ps1`), and runtime fetcher (`get-runtimes.ps1`).

</details>

[↑ Top](#cekcokgg-v062)

---

## License & Upstream Credits

- Forked from **VODKA** (by **skuza**) and upstream **`larp`**.
- Licensed under the terms in [`LICENSE`](LICENSE).
