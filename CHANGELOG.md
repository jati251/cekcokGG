# Changelog

## 0.6.11 — Hotfix: Clean Main Stability, Opt-In Sweet-Spot GPU Preset & Deploy Sync

### Hotfix & Stability
- **Clean `main` Pipeline & Opt-In GPU Flags (`crates/larp-gpu/src/console.rs`, `crates/larp-hle/src/settings.rs`):** Kept `LARP_SWEET_SPOT` strictly **opt-in (`default OFF`, enable via `LARP_SWEET_SPOT=1`)** alongside `VODKA_SCOPED_BARRIERS`, `LARP_GPU_UPLOAD`, and `LARP_COMPUTE_THROTTLE`, and excluded the unfinished Promoted Bindings port (parked on `feat/promoted-bindings`) to eliminate blocky 3D tile corruption while preserving clean stock visuals.
- **Deploy Script Sync (`scripts/deploy.ps1`):** Updated the default portable deploy target to `C:\Games\Grand Theft Auto VI\cekcokGG` and added automatic `shader-replace\` synchronization with stale foreign file cleanup.

## 0.6.10 — Sweet-Spot GPU Preset (Opt-In), VODKA v0.7.2–v0.7.3 Tier 1 Wins, Zero-Alloc Hot Paths & F9 Bottleneck Telemetry

### Sweet-Spot GPU Preset (Opt-In via `LARP_SWEET_SPOT=1`)
- **Unified Visual-Safe GPU Stack (`crates/larp-gpu/src/console.rs`, `vrs.rs`, `rt.rs`, `shaders/replace/half_rate_rt.hlsli`, `apps/larp/src/hooks.rs`):** Opt-in Digital Foundry-style GPU preset for `Xbox S` / `Xbox X` (`LARP_SWEET_SPOT=1`): enables tightened Tier-2 VelocityVRS (`VRS+` / `foveated`, `0.62/0.82` Still & `0.52/0.72` Moving), velocity-gated `Smart` interleaved off-screen phases, `16u / 512m` stock RT shadow cap/tmax, and 2× faster static BLAS auto-compaction (`24` / `16 MiB` per call, `15%` threshold). Experimental flags (`VODKA_SCOPED_BARRIERS`, `LARP_GPU_UPLOAD`, `LARP_COMPUTE_THROTTLE`) remain strictly opt-in.
- **Digital Foundry-Style RAGE 9 Micro-Cuts (`crates/larp-hle/src/settings.rs`):** Added 30 visual-safe secondary GPU cuts in `SWEET_SPOT_SOFT_DEFAULTS` (volumetrics, grass/long/screen-space/height shadows, tree/water tessellation, POM, SSS, mirror, hair/fur sim, decals/particles, `small_cull_threshold=2`) while preserving RTGI, `ssro_sample_count=4`, `rt_dynamic_shadows=on`, `bvh_quality`, `draw_scale=100%`, crowd/traffic density, and full textures.

### VODKA v0.7.2–v0.7.3 Tier 1 Port & Zero-Allocation Hot Paths
- **Core Engine Wins (`crates/larp-gpu/`, `crates/larp-shader/`, `crates/larp-formats/`, `crates/larp-hle/`):** Ported VODKA v0.7.2–v0.7.3 `fast-bcpack`, GPU detile scratch pool, thin scheduling, `mips` `RwLock`, heap-release, SMT audio, opt-in scoped barriers, DXIL validator COM fix, 1s over-budget spare trim, and DirectStorage burst workers. *(Note: Promoted Bindings remains parked on `feat/promoted-bindings` after live testing showed blocky tile corruption.)*
- **Zero-Alloc Per-Draw / Per-Barrier / Per-Submit Hot Paths (`crates/larp-gpu/src/list/thin.rs`, `draw.rs`, `barriers.rs`, `host.rs`):** Eliminated 4 heap `Vec` allocations per deferred `BarrierX` call and 2 heap allocs + idle QPC syscall in `thin::submitted()`, inlined `Root::Constants` with `SmallVec<[u32; 8]>`, moved `barriers::bracket()` / `bracket_copy_dest()` to `SmallVec<[Texture; 4]>`, and replaced `BTreeSet` + `Vec` in `host::object_send()` with stack-backed `SmallVec`s.

### Hardened Opt-In Recovery Modes & F9 Telemetry
- **Tier 1 & Tier 2 Recovery Modes (`drivercache.rs`, `host.rs`, `drs.rs`, `half_rate_rt.hlsli`, `settings.rs`, `hooks.rs`):** Added `LARP_RAM_TRIM=targeted` (cold NVIDIA/AMD/Intel/D3DSCache `VirtualUnlock` eviction without `SetProcessWorkingSetSizeEx` page-fault storms), `LARP_GPU_UPLOAD=upload-only` + `_mm_sfence()` (ReBAR strictly on `Pool::Upload`, never `Pool::FedHeap`), near-field `rq_tmin` + disocclusion + co-planarity guards in `half_rate_rt.hlsli`, anti-cascade `reset_after_transition()` settling in `drs.rs`, 10s cooldown + valid `0..=4` clamp + `in_world()` gate on `LARP_DYNAMIC_CULL`, and camera velocity gating for `PHASE_REFLECTION_MAP` (`18`) in `Smart` mode.
- **F9 Performance Overlay (`crates/larp-gpu/src/overlay/perf.rs`):** Added live `Bound` bottleneck readout (`GPU-bound`, `CPU-bound`, `GPU+CPU`, `Balanced`, `Capped / Idle`) and fixed the `Main thread 0%` bug caused by reading x64 `SYSTEM_PROCESS_INFORMATION::UniqueProcessId` at offset `0x68` instead of `0x50`.

## 0.6.9 — Sharded Pipeline Packfiles, Cold/Warm Compile Acceleration & Full-Stack CPU/GPU/RAM Audit

### Pipeline Compilation & Caching
- **Sharded Append-Only Packfiles (`crates/larp-gpu/src/pipeline/pack.rs`, `blobs.rs`, `manifest.rs`):** Replaced tens of thousands of loose per-pipeline NTFS files and temp-file renames with 16 sharded append-only packfiles (`pack-00.bin`..`pack-0f.bin`), supporting lock-free concurrent `seek_read`s, BLAKE3 payload validation, crash-safe torn-tail recovery, and transparent fallback to legacy loose files (opt-out via `LARP_PIPELINE_PACKFILES=0`).
- **2-Phase Parallel Unique Shader Pre-Translation (`crates/larp-gpu/src/pipeline.rs`, `pipeline/make.rs`):** Added `larp-shader-pretrans` worker pool during startup bulk compilation to translate unique shaders across all logical CPU cores ahead of RAM-capped D3D12 PSO workers (opt-out via `LARP_PRETRANSLATE_SHADERS=0`).
- **LPT Compute Scheduling & Zero-Alloc Warm Manifest (`crates/larp-gpu/src/pipeline/make.rs`, `manifest.rs`, `blobs.rs`):** Switched `compute_queued` to a Longest-Processing-Time (`BinaryHeap`) max-heap so heaviest compute shaders start at `t=0`, converted `warm-manifest-v1.bin` state to `RwLock` with zero-allocation `[u8; 16]` lookups, and added atomic queue fast-paths in `blobs::on_disk` / `read`.

### GPU, CPU, Streaming & Launcher Performance
- **GPU / D3D12 Hot Paths (`crates/larp-gpu/`):** Eliminated dead graphics `Sent` root-arg shadow copies & `root_uav` `Arc` clones (`draw.rs`), added 16-entry COM pin dedup + `refs.drain(..)` + zero-spill `give_back` (`list/thin.rs`), batched `HostList::stated_batch` (`barriers.rs`, `host.rs`), added `texevents::trim_idle()` & tightened empty `Kind::Upload` retention (`texevents.rs`, `heaps.rs`), skipped sampler heap `kept` mutexes (`descriptor/host.rs`), and consolidated `rt::record_jobs` lookups/holds + cleared `PostBuild` on `Lease::take` bailout (`rt.rs`).
- **DXIL Optimizer & RT Shaders (`crates/larp-shader/`, `shaders/replace/trace_shadow_rays.hlsli`, `apps/larp/build.rs`):** Guarded `Committed*` DXR getters behind `if (hit)` (`rayquery.rs`), added 2-byte alignment comparison folding + integer `v_med3_{i32,u32}`/`binary.i32` folds + double-`fneg` avoidance (`opt.rs`), gated `f16native` tally to `Report`/`diagnostics`, removed redundant `precise` qualifiers & duplicate texture lookups in `trace_shadow_rays.hlsli`, and parallelized `dxc.exe` shader compilation in `apps/larp/build.rs`.
- **HLE, Hooks, Loader & Launcher (`apps/larp/src/heap_events.rs`, `crates/larp-hle/`, `crates/larp-loader/`, `launcher/`):** Sharded `SETTERS` 64-way & vectorized SwissTable `map_holds` with SSE2 (`heap_events.rs`), moved `dstorage store` to background E-cores with `FILE_FLAG_RANDOM_ACCESS` + batched `index.bin` writes + idle scratch trim (`dstorage/`), parked idle XMA & rumble threads (`audio.rs`, `gameinput.rs`), streamed `write_if_changed` & page-batched `VirtualProtect` (`windows.rs`), and paused hidden WebView2 timers/DOM/IPC during gameplay (`launcher/`).
- **Documentation (`docs/THINGS_THAT_DONT_WORK.md`):** Audited and corrected outdated/false-positive entries (`LARP_VIEW_STRIPES`, `Mode::Foveated`, `LARP_CHRONO_RT` vs `LARP_HALF_RATE_RT`, `LARP_INTERLEAVED_PHASES=smart`, `Low` denoiser floor, and `POOL_MB` for `RT Lite`/`handheld`).

## 0.6.8 — Launcher Single-Instance Guard, Clean Exit Restore & GPU/HLE Refinements

### Launcher
- **Single-Instance Guard (`launcher/src-tauri/src/main.rs`, `Cargo.toml`):** Added a Windows named mutex (`Local\cekcokGG-Launcher-SingleInstance`) so launching `cekcokgg-launcher.exe` while already open (or on game exit from an external wrapper) restores and focuses the existing window instead of opening a duplicate instance.
- **Auto-Restore Home View on Exit (`launcher/src/main.ts`):** `updateHomeConsoleVisibility()` now hides the Home console drawer and restores the pre-Play hero/quick-strip view and controls automatically when the game exits cleanly (keeping logs visible only while active or on failure).

### GPU, HLE & Localization
- **Core Refinements (`crates/larp-gpu/`, `crates/larp-hle/src/settings.rs`, `crates/larp-game/src/localize.rs`, `apps/larp/src/hooks.rs`, `launcher/src-tauri/src/process.rs`):** Additional polish to D3D12 barriers, `cardmem`, `descriptor/host`, `draw`, `drs`, `list`, `mip_bias`, `residency`, `sharpen`, `pipeline/created`, HLE settings, hooks, localization, and launcher process handling.

## 0.6.7 — Core GPU/DXIL Audit Passes, Motion Blur Default Off, Localization & Docs Polish

### Settings & Visuals
- **Motion Blur Default Off (`crates/larp-hle/src/settings.rs`):** Defaulted `motion_blur` to `off` across all console profiles (`Low`, `Xbox S`, and `Xbox X`) for cleaner visuals and higher FPS during camera motion (still user-overridable via `settings.ini`, Launcher, or F10).

### GPU, DXIL Compiler & Engine Audit Passes
- **New GPU Subsystems (`crates/larp-gpu/src/async_residency.rs`, `detile_gpu.rs`, `perf_flags.rs`, `refill.rs`):** Added async residency management, GPU compute detiling support, unified perf flag helpers, and refill optimizations alongside barrier, queue, cardmem, heapfeed, texevents, texheap, mips, shadow, rt, and pipeline/shader-cache polish.
- **DXIL & Replacement Shaders (`crates/larp-shader/`, `shaders/replace/`):** Updated bitcode optimization, lowering, validator, and volumetric/pixel/compute replacement shaders (`volumetric_froxel_march.hlsli`, `136986812880cead`, `191ecaed66eea3b1`, `7c649c422f6208e4`, `c3f65a5eb6b8cbb3`, `c4183d3cbee28e8e`, `e4a9f58e3acfcf7b`).
- **HLE, Ultrawide, Loader & Launcher (`crates/larp-hle/`, `crates/larp-ultrawide/`, `crates/larp-loader/`, `apps/larp/`, `launcher/src-tauri/src/process.rs`):** Refined audio/dstorage/kernel/xmem modules, ultrawide patches, crash reporting, and launcher process handling.

### Localization & Documentation
- **5th Localization Hook (`crates/larp-game/src/localize.rs`):** Added `LookupTextToAtString` hook, prevented `SAPA`/`EJEK` revert, and switched capture to miss-only.
- **Documentation (`README.md`, `README.id.md`):** Added Indonesian README (`README.id.md`) with `EN / ID` tab switcher, updated install guidance to extract into a dedicated subfolder inside the game directory for auto-detection, and documented GitHub Actions CI/release workflows.

## 0.6.5 — Cutscene & Dialogue Subtitle Hook, Launcher & DXGI Budget Log Polish

### Localization
- **Cutscene & Dialogue Subtitle Resolver Hook (`crates/larp-game/src/localize.rs`):** Added the 4th localization detour at `SUBTITLE_RESOLVE_RVA` (`0x02A91C10`, paired with `atString::Reset` at `0x003C9020` and `atString::Append` at `0x01A66930`) to intercept cutscene and dialogue subtitles that bypass `CTextDatabase::Lookup`, preserving leading RAGE `~...~` timing/speaker tags.
- **650,331-Entry Encrypted `id-ID.lpack`:** Expanded and deduplicated Indonesian localization coverage across `story000.rpf`, `data.rpf`, `levels.rpf`, `packs.rpf`, `shared_minigame000.rpf`, and `story000_restofworld.rpf` (`650,331` unique entries).

### GPU & Launcher
- **DXGI Budget Log Noise Reduction (`crates/larp-gpu/src/cardmem.rs`):** Demoted minor DXGI budget change events (< 256 MiB drop when not over target) from `info` to `debug`.
- **Launcher & Runtime Downloader (`launcher/src-tauri/src/main.rs`, `runtimes.rs`, `scripts/get-runtimes.ps1`):** Improved runtime download error classification (`transfer_problem`) and launcher window/process handling.

## 0.6.4 — Interior RTGI Blotch Fix & Embedded Binary Localization Pack

### Ray Tracing & Visual Stability
- **Interior RTGI / Shadow Blotch Fix (`crates/larp-gpu/src/rt.rs`, `docs/THINGS_THAT_DONT_WORK.md`):** Disabled `LARP_RT_BEHIND_CULL` by default (`behind_cull_enabled()` now defaults to `false`; opt-in via `LARP_RT_BEHIND_CULL=1`). Live bisecting confirmed that behind-camera/tiny-prop TLAS culling and distant `FORCE_OPAQUE` promotion starved 360° `ScreenProbes` / `IrradianceCache` bounce rays and caused temporal GI/shadow blotch flickering on static cameras across all profiles.

### Localization & Packaging
- **Binary Localization Pack (`crates/larp-game/src/lpack.rs`, `build.rs`, `localize.rs`):** Switched Indonesian (`id-ID`) localization to the compact `lpack` binary pack format, removing raw `lang/` JSON dictionaries from git tracking and updating `.github/workflows/release.yml` and `scripts/*.ps1`.

## 0.6.3 — Phone/Gallery/Snapmatic Startup Pipeline Precompile, Handheld/UMA Tuning & Launcher Home Console Drawer

### Pipeline & Memory Optimizations
- **Phone, Gallery & Snapmatic Startup Precompile (`crates/larp-gpu/src/pipeline.rs`, `pipeline/make.rs`):** Classified phone, Gallery, Snapmatic, photo mode, and UI overlay/footage shaders (`PHONE_UI_SHADER_PREFIXES`) as `TIER_DRAWN` via `Shader::phone_ui` so they are compiled and kept resident in RAM during startup (both first-time compile and Smart Hot-Set mode), eliminating first-open stutter.
- **UMA / Handheld Working-Set Trim Gating (`crates/larp-gpu/src/drivercache.rs`):** Gated `LARP_RAM_TRIM=auto` on UMA and handheld systems behind a 2 GiB available physical RAM pressure threshold (`RAM_TRIM_PRESSURE_AVAIL_BYTES`) to prevent periodic page-fault storms on 16 GB UMA handhelds.

### Handheld Controls, CPU Topology & Runtime Selection
- **Gamepad Overlay Chords (`crates/larp-hle/src/modules/gameinput.rs`):** Added `VIEW + MENU` (F10 settings overlay) and `LB + RB + VIEW` (F9 performance HUD) gamepad chords (opt-out via `LARP_GAMEPAD_CHORDS=0`) with button masking so presses do not leak to the title.
- **Hybrid SoC Core Placement (`crates/larp-hle/src/modules/placement.rs`):** Updated `LARP_CORES=fast` (`MIN_FAST_CORES_FOR_ISOLATION = 6`) so low-P-core 3-tier hybrid SoCs (e.g., Meteor Lake 4P+8E+2LPE) span the L3-backed Compute Tile while excluding L3-less SoC LP E-cores.
- **Handheld Runtime Selection (`launcher/src-tauri/src/runtimes.rs`):** Honored `handheld_mode` alongside `console == "handheld"` when selecting required runtime components (ensuring Intel XeSS is selected instead of DLSS/Streamline/MFG).

### Launcher UI & Settings
- **Home Console Drawer (`launcher/src/main.ts`, `redesign.css`, `types.ts`):** Replaced the separate `Console` tab with an integrated Home console drawer (`#home-console-drawer`) and disabled settings/action controls while a game process is active.
- **Live Resolution Setting (`launcher/src-tauri/src/settings.rs`, `launcher/src/main.ts`, `preview-mock.ts`):** Promoted `resolution` to a live-configurable setting (`data-setting="resolution"`) instead of launch-only.

## 0.6.2 — AMD Radeon & Linux Support, 566,857-Entry Indonesian (`id-ID`) Localization, Shader/GPU & Launcher Updates

### AMD Radeon Support (Ported from VODKA v0.7.0–v0.7.1)
- **Radeon Shader & Pipeline Policies (`crates/larp-shader` & `crates/larp-gpu`):** Added `host_is_amd`, `rdna2_device`, and `set_host_rx_9000` adapter detection with AMD-specific defaults (`LARP_PLAIN_INTS`, `LARP_COHERENT_VIEWS`, `LARP_BVH_FENCES`, `LARP_HEAP_FIRST_LANE`, `LARP_NO_LIVE_QUADS`, `LARP_KILLS_GO_ON`, `LARP_AMD_FAST_FP`, `LARP_CLASSIFIER_UINT` `R32_UINT` classifier tile flags, and `LARP_HEAP_NONUNIFORM` per-lane resource selection on RDNA 2).
- **Compiler & Hang Mitigations:** Added `amdxc64.dll` SEH compiler guard (`seh_guard.c` / `compiler_guard.rs` / `LARP_COMPILER_GUARD`), skipped the car glass prepass (`cad3ecfdcdcf2a7d`) on RDNA 2 / RX 9000 / unrecognized Radeon GPUs (retaining Navi 31/32/33 including RX 7600M XT `0x73F0`, override via `LARP_AMD_GLASS_PREPASS`), capped default AMD pipeline workers at 8, and added `AmdBranches` (`branch_on_plain_conditions`, `fold_ped_search`) plus Wave64→Wave32 fallback and `shaders/replace/0aa7934094794dbf.compute.hlsl` for Wave64 Proton/Wine facial animation.
- **Cache Key & Slab Opt-Out:** Included RDNA 2 and effective `LARP_KILLS_GO_ON` policy in the shader translation cache key (`shader_cache.rs`), and added `LARP_COPY_SLAB` opt-out in `ownedslab.rs`.

### Experimental Linux Support (Ported from VODKA v0.7.0–v0.7.1)
- **Linux Launcher & Wrappers (`linux/` & `.github/workflows/linux.yml`):** Added the Python/Tk desktop launcher (`linux/launcher.py`), Proton (umu) and Wine CLI wrappers (`linux/run.sh`, `linux/setup.sh`, `linux/common.sh`, `linux/build.sh`, `linux/package.py`), unit tests (`linux/tests/`), and Linux CI workflow adapted for `cekcokgg.exe`.
- **Offline Shader Preparation Modes:** Added `--prepare-mode <full|balanced|fast>` to `cekcokgg prepare-shaders` (`apps/larp/src/main.rs` & `translate.rs`).

### Indonesian (`id-ID`) Localization Expansion (`220,239 → 566,857` Entries)
- **Help Tips & Action Prompt Hook:** Hooked `CTextObject::SetResolvedText` (`0x00C3FA80`) with `Tip:` and trim fallbacks (`af27ba4`).
- **Swarm Waves 14–46 (`lang/id-ID/*.json`):** Expanded the modular Indonesian dictionary from 40 files (`220,239` entries) to **86 files (`566,857` entries)** covering `story000` and `story_extra` dialogue/subtitles.

### Engine, GPU, Shader & Launcher Improvements
- **CPU & GPU Runtime:** Added `LARP_TEXTURE_AT_CACHE` (`crates/larp-gpu/src/resource/texture_at_cache.rs`), `LARP_RECORD_PRIORITY` (`crates/larp-hle/src/modules/placement.rs`), FSR reset/gap tracking (`crates/larp-gpu/src/fsr.rs`), and updates to `fillclose.rs`, `mips.rs`, `texevents.rs`, `barriers.rs`, `rt.rs`, and `host/sweepfree.rs`.
- **DXIL Optimizer:** Added `fog_tile_bounds` (`crates/larp-shader/src/emit/by_hash/fog_tile_bounds.rs` + `tests/fog_tile_bounds.rs`), `fold_scaled_integer_guards`, and `share_view_shift_bounds` (`opt.rs`).
- **Launcher & Docs:** Updated Launcher UI/setup (`launcher/src/main.ts`, `redesign.css`, `setup-view.ts`, `launcher/src-tauri/src/main.rs`), `README.md`, `docs/game/README.md`, and `scripts/deploy*.ps1`.

## 0.6.1 — Complete 220,239-Entry Indonesian (`id-ID`) Localization (100% UI, Tips, Phone/Snapmatic & Ambient NPCs)

- **100% Full `0DRP` Coverage (`220,239` Entries across 40 Modular Files):** Completed **Swarm Waves 7–13** (`+181,852` verified entries, `0` RAGE token errors), covering multi-page `0DRP` UI/Tips/Help pools (`Tip: Threat Indicators...`, `Tip: Openly carrying a weapon...`, `View Comments`, `Scroll`), Phone SMS/Snapmatic/social media posts, and all open-world ambient NPC/pedestrian/police chatter.

## 0.6.0 — 3-Tier Console Profiles (`Low` / `Xbox S` / `Xbox X`), Full Indonesian (`id-ID`) Localization Mod (38,387 Entries), 4-Phase Engine/Shader Surge & Launcher Redesign

### Profiles & Core PC Optimizations
- **Clean 3-Tier Profiles (`Low`, `Xbox S` [Default], `Xbox X`):** Simplified `Console` enum and unified all labels across the F9 HUD, F10 menu, GUI Launcher, and `settings.ini` (removed legacy `Balanced`, `High`, `UltraLight`, `PcOptimized`, `Pascal4Gb` labels).
- **100% Original Console Visuals + Core PC Optimizations:** `Xbox S` and `Xbox X` now preserve 100% original console RAGE 9 visual defaults while promoting all proven host/VRAM/RT/subrender/queue/DXCache optimizations to core behavior across all 3 profiles (`LARP_TURBO` defaults ON only for `Low`).
- **Live In-Game Profile Switching & Low VRAM Fix:** Enabled switching performance profiles live in-game and fixed `Low` BVH/RT shadow caps (`bvh_quality` / `rt_*_shadows = low`) to prevent 357 MB RT VRAM bloat.

### Indonesian (`id-ID`) Full Localization Mod (`38,387` Entries)
- **Runtime Master Text Hooks (`crates/larp-game/src/localize.rs`):** Hooked `CTextDatabase::Lookup` (`0x0375D280`) and Scaleform `string_assign` (`0x00EBBA60`) with `0xHASH` + exact text + case-insensitive ALL-CAPS-preserving fallback (e.g. `GREET` → `SAPA`, `TAUNT` → `EJEK`, `WORKERS` → `PEKERJA`), `en-US` guest locale bridge, and `LARP_TEXT_DUMP=1` auto-capture.
- **Modular Dictionary Pack (`lang/id-ID/*.json`):** Bundled 8 modular JSON packs totaling **38,387 verified entries** (`0` RAGE token mismatches): 100% HUD/mission objectives & tutorials, 100% Story subtitles, UI/menus, item descriptions, and minigames.
- **Zero-Setup Packaging & UI:** Automatically packaged `lang/id-ID/*.json` in `build-release.ps1`, `deploy.ps1`, and `deploy-americas.ps1`, and added the **Game Language** selector (`Bahasa Indonesia (Mod)`) directly to Launcher Home & First-Time Setup.

### 4-Phase Performance, DXIL, RT & Startup Pipeline Optimizations
- **Startup & Lock Contention:** Ported Tier 1 VODKA v0.7.0 optimizations (submit-ahead, 128 MiB texheap, PSO preload, froxel & RT shadow shaders), cut warm startup pipelines (`106k → 8k`), fixed manifest invalidation, and eliminated hot-path lock contention (`RwLock` / `try_lock`, poison-safe mutexes).
- **Phase 1–4 Engine, RT & Shader Boosts:** Added DXIL `USER_ZERO` hoisting, `arcp` MUFU.RCP + dynamic FMad, wide loads/stores, slab `PREFER_FAST_TRACE`, distant `FORCE_OPAQUE` + tiny-prop TLAS cull, scoped UAV barriers, vectorized `TRIANGLES`, 7 decoded RAGE 9 settings, decoupled smart phase interleaving, 7 verified Zero-GS/DoF/Hair shaders, and `RTShadowTrace32` ALU/load optimizations (with NVIDIA DXR 1.1 TDR fixes).

### Launcher Redesign, Overlay & Documentation
- **Launcher UI Overhaul:** Redesigned Launcher Home (`redesign.css`, refreshed branding/keyart/fonts), streamlined quick strip (`Profile`, `Resolution`, `Language`), added Language selection to First-Time Setup, and wired `cargo:rerun-if-changed=../dist` in `launcher/src-tauri/build.rs`.
- **F9/F10 Overlay & UI Viewer:** Overhauled F9/F10 overlay visuals with proportional F10 menu scaling and added standalone web `ui-viewer` (`npm run ui-viewer`).
- **Reverse-Engineering Docs:** Added detailed GTA VI folder, pack, RAGE 9, and profile optimization documentation under `docs/game/`.

## 0.5.0 — 4-Tier Performance Profiles, Live RAGE 9 Tuning, Shadow Boiling Fixes & Storage Isolation

- **4-Tier Performance Profiles (`super-low`, `low`, `balanced`, `high`):** Added **Super Low (Experimental)** above **Low** (default, alias `low-end`), **Balanced**, and **High** (1:1 Xbox Series X console visuals). Changing profile automatically applies each tier's default upscaler mode when `upscaler_mode = default`.
- **Real RAGE 9 Manipulations in `Super Low (Experimental)`:** Wired live RenderPhase pruner + 4-frame stagger (`43`/`44`/`38`/`48` hard-skip, CSM3 & daytime envmap 15 Hz, CSM2 30 Hz, night headlight reflection protected), automatic `0.45x` tree imposter scaling, non-opaque BVH micro-prop filter (`64` tris), tighter TLAS behind-camera pruning (`28m/22m/18m`), and auto-ON for 17 `USER_ZERO`-fixed native DXIL shaders.
- **Shadow Boiling & 1% Low Stutter Fixes:** Raised safe denoiser floor on `Low` & `Super Low` (`medium` RTGI/RT shadows/BVH/directional/local/alpha shadows + `ssro_sample_count = 4`), re-enabled Hardware VRS (`Mode::On` on `Low`, Tier-2 `Foveated` VRS+ on `Super Low`), disabled desktop `HyperDRS` default, and documented all traps in `docs/THINGS_THAT_DONT_WORK.md`.
- **Storage Isolation, DXGI VRAM Budget Events & Cleanup:** Moved default data/cache directory to `%LOCALAPPDATA%\cekcokgg\`, added event-driven DXGI VRAM budget notifications + `mips::force_trim()`, `dstorage` anti-pollution `inflate_cache` filter, `codegen-units = 1`, and removed 7 unused `pascal-*`/`rage-diet` crates + `draw_cull.rs`.

## 0.4.3 — Real Low-End / Balanced / High Engine Profiles & AMD Radeon Support

- **Real engine profiles:** `performance_profile` (or `LARP_PROFILE`) now selects the actual engine console mode when `--console` is omitted: `low-end` -> Ultra-Light, `balanced` -> PC-Optimized, `high` -> Series X. High maxes all visual/RT settings; Balanced uses medium visuals + DLSS Balanced; Low-End trims draw distance, density, lighting/GI/shadows for FPS.
- **AMD Radeon support:** detects `VendorId 0x1002`, auto-selects AMD FSR, skips NVIDIA DXCache trimmer, PC Setup reports AMD as supported.
- **CI:** removed failing pnpm cache post-step from the release workflow.

## 0.4.2 — Audio Sync & Dropout Fix, Crisp Moving Asphalt & Ultra-Light Polish

> **cekcokGG v0.4.2** fixes audio dropouts/desync under `LARP_AUDIO_LITE` and eliminates moving asphalt pixelation in `ultra-light` with **0% shader-cache invalidation**.

- **Audio Sync & Dropout Fix (`crates/larp-hle/src/modules/apu.rs`):** Expanded `LARP_AUDIO_LITE` APU Opus decoder worker cap (`apu_threads_for`) from `1` single thread to `2–3` high-priority decoder threads (`2` on `<= 8` CPUs, `3` on `> 8` CPUs), preventing concurrent Opus streams (dialogue, radio, engine, SFX) from serializing and falling behind while keeping the synchronous convolution reverb DSP bypass in `dsp.rs`.
- **Crisp Moving Asphalt & Road Surfaces (`crates/larp-gpu/src/vrs.rs`, `crates/larp-hle/src/settings.rs`):** Disabled motion-coarse VRS and restored `100%` `draw_scale` + `medium` `deepsurface` in `ultra-light` to eliminate road/asphalt pixelation in motion.

## 0.4.1 — Upstream VODKA v0.6.x Optimization Wave: Aiming Inflate Cache, Barrier Merge, Scoped RT UAV, DXIL Shedding, Fat LTO & DLSS Alignment

> **cekcokGG v0.4.1** ports the highest-impact Tier 1 performance, memory, ray-tracing, and anti-stutter optimizations from upstream **VODKA v0.6.0–v0.6.3** (excluding reverted Wave 4 & nightclub volumetric regressions) while preserving all cekcokGG Ultra-Light, PascalForge 4 GB, Intel Arc Handheld, and Top Command Deck features. **0% shader translation cache invalidation.**

### GPU Barriers & Ray Tracing (`crates/larp-gpu/src/barriers.rs`, `rt.rs`)
- **OceanDrive Barrier Merge (`barriers.rs`):** Merges consecutive same-sync global D3D12 barriers with aggregate sync (`DRAW`/`ALL_SHADING`) and `ACCESS_COMMON` subsumption while preserving split barriers and `NO_ACCESS` (`LARP_BARRIER_MERGE=0` kill-switch).
- **Scoped Per-Resource RT UAV Barriers (`rt.rs`):** Replaces broad global UAV syncs across decoded inputs, instance dispatches, and pre/inter/post AS builds with targeted per-resource UAV barriers.
- **Wave 8 RT Safety & Barrier Deduplication (`rt.rs`):** Added `#2004` meshlet header/block/index/vertex-count bounds checks + quiet-NaN sanitization for NaN/Inf/`|coord|>1e10` BLAS positions, and `#5484` deduped `rt::copied` pre/post-copy barriers.

### RAM Diet, Pipeline Caching & Startup Responsiveness (`crates/larp-gpu/src/pipeline*.rs`, `apps/larp/src/hooks.rs`)
- **Post-Warmup DXIL Shedding (`LARP_SHED_DXIL`, default on):** Releases unneeded translated DXIL byte buffers after pipeline warmup (`DarlingLucia 03ad2d8`), reducing steady-state host RAM footprint.
- **Low-Memory Streaming Pipeline Save (`pipeline/created.rs`, `blobs.rs`):** Holds `Arc<Shader>` references instead of cloning containers, streams `created-pipelines.bin` / `created-shaders.bin` with 1 MiB buffered I/O, and keeps compute pipelines out of the warm graphics manifest.
- **Responsive Startup Menu Input (`pipeline.rs`, `make.rs`, `hooks.rs`):** Decouples background startup worker lifetime (`startup_active()`) from menu input gating (`holding_input()`) once the render-phase loading barrier is installed, so keyboard/mouse/controller input works immediately on the first menu.

### Aiming / Zoom Anti-Stutter (`crates/larp-hle/src/modules/dstorage/`)
- **DirectStorage Zlib Inflate Cache (`dstorage/inflate_cache.rs`, `dstorage.rs`):** 16-shard CLOCK cache reusing recently decoded zlib texture payloads to eliminate recurring frame spikes when zooming/aiming, plus mip buffer tail zeroing and 6C/12T streaming worker cap integrated with cekcokGG's profile caps and scratch RAM diet.

### System, Allocator, Scheduling & DLSS Tuning (`Cargo.toml`, `apps/larp/src/main.rs`, `heapfeed.rs`, `host.rs`, `dlss.rs`)
- **Fat LTO Default & Mimalloc v3 Tuning:** Switched workspace `[profile.release]` to `lto = "fat"` and configured Windows `mimalloc` (`MI_OPTION_PURGE_DELAY = 200`, `MI_OPTION_PAGE_COMMIT_ON_DEMAND = 1`) at startup.
- **Thread Scheduling & CPU Fence Wait Fix (`host.rs`, `heapfeed.rs`):** Defaulted relay priority to `THREAD_PRIORITY_ABOVE_NORMAL` (avoiding MMCSS priority inversion; `LARP_MMCSS_RELAY=1` opt-in), added 1 ms `heapfeed` spin backoff, and prevented CPU fence waits (`settle_now()`) from triggering GPU device initialization.
- **DLSS SR/RR Smooth Switch, VRAM Reclaim & 16-Pixel Alignment (`dlss.rs`):** Keeps DLSS Super Resolution resident alongside Ray Reconstruction (`LARP_DLSS_KEEP_SR`, default on) to eliminate cutscene switch hitches, reclaims VRAM cleanly on mode changes, and restores 16-pixel tile alignment for scaled DLSS reflection tiles while keeping native 1:1 DLAA.

### CI & Release Packaging (`.github/workflows/release.yml`, `scripts/build-release.ps1`)
- **Fixed Windows GitHub Actions Release Pipeline:** Switched CI runner to `windows-2025`, fixed Rust cache workspace path, added `-Lto thin -CodegenUnits 4` CI build option to prevent 16 GB runner LTO OOM failures (local `build-release.ps1` builds remain Fat LTO by default), and added stage progress banners.

## 0.4.0 — Ultra-Light RAGE 9 Diet (Default), PascalForge 4 GB / Zero-DXR, Intel Arc Handheld Stability, RAM/VRAM Diet & Original cekcokGG Command Deck UI

> **cekcokGG v0.4.0** is a major architectural milestone introducing the **Ultra-Light RAGE 9 Diet** as the new default profile, the **PascalForge 4 GB / Zero-DXR** 7-crate subsystem (`pascal-vram`, `pascal-mesh`, `pascal-gi`, `pascal-vrs-sw`, `pascal-scheduler`, `pascal-fg-offload`, `rage-diet`), **Intel Arc UMA** 720p handheld stability fixes, **brutal RAM & VRAM cuts**, **flicker-free desktop RTGI-Only / ChronoRT**, **emergency DRS rescue**, and a **brand-new cekcokGG Top Command Deck UI** completely redesigned away from VODKA's left-rail layout.

### Ultra-Light RAGE 9 Diet (Default) & PascalForge 4 GB (`--console ultra-light` / `pascal-4gb`)
- **Unified 3-Tier Profile UX (`low-end` [default] / `balanced` / `high`):** Streamlined profile selection in the F10 in-game menu and GUI Launcher while keeping full CLI profiles (`--console ultra-light`, `pascal-4gb`, `handheld`, `pc-optimized`, `series-s`, `series-x`).
- **7 New PascalForge & RAGE-Diet Crates (`crates/pascal-*`, `crates/rage-diet`, `shaders/pascal/`):** Wired `pascal-vram` (4 GB VRAM budget manager, mip pager, BC7→BC1 transcoder, Zero-BLAS policy), `pascal-mesh` (compute meshlet culler/expander), `pascal-gi` (Zero-DXR Radiance Cascades & SH clipmap fallback), `pascal-vrs-sw` (software stencil VRS + bilateral reconstruction), `pascal-scheduler` (barrier/queue/micro-draw scheduler), `pascal-fg-offload` (FSR 3 offload topology), and `rage-diet` (multi-tier RAGE 9 pass surgery).
- **Flicker-Free Desktop RTGI-Only & ChronoRT (`crates/larp-gpu/src/console.rs`, `shader_replace.rs`, `settings.rs`):**
  - Re-enabled flicker-free **RTGI-Only + ChronoRT (`120 m` RTGI / `250 m` lean reflections)** on desktop RTX while disabling odd-frame volumetric local-light skipping, 0-ray local RT shadows, and half-rate ChronoRT checkerboard by default on desktop RTX to eliminate night light/shadow flicker, disco GI/SSRO flicker, and interior sky-leak blowout.
  - Fixed highway shadow flicker (`rt_dynamic_shadows = on`, medium shadows), choppy particles (`particle_quality = medium`), broken sky clouds, VRAM relief `-2` muddy textures, and `122 ms` movement stutter.
  - Added crisp default AMD RCAS sharpening (`0.6` in `ultra-light`, `0.7` in `pascal-4gb`) and **15 FPS Emergency DRS Rescue** (`crates/larp-gpu/src/drs.rs`) plus velocity-aware DRS & positive mip-bias bandwidth relief.

### Brutal RAM, VRAM, Audio & Pipeline Optimizations
- **DX12 Explicit Residency & Memory Diet (`crates/larp-gpu/src/texheap.rs`, `pager.rs`, `cardmem.rs`, `drivercache.rs`):**
  - Added DX12 `SetResidencyPriority` (`LARP_RESIDENCY_PRIORITY`) and D3D12MA pool residency diet.
  - Aggressive RAM & VRAM caps for `ultra-light` and `pascal-4gb`: `8/16 MiB` texheap blocks, `0/32 MiB` arena keep, `5 GB / 3.45 GB` VRAM caps, `0-byte` dropped-mip cache, and continuous 30s DXCache working-set trimming.
- **DirectStorage RAM Diet & Audio DSP Bypass (`crates/larp-hle/src/modules/dstorage.rs`, `apu`):**
  - Capped DirectStorage worker/scratch RAM and added gentle background `LARP_RAM_TRIM`.
  - Added **`LARP_AUDIO_LITE`** acoustic convolution DSP bypass & worker thread caps to cut CPU frame overhead.
- **Smart Hot-Set Precompile & Deadlock Fix (`crates/larp-gpu/src/pipeline/make.rs`):**
  - Restored `LARP_HOT_PIPELINES` default ON in `ultra-light` / `pascal-4gb` and skipped bypassed volumetric/mesh pipelines.
  - Fixed loading hang/deadlock caused by `notify_one` waking capped workers and restored inline `REQUESTED` compilation on NVIDIA.
  - Added **4-frame staggered compute decimation** (`compute_throttle.rs`), safe **micro-geometry draw culling** (`draw_cull`), and **L1 `tablefill.rs` descriptor cache**.

### Intel Arc UMA Handheld Stability (`--console handheld`)
- **Auto-Disable VRS & XeSS-FG Boot Watchdog Fix (`vrs.rs`, `xefg.rs`):** Automatically disables VRS under `Asked::Auto` on Intel GPUs (`0x8086`) to prevent `igc-default64.dll` `0x887A0020` crashes, and disables auto XeSS-FG on boot to prevent 30s shader-compile watchdog crashes.
- **Bounded 15s Pipeline Wait on Intel Arc (`pipeline/make.rs`, `LARP_PIPELINE_WAIT_TIMEOUT_SECS`):** Prevents Intel `igc-default64.dll` compiler hangs on heavy compute shaders from deadlocking `larp-list` threads indefinitely, keeps `in_world_requested_cap >= 4` on Intel, and adds `LARP_WAIT_PIPELINES=1|0` override.
- **Handheld 720p & 16 GB UMA Tuning (`settings.rs`, `pager.rs`, `texheap.rs`, `pipeline/host.rs`, `blobs.rs`, `drivercache.rs`):** Lowered Handheld soft-default resolution to `1280×720`, pager target to `960 MiB`, texheap block to `8 MiB`, split null-PS mesh PSO stream (`StreamWithPs`/`StreamNoPs`), promoted pipeline blob cache stats to `INFO`/`WARN`, and skipped NVIDIA `DXCache` trimmer on Intel GPUs.

### Original cekcokGG UI Redesign & Codebase Cleanup
- **Brand-New cekcokGG Launcher Layout (`launcher/src/main.ts`, `launcher/src/shell.css`):** Replaced VODKA's left-rail sidebar + flat footer layout with an original **Top Command Deck** (`56px` integrated bar with brand emblem, clickable `v0.4.0` update pill, horizontal glass pill tabs, and window controls), **full-width centered canvas** (zero left sidebar), and a **floating glass bottom Command Dock** for telemetry + Play. Removed leftover VODKA community/Ko-fi links and fixed duplicate `TITLE_CASE` keys in `launcher/src/utils.ts`.
- **In-Game Overlay Polish (`overlay/perf.rs`, `settings/menu.rs`):** Replaced legacy `"VODKA"` fallback badge with `"v0.4"` and updated F10 Settings menu header to `cekcokGG v0.4` with clean `>Tab<` indicators.
- **Codebase Refactor & Dead-Code Cleanup:** Removed unused `crates/larp-gpu/src/uma_zerocopy.rs` module, guarded test-only `HANDHELD_SCRATCH_RETAIN_LIMIT` in `dstorage.rs` for zero Rust workspace compiler warnings, and removed dead sidebar CSS rules.

### CPU Frame-Prep, Root-Arg Shadowing & PGO Build Pipeline
- **Graphics root-argument dirty cache / redundancy elimination (`crates/larp-gpu/src/draw.rs`, `LARP_ROOT_ARG_SKIP=auto|1|0`):** Controls redundant `SetGraphicsRoot*` COM call elimination (descriptor tables, root CBV/SRV/UAV GPU VAs, and minimal dirty-span 32-bit root constants) — default ON in `pc-optimized`, `ultra-light`, `pascal-4gb`, and `handheld`, with explicit shadow-cache invalidation on `clear()`, `mark_replay_needed()`, root signature changes, foreign passes, descriptor heap switches, and list cuts.
- **Adaptive `sendprep` batch weight on `<= 8T` CPUs (`crates/larp-gpu/src/host/sendprep.rs`):** Raised default `min_weight` to `768` on `<= 8` logical CPUs (`256` on `> 8`; overridable via `LARP_SEND_AS_PREPARED_MIN_WEIGHT`).
- **Two-stage Fat LTO + PGO build workflow (`scripts/build-release.ps1`, `scripts/deploy-americas.ps1`):** Added `-PgoGenerate` and `-PgoUse <profdata|dir>` with automatic `llvm-profdata` merge + Fat LTO.

## 0.3.0 — Project Handheld (Intel Arc UMA), ChronoRT, VelocityVRS, cekcokGG UI Redesign & Auto-Runtimes

> **cekcokGG v0.3.0** is a landmark release unlocking **Handheld gameplay on Intel Arc 16 GB UMA devices** alongside major AAA engine upgrades (**VelocityVRS**, **ChronoRT**, **Native Async Compute on 8+ core CPUs**, **Vectorized `Load4/Store4` Heap Scatter**, **Reflex Hardware FPS Cap**, **E-Core isolation**, **Exact `dx.viewIdState` + `PSV0`**), a **full cekcokGG Obsidian/Ember/Cyan UI redesign** (in-game overlay + Tauri Launcher), **F10 Resolution selection**, and **pre-flight automatic runtime downloading**.

### Project Handheld — Intel Arc UMA (`--console handheld`)
- **Fixed fatal 128 MB UMA streaming bug (`crates/larp-gpu/src/host.rs`, `pager.rs`):** Queries `D3D12_FEATURE_DATA_ARCHITECTURE1::UMA` and `VendorId == 0x8086` (Intel); UMA iGPUs now report `SharedSystemMemory` / `LOCAL.Budget` instead of the 128 MB DVMT carveout so GTA VI's 10 streaming categories are no longer choked to 42 MB.
- **16 GB UMA Memory Diet (`cardmem.rs`, `pager.rs`, `mips.rs`, `shadow.rs`, `ownedslab.rs`, `rt.rs`, `sampler.rs`, `dstorage.rs`):** Auto-caps `card_budget` to `4.8 GiB` on 16 GB UMA, tightens `placement_cap` to `65%`, targets `1,400 MiB` streaming categories, `kept_mips = 0`, `shadow CARD_MOST = 256 MiB`, `RT positions = 128 MiB`, `ownedslab 4/16 MiB`, `LARP_ARENA_KEEP = 32 MiB`, `dstorage` 2 workers pinned to E-cores with 4 MiB scratch, and `MaxAnisotropy = 4`.
- **Auto-Intel Stack (`dlss.rs`, `dlssfg.rs`, `xefg.rs`, `pcsetup.rs`, `runtimes.rs`):** Automatically selects **Intel XeSS Performance (`960×540` → crisp `1920×1080` UI)** + **Intel XeSS-FG 2×** + **Intel XeLL** on Intel Arc / Handheld, removes the "NVIDIA only" blocker for Intel Arc in PC Setup, and auto-downloads `XeSS` DLLs.
- **Layer 4 Handheld 1080p RAGE Soft-Defaults (`crates/larp-hle/src/settings.rs`):** `1920×1080` + `XeSS Performance` + `XeSS-FG 2×`, `texture_detail = 2 levels down`, `draw_scale = 50%`, `crowd/traffic = 40%`, `water_reflection = 256×128`, `vehicle_hd = 1`, `ssro = 1`, `shadow_long_shadows = off` while keeping hardware RTGI ON (`low`) for zero indoor bloom bugs.

### ChronoRT & Universal RT Shader Optimization (`shaders/replace/`, `shader_replace.rs`)
- **Closed all remaining uncapped `0xFFFF` / `0xFFFFFFFF` RT loops across 23 shaders** (`ScreenProbes_TraceRays_*`, `RaytraceVBuffer_*`, `PPR_Raytrace`, `IrradianceCache_GatherVBuffer*`, `Primary_GatherVBuffer*`, `GatherAlphaVBuffer*`, `RTDistantLODLightShadow`, `CollisionRaytraced`).
- **Dynamic ChronoRT (`LARP_CHRONO_RT=1`, default ON in `Handheld`):** 4 specialized shader variants (`c4c0000000000001..4`) adding zero-ray collision skip + indoor-safe `120 m` `TMax` clamp & `8u` candidate cap on far screen-probe GI traces, tracked cleanly in `pipeline::manifest` identity.

### AAA Engine Enhancements & Playtest Fixes
- **Reverted `LARP_HOT_PIPELINES` default to `false` (`pipeline/make.rs`):** Restores full startup precompilation by default to eliminate mid-game PSO compilation stutters while keeping the fast `4 GiB` low-RAM compile-worker threshold (opt-in via `LARP_HOT_PIPELINES=1`).
- **VelocityVRS + Zero-Lock `sync_vrs()` (`vrs.rs`, `draw.rs`, `hooks.rs`):** Pre-built 3-tier immutable SRI bank (`Still` / `Moving` / `FastPan` with `2×4`/`4×2` outer corners) driven by per-frame camera angular & linear velocity with hysteresis; eliminated the per-draw global `RwLock` + `Arc::clone` bottleneck in `draw::State::sync_vrs()`.
- **Native Async Compute Restored on 8+ Core CPUs (`subrender.rs`):** Keeps `pc-optimized` default `subrender_workers = 5` across all CPU counts so RAGE's native async compute (`+14.2%` city 1% lows) stays ON.
- **GPU Sync & Upload Batching (`barriers.rs`, `host.rs`):** Zero-allocation compute `Barrier()` scratch buffers, narrowed coalesced texture & `PreludeWork::Fills` barriers, and vectorized 16-byte `Load4`/`Store4` `LARP_HEAP_SCATTER` (default ON in `pc-optimized`, threshold lowered to 32).
- **Latency, Streaming & DXIL Occupancy (`reflex.rs`, `frame.rs`, `placement.rs`, `dstorage.rs`, `sampler.rs`, `larp-shader`):** Wired NVIDIA Reflex hardware FPS limiter (`minimum_interval_us`), E-core / non-X3D-CCD isolation for background workers, zero-alloc `dstorage` scratch buffers + `FILE_FLAG_RANDOM_ACCESS`, adaptive `LARP_MAX_ANISO` (8× Turbo / 4× Handheld), and exact `dx.viewIdState` + `PSV0` `InputToOutputTable` dependence analysis validated by `dxil.dll`.

### cekcokGG UI Redesign, F10 Resolution & Pre-Flight Auto-Runtimes
- **F10 In-Game `Resolution` Setting:** Exposed all 16:9 & 16:10 resolutions right in F10 `Picture` (persists to `settings.ini`, applies on next start, preserves 16:10 ultrawide support).
- **Full cekcokGG UI Redesign:** New signature **cekcokGG** Obsidian Glass + Molten Ember (`#FF6B2B`) + Electric Vice Cyan (`#00E5FF`) theme across both the F9/F10 in-game overlay and Tauri GUI Launcher (with embedded `logo.png` in the sidebar).
- **Pre-Flight Auto Runtime Downloader (`apps/larp/src/runtimes.rs` & Launcher):** Automatically checks and downloads missing SHA-256-verified DLLs (`D3D12`, `SDL3`, `DLSS`/`Streamline`/`MFG`, `FSR`, `XeSS`) before game launch in Americas Launcher, CLI, and GUI Launcher (opt-out via `LARP_NO_AUTO_RUNTIMES=1`).

## 0.2.2 — Smart Hot-Set Pipeline Precompile & Faster Startup Compilation

> **cekcokGG v0.2.2** slashes startup pipeline compilation by **>90%** (`91,236` → `~2,682` compute + actually-drawn hot graphics pipelines) and removes the overly aggressive `12 GiB` compile-worker throttle so shader/PSO compilation is fast, slim, and bloat-free.

### Smart Hot-Set Pipeline Precompile (`LARP_HOT_PIPELINES`, Default On in `PC-Optimized`)
- **Hot-set usage tracking (`crates/larp-gpu/src/pipeline/created.rs`, `make.rs`):** Records every actually-drawn/dispatched pipeline key to `hot-pipelines.txt` beside the pipeline cache on first use (zero hot-path overhead).
- **Slim startup precompile (`LARP_HOT_PIPELINES=1` default under `pc-optimized`, opt-out via `LARP_HOT_PIPELINES=0`):**
  - Always precompiles **all compute pipelines (~2,682)** at startup so GPU culling, RT, lighting, and UI never stall or drop a pass.
  - Precompiles **only graphics pipelines present in `hot-pipelines.txt`** (and only actually-drawn quad-mask variants, not ~6,924 speculative variants), skipping ~85,000+ unused cold graphics permutations until first draw — cutting startup compilation, RAM allocations, and disk cache size by **>90%**.
- **Faster startup worker scaling (`crates/larp-gpu/src/pipeline/make.rs`):** Lowered the `pc-optimized` low-RAM 2-worker compile cap threshold from `12 GiB` to **`4 GiB`** free physical RAM so PCs with 5–11 GB free RAM compile at full `4–8` thread speed instead of throttling to 2 threads.

## 0.2.1 — Turbo / Max-FPS Preset & Aggressive Foveated VRS++

> **cekcokGG v0.2.1** introduces **Turbo / Max-FPS Mode** (**enabled by default** under **PC-Optimized**, opt-out via the Launcher toggle or `LARP_TURBO=0`) and **Aggressive Foveated VRS++** (`LARP_VRS=foveated-aggressive`) — stacking imperceptible RAGE visual cuts, automatic **Hybrid RT Lite** (with authentic hardware RTGI always ON and zero indoor bloom bugs), and tighter peripheral Variable Rate Shading for maximum FPS out of the box.

### Turbo / Max-FPS Mode (`LARP_TURBO`, Default On in `PC-Optimized`)
- **Layer 3 imperceptible RAGE engine soft-defaults (`crates/larp-hle/src/settings.rs`):** When **Turbo** is active (default on in `--console pc-optimized`, or forced with `LARP_TURBO=1`; opt-out via `LARP_TURBO=0` or the Launcher toggle), cekcokGG trims high-cost micro-details with negligible visual impact while keeping RTGI, denoisers, and Rockstar art-direction post-FX intact:
  - `tree_tessellation_enabled = off`, `shadow_grass_shadows = off`, `draw_scale = 85%`, `volumetrics_quality = low`, `hair_simulation_quality = low`, `deepsurface_quality = low`, `imposter_quality = low`, `decal_quality = low`, `particle_quality = low`.
  - Strict precedence is always preserved: explicit `LARP_*` env vars > explicit `settings.ini` / F10 menu choices > Layer 3 Turbo > Layer 2 RT Lite > Layer 1 PC-Optimized > stock title defaults.
- **Automatic Hybrid RT Lite synergy (`crates/larp-gpu/src/rt.rs`):** Turbo automatically engages **Hybrid RT Lite** (keeping RTGI ON while shifting secondary RT shadows/reflections to native raster & screen-space fallbacks + `256 MiB` RT positions cap) unless the user explicitly opts out with `LARP_RT_LITE=0`.
- **Compact F9 HUD badge (`crates/larp-gpu/src/overlay/perf.rs`):** Displays a compact `VRS++·TB` / `TURBO` indicator alongside the active profile.

### Aggressive Foveated VRS++ (`LARP_VRS=foveated-aggressive`)
- **Tighter Tier-2 Foveated Shading Rate Image (`crates/larp-gpu/src/vrs.rs`):** Keeps the central `1×1` native-sharp focus ellipse at radius `0.55` (vs `0.68` in standard `foveated`), transitions through a `2×1`/`1×2` mid-periphery ring across `0.55..=0.76`, and applies `2×2` coarse shading across outer borders (`> 0.76`) for greater pixel-shading savings.
- **Auto VRS resolution:** When `LARP_VRS=auto` (or unset), cekcokGG automatically selects **Dynamic VRS++ (`foveated-aggressive`)** when Turbo is active, **Dynamic VRS+ (`foveated`)** in non-Turbo `pc-optimized`, and **Native VRS Only (`on`)** on stock profiles. Displays `VRS++` on the live F9 HUD.

### Launcher v0.2.1
- **New Turbo / Max-FPS Mode toggle (`cekcokgg-launcher.exe`):** Exposed in both **Quick Settings** (Play tab) and **Settings → Graphics**, enabled by default (`LARP_TURBO=1` when on, `LARP_TURBO=0` when toggled off to override the `pc-optimized` engine default).
- **Updated Variable Rate Shading selector:** Added **Dynamic VRS++ (Aggressive Foveated)** (`foveated-aggressive`) alongside **Auto (VRS+ in PC-Opt / VRS++ in Turbo)**, **Dynamic VRS+ (Foveated)**, **Native VRS Only**, and **Off**.

## 0.2.0 — Dynamic VRS+, Hybrid RT Lite, Shader Optimizations & Native CPU Build

> **cekcokGG v0.2.0** delivers our first major low-usage GPU & VRAM breakthrough release on top of **PC-Optimized Mode**, adding **Hardware Variable Rate Shading & Dynamic Foveated VRS+**, **Hybrid "RT Lite" Mode** for entry-level RTX cards (RTX 2060 / 3050 6 GB), **Visual-Safe RAGE Engine Soft-Defaults**, **RT Alpha-Test Candidate Caps**, and **`-NativeCpu` host-tuned builds** — all while preserving authentic RTGI lighting with zero indoor bloom regressions.

### Hardware Variable Rate Shading & Dynamic VRS+ (`LARP_VRS`)
- **Native `RSSetShadingRate` forwarding + Tier-2 Foveated Shading Rate Image (`crates/larp-gpu/src/vrs.rs`):** Forwards RAGE's native VRS calls (`ID3D12GraphicsCommandList5`) and layers cekcokGG's Tier-2 Foveated Shading Rate Image onto eligible full-resolution scene color passes (`1×1` native sharpness across the inner ~68% focus ellipse, `2×1`/`1×2` across the mid-periphery ring, and `2×2` in the far outer corners for 1/4 pixel-shader cost).
- **Smart profile defaults (`LARP_VRS=auto|foveated|on|off`):** `auto` enables **Dynamic VRS+ (Foveated)** automatically under `--console pc-optimized` and **Native VRS Only** on stock profiles. Never binds on depth/shadow passes, tiny render targets, or larger UI planes.
- **Live F9 HUD badge:** Displays `VRS+` (Tier-2 foveated) or `VRS` (native Tier-1/passthrough) when active.

### Hybrid "RT Lite" Mode (`LARP_RT_LITE=1`) & Smart RT VRAM Tuning
- **Low-end RTX breakthrough (+15–35% FPS, −300–600 MB VRAM, zero indoor bloom bugs):** Keeps hardware RTGI **ON** (`global_illumination_quality = low`) to preserve authentic indoor/outdoor bounce lighting while shifting secondary RT shadows and reflections to RAGE's native raster and screen-space fallbacks (`bvh_quality = low`, `rt_directional_shadows = low`, `rt_local_shadows = low`, `rt_lod_light_shadows = off`, `rt_dynamic_shadows = off`, `reflection_quality = low`, `ssro_sample_count = 2`, `water_reflection_res = 512×256`, `vehicle_hd_count = 3`). Explicit `settings.ini` or `LARP_*` user settings always take precedence.
- **Smart RT positions pool cap (`256 MiB`):** Automatically lowers the default sparse RT positions virtual cap from `512 MiB` to `256 MiB` on `< 7 GiB` GPUs or when **RT Lite** is enabled in `pc-optimized` mode (respecting explicit `LARP_RT_POSITIONS_MB`).
- **Live F9 HUD indicator:** Displays an `RT-Lite` tag alongside the active profile.

### Visual-Safe RAGE Soft-Defaults (Phase 3) & RT Shader Optimizations
- **Visual-safe RAGE engine soft-defaults (`LARP_PC_OPT_RAGE_TUNING`, default on in `pc-optimized`):** Automatically sets unset micro-cost engine knobs (`vrs_enabled = on`, `volumetrics_raymarch_resolution_unclamped = off`, `shadow_particle_shadows = off`, `rt_lod_light_shadows = off`, `max_tex_upgrades_per_frame = 8`, `lens_flares_screen_res_div_exponent = 2`) without overriding any user-configured `settings.ini` values or altering core RTGI/art-direction post-FX.
- **RT Alpha-Test Candidate Cap & shader micro-optimizations (`shaders/replace/`):** Tightens the ray-traced shadow alpha-test `Proceed()` loop ceiling in `trace_shadow_rays.hlsli` from `65,535` (`0xFFFF`) to a visually identical cap to eliminate heavy RT warp divergence on palm foliage and fences, plus safe DXR ray-flag & replacement-shader optimizations verified via DXC.

### Launcher v0.2.0 & `-NativeCpu` Build Pipeline
- **New Graphics controls in `cekcokgg-launcher.exe`:** Added **Variable Rate Shading (VRS)** selector (`Auto`, `Dynamic VRS+ (Foveated)`, `Native VRS Only`, `Off`) in **Settings → Graphics** and **Hybrid RT Lite (Low-End RTX)** toggle in both **Quick Settings** and **Settings → Graphics**.
- **6 GB VRAM PC Setup guidance:** PC Setup now recommends trying **Hybrid RT Lite** on `< 7 GB` GPUs (RTX 2060 / 3050 6 GB) for an extra 300–600 MB VRAM and +15–35% FPS while keeping authentic RTGI.
- **Host-tuned `-NativeCpu` builds:** Added `-NativeCpu` to `scripts/build-release.ps1` and `scripts/deploy-americas.ps1` (`-C target-cpu=native` for local machine instruction-set & scheduler tuning; default remains portable `-C target-cpu=x86-64-v3`).

## 0.1.0 — cekcokGG Initial Release & PC-Optimized Mode

> **cekcokGG v0.1.0** is the initial standalone release of **cekcokGG**, forked from upstream **VODKA v0.5.5** (`GPL-3.0-or-later`), introducing **PC-Optimized Mode** (`--console pc-optimized`), full cekcokGG rebranding and brand assets, Americas Launcher integration, and workspace/launcher cleanup.

### PC-Optimized Mode (`--console pc-optimized`)
- **New 3rd Console Profile (`PC-Optimized (cekcokGG)`):** Built on the Series S guest identity (`0x60`) and tuned specifically for desktop PC hardware without sacrificing visual authenticity. Now the default profile in the GUI launcher and recommended by **PC Setup** on `< 11 GB` VRAM GPUs (replacing static `-2 levels` texture downgrades).
- **Hardware-adaptive CPU threading (`Subrender Workers = Auto`):** Automatically selects `5` command-recording threads on `<= 12` logical-CPU systems (preserving RAGE's native async compute and avoiding 4C/6C CPU oversubscription) and `8` threads on `>= 13` logical-CPU systems. Explicit `LARP_SUBRENDER_WORKERS` (`5..=8`) overrides are still respected.
- **Tiered tight-VRAM shield:** Adapts memory-pressure budgets for 6–10 GB GPUs to prevent device-removed resets (`0x887A0005`) and late-session FPS collapses.
- **Hysteresis auto texture-drop:** Applies temporary texture mip relief only when live VRAM pressure crosses high-water thresholds and restores full texture sharpness cleanly once headroom returns.
- **Continuous DXCache trimmer:** Periodically trims NVIDIA shader-cache working-set growth during long play sessions to keep RAM and VRAM usage stable.
- **Visual authenticity guarantees:** Keeps original RTGI, lighting, shadows, and sharp full-resolution textures intact whenever VRAM headroom allows, while keeping Series S Native/DLAA crash guards active.

### cekcokGG Rebrand, Refactor & Packaging
- **Project rebrand & version baseline (`v0.1.0`):** Unified workspace, launcher manifests (`package.json`, `Cargo.toml`, `tauri.conf.json`), and changelog on `v0.1.0`; renamed deliverables to `cekcokgg.exe`, `cekcokgg-launcher.exe`, and `cekcokgg-win64.zip` with `CEKCOKGG_BUILD_ID` verification in `scripts/build-release.ps1`.
- **Americas Launcher deployment:** Added `scripts/deploy-americas.ps1` (`-Build` optional) to deploy `cekcokgg.exe` and `shader-replace\` directly into `%LOCALAPPDATA%\AmericasLauncher\sources\cekcokgg\target\release`.
- **Brand assets & repository cleanup:** Added cekcokGG banner/icon assets, streamlined `README.md`, and removed upstream VODKA-only mirror/issue-bot scripts and workflows.

---

## Upstream VODKA History

### 0.5.5 — Warm Pipeline Manifest, Red Smoke Fix, Ray Reconstruction Moiré Fix, 16:10 & Languages

> **First launch after upgrading (~5–7 min one-time, >92% cache preserved):** Fixing the `narrow_guarded_selects` shader compiler bug triggers a one-time CPU DXIL re-translation and recompiles only the ~5% of pipelines (`~5,520` of `107,356`) whose DXIL actually changed — **over 92% of your existing D3D12 pipeline blobs remain cached on disk**. Every launch after that uses the new **Warm Pipeline Manifest** (`warm-manifest-v1.bin`) and completes startup in **~10 seconds**.

### Startup Speed & Pipeline Caching
- **Near-instant warm launches via `warm-manifest-v1.bin` (ported from `larpcity/larp`):**
  - Persists a validated mapping from title pipeline keys to on-disk blob hashes (`crates/larp-gpu/src/pipeline/manifest.rs`), skipping ~97% of already-cached graphics pipelines (`~104,665` of `107,356` in ~70 ms) without re-translating shaders or rebuilding host descriptions (`LARP_WARM_MANIFEST=0|1|verify`, default on).
- **Hide "Compiling pipelines" banner option (#223):**
  - Added **Hide Compiling Pipelines Banner** in **Settings → Graphics** (`LARP_HIDE_PIPELINE_BANNER=1`) to hide the top-of-screen banner while background compilation continues.

### Visual & Shader Fixes
- **Fixed red/orange smoke & explosions at night and indoors (#222 — huge credit to Heyguys34 for isolating `6a17862db2c70793` and the `FOLD` pass):**
  - Fixed a live-arm corruption bug in `narrow_guarded_selects()` (`crates/larp-shader/src/emit/bitcode/opt.rs`) where dead `select` instructions (`uses == 0`) mutated operands shared with live arms during the backward pass, stripping the `Texture3D` volumetric ambient Red channel on `ptfx_PS_alphathreshold_mv_uvdistort` and ~5,500 affected pipeline permutations.
- **Fixed bright screen-door moiré in DLSS Ray Reconstruction (PR #242 by @Jaerin):**
  - Preserved the signed normal-to-view dot product in `crates/larp-gpu/src/rr/convert.rs` and clamped `saturate(abs(NoV))` inside `EnvBRDFApprox2` so back-facing normals no longer collapse to grazing angles.
- **Cleaned retired shader overrides from the release package (#227):**
  - Excluded 13 retired `.dxil` files from `cekcokgg-win64.zip` (now ships 163 active shaders instead of 176).

### Frame Generation & Display
- **Fixed `frame_generator = xess` in `settings.ini` silently falling back to DLSS FG (#265):**
  - `dlssfg::ask_generator()` now retains `3` (`xess`) and `xefg::asked()` falls back to `settings.ini` when `LARP_XESS_FG` is unset.
- **Cleaner DLSS-G re-arm & fewer sync-present mutex skips (#227):**
  - Split `dlssg_rearm()` into a clean two-frame `Off → On` transition to eliminate same-frame duplicate `slDLSSGSetOptions` calls.
- **16:10 resolutions & auto-ultrawide support (PR #233 by @SixEyedVixen):**
  - Added `3840×2400`, `2560×1600`, `1920×1200`, `1680×1050`, and `1280×800` presets with automatic `larp-ultrawide` scaling and proper UI plane backbuffer budgeting.
- **Dynamic Default resolution label (#227):**
  - Resolution dropdown now shows `Default (3840×2160 · Series X)` or `Default (1920×1080 · Series S)` dynamically based on the active console profile.

### Languages, Controls & Launcher Quality-of-Life
- **In-game Language selector + 12-language Launcher UI (#231, building on PR #137 by @megumiss):**
  - Added **Game Language** in **Settings → Game & Paths** (`LARP_GAME_LANGUAGE`, supporting all 13 GTA VI locales via `GetUserDefaultLocaleName` and `XPackageGetUserLocale`).
  - Added **Launcher Language** selector supporting 12 languages: English, Simplified Chinese, Traditional Chinese, Spanish, Portuguese (Brazil), French, German, Russian, Italian, Polish, Turkish, and Korean.
- **Auto-minimize launcher while playing:**
  - Automatically minimizes `cekcokgg-launcher.exe` when the game starts and restores it on exit (default on; helps prevent WebView2 from interfering with NVIDIA Instant Replay / ShadowPlay).
- **Configurable Texture Retention Cache Budget in Launcher (#263):**
  - Exposed **Texture Retention Cache Budget (MiB)** (`LARP_KEPT_MIPS_MB`) under **Settings → Advanced** so 16–32 GB GPUs can keep more streamed texture mips resident in VRAM.
- **Right-stick minigame KBM prompts & control-enabled detection:**
  - Replaced `(R)` right-stick prompt glyphs in KBM mode with `Mouse` / directional mouse labels (`crates/larp-game/src/prompts.rs`) and upgraded `native_actions.rs` to check GTA VI's per-control resolved enabled bit (`[control + 0x158] & 2`).

## 0.5.4 — 8 GB VRAM DLSS Frame Gen Hotfix, 32 GB Compile RAM Guard & PC Setup Pagefile Fix (No Shader Recompile)

Drop-in hotfix over `v0.5.3` with **zero shader or pipeline cache invalidation** (all `v0.5.3` compiled shaders and pipelines stay intact):

- **Fixed DLSS Frame Generation shutting itself off past ~7 GB VRAM on 8 GB GPUs:**
  - Accepted `sl::Result::eWarnOutOfVRAM` (`39`) in `slDLSSGGetState` alongside `slDLSSGSetOptions` (`dlssg_result_ok`). Previously, Streamline's non-fatal VRAM warning made `dlssg_state()` return `None`, causing the stuck-FG watchdog to shut off working DLSS Frame Generation every 90 frames.
- **Fixed physical RAM exhaustion / pagefile thrashing during startup pipeline compilation on 32 GB PCs (#239):**
  - `wait_for_commit_headroom` now monitors both virtual commit (`ullAvailPageFile`) and available physical RAM (`ullAvailPhys`), throttling extra bulk compile workers whenever either drops below 2 GiB until both recover above 3 GiB, and caps default 32 GB RAM worker concurrency at 8.
- **Fixed false PC Setup pagefile free-space warning when the pagefile is on a non-`C:` drive (#236):**
  - PC Setup now reads the actual configured drive(s) from Windows `PagingFiles` / `ExistingPageFiles` instead of always checking free space on `C:`.

## 0.5.3 — Stability, Mouse Smoothness, Visual Fixes, GPU Crash Prevention & Faster Startup Compiles

> **Partial pipeline rebuild on first launch:** The mirror makeup shader fix (`larpcity/larp` #3260 + #3261) triggers a quick one-time CPU DXIL re-translation and rebuilds ~6,000 affected pipelines through the GPU driver (~93% of existing pipeline blobs remain cached on disk). Startup worker scaling has also been upgraded to speed up that rebuild.

### Mouse & Camera Smoothness
- **Fixed mouse camera stepping/stutter at locked frame rates:**
  - Spawned a dedicated `HWND_MESSAGE` raw-input thread (`vodka-raw-mouse`, `RIDEV_INPUTSINK`) so raw mouse reports accumulate in real time instead of beating against the title's once-per-frame `PeekMessageA` pump (`LARP_MOUSE_RAW_THREAD=0` opt-out, automatic fallback).
  - Packed `(dx, dy)` into an indivisible lock-free `AtomicPair` and extended multi-camera latch sharing across the same engine tick (`ENGINE_TIME_MS`).
- **Fixed fast mouse-turn motion-vector breakup (#117 — ported from `larpcity/larp` PR #3362 / SASKOMANDO):**
  - Removed the title's ~330 deg/s camera turn-rate clamp (`0x87_52D4`, opt-out `LARP_TURN_LIMIT=1`) so DLSS/XeSS and Frame Generation get accurate motion vectors during quick flicks.

### Visual Fixes
- **Fixed mirror makeup turning faces dark and glossy (#199 — ported from `larpcity/larp` PRs #3260 + #3261 by @iPixzl):**
  - Routed compact pixel exports to the enabled `SV_Target` rows (`CB_SHADER_MASK`) and bounded the decoration blur's scalar table SRV reads so out-of-bounds reads return zero as on console.
- **Fixed blue/red/purple haloing & outlines around water and edges (#215 — ported from `larpcity/larp` #1816 by @hasmangreg & @ivorycrayon):**
  - Bounded host alias-pool overlaps to each pair's common console bytes scaled to host size (`LARP_ALIAS_OVERLAP_LIMIT`, default on).

### Stability, Crashes & GPU Device-Removed Prevention
- **Fixed GPU device-removed (`0x887A0005` / `0x887A0006`) & async-compute illegal state barriers (#206, #165, #220):**
  - Stopped `PreludeWork::Fills`, `card_constants_at`, and `own_use`/`own_back` from emitting graphics-only resource states (`GENERIC_READ`, `PIXEL_SHADER_RESOURCE`, etc.) on `D3D12_COMMAND_LIST_TYPE_COMPUTE` command lists, hardened compute enhanced-barrier sanitization, and added an **Async Compute Queue** toggle in **Settings → Advanced** (`LARP_ASYNC_COMPUTE=0` when off).
  - Ported 11 upstream stability fixes from `larp` / Clancy `v1.7.1`: cross-queue RT ordering (`rt_read`/`rt_write` in `Touch::meet`), `PERFORM_UPDATE` BLAS geometry/flag validation (`#5464`), owned `Shifts<B>` backing buffers + `VIEW_SLACK = 4096` for typed buffer views (`#5488`/`#5522`), post-refresh `HeapPass` stamp publication (`#5504`), relay-merge `write_mapped`/`take_stored` + off-lock shadow retirement (`#5122`/`#5470`), `wcheap` read-lock unlock guard (`#5466`), unaligned `Bytecode` reads in `create_stream` (`#5473`), `QueuedRequest` `IDStorageFile` lifetime pins (`#5461`), and `xasync` completion queue/routine retention (`#5490`).
- **Fixed pipeline compilation worker deadlock on low commit headroom (PR #209 adapted, thanks @Ioneelll):**
  - Moved `wait_for_commit_headroom` before popping work so workers `>= 2` never sleep while holding queued pipelines, exiting cleanly once bulk startup finishes (`COMMIT_LOW_BYTES = 2 GiB`, `RESUME_BYTES = 3 GiB`).
- **Faster & safer startup pipeline compilation (ported from `larpcity/larp`):**
  - Scales startup menu-hold workers up to 100% of logical cores capped by installed RAM (4 on 16 GB, 6 on 24 GB, 12 on 32 GB, 16 on 64 GB, 24 on >64 GB; extra burst threads exit once gameplay begins) and accepts `LARP_PRELOAD_THREADS` / `LARP_PRELOAD_CPU` alongside `LARP_PIPELINE_WORKERS`.
- **Fixed 8 GB VRAM FPS collapse after 15–20 minutes (#210 — PR #186 by @Pharex38):**
  - Restored `D3D12_RESIDENCY_PRIORITY_HIGH` on alias-pool heaps for `<10 GiB` GPUs (`LARP_RESIDENCY_ALIAS_POOL`, default on).
- **Fixed XeSS FG + NVIDIA Reflex sleeper contention (#224):**
  - Automatically pauses raw NVAPI Reflex while Intel XeSS Frame Generation runs its own XeLL pacer (`LARP_REFLEX_WITH_XEFG=1` opt-in override).
- **Fixed DLSS-G stuck recovery & out-of-VRAM error code (#205, thanks @ghosted111):**
  - Corrected `RESULT_WARN_OUT_OF_VRAM` from `24` (`eErrorExceptionHandler`) back to `39` (`eWarnOutOfVRAM`), fed persistent `dlssg_state() == None` failures into stuck-FG recovery, and logged `dlssg_rearm()` results.
- **Fixed MFG-Unlocker 3×/4× detection on RTX 20/30/40 (#198, thanks @ancodctrl):**
  - Detects loaded MFG-Unlocker DLLs so 3×/4× stays selectable on older RTX cards (`LARP_MFG_STREAMLINE_MOST=1` opt-out, while still honoring `stepped_down_max`).
- **Fixed live F10 frame-rate cap changes applying the previous value (#219, thanks @41437y):**
  - `apply_live_fps()` now applies the new interval immediately and guards against stale `SetFrameIntervalX` calls from the title during commit.
- **Fixed DirectStorage audio/streaming slowdown on busy CPUs (#185, thanks @zaafonin):**
  - Restored decompression worker priority to `THREAD_PRIORITY_NORMAL` (while keeping audio threads protected at `HIGHEST` / `TIME_CRITICAL`).
- **Slab backing for oversized ray-tracing BLAS (#158 — RT fix from PR #178 by @Jaerin):**
  - Added dedicated slab backing for oversized bottom-level RT acceleration structures while keeping `LARP_WAIT_PIPELINES` non-blocking by default.
- **Fixed 1 px-short borderless window when tearing is disabled (#207 — PR #196 by @endcerro):**
  - Stopped `LARP_NO_TEARING` and oversized swap chains from forcing the 1 px-short composed borderless mode (`LARP_BORDERLESS_COMPOSED=1` opt-in).
- **Cross-platform release zip entry paths (PR #179 by @endcerro):**
  - Release archives now use forward-slash `/` paths cleanly on Windows PowerShell 5.1.

## 0.5.2 — DLSS Frame Gen Pacing Fix, Explicit VSync, Deferred-List Crash Fix, RT Compaction, Weather Fix & Community PRs (No Full Shader Recompile)

Drop-in update over `v0.5.0`/`v0.5.1` with **zero shader-translator cache invalidation** (all `v0.5.0` compiled shaders stay intact; only the single particle light-atlas replacement shader `2561af9577c47289` recompiles):

- **Fixed DLSS Frame Generation pacing, camera jumpiness, random cut-outs & inflated FPS overlay (#156, #157, #161):**
  - Restored the proven Streamline 2-buffer swap-chain and tagging path (re-enabling RTX 50 hardware flip metering and eliminating the `v0.5.0` sync-present mutex sawtooth), with optional `LARP_SL_BUFFERS` (`2..=8`, default `2`).
  - Expanded the DLSS-G input copy ring (`COPY_SLOTS = 12`), persisted `slDLSSGSetOptions` step-down so Ada/Ampere cards never churn options per present, auto-promoted Reflex `Off -> On` while DLSS FG is active, disabled Streamline debug text, cleanly disabled DLSS-G during `ResizeBuffers`, and replaced fabricated generated-frame counts with a honest 5-present post-rearm grace window.
- **Explicit VSync toggle + Streamline DLSS-G VSync support (#145, thanks @thesedperson):**
  - Added a dedicated **VSync** toggle (`LARP_VSYNC=1`) beside **Allow Tearing** in **Settings → Graphics**.
  - Wired `is_vsync_support_available` from `slDLSSGGetState` and switched presents to `Present(1, 0)` when VSync is on and supported (including Streamline DLSS-G), logging `tearing`, `vsync`, and `sync_interval`.
- **Fixed background / minimized crash in `nvwgf2umx.dll` on deferred list threads (`0xC0000005`):**
  - Pinned every COM object pointer (`Pipeline`, `Resource`, `Heap`, `Signature`, query heaps, barriers, copy textures) recorded into deferred command lists (`thin.rs`) via `IUnknown::AddRef` until translation finishes or drops.
- **Fixed cars vanishing when shot/crashed & RT copy refusals (#158, #66, #164 — PR #154 by @NAJEMWEHBE):**
  - Preserved `Structure::compactable` across in-place RT acceleration-structure updates, kept custom user `LARP_*` environment overrides intact (#57), and added `pnpm` preflight checks to `build-release.ps1` (#128).
- **Fixed 32 GB RAM exhaustion during shader/pipeline compilation (#149, #129 — PR #153 by @NAJEMWEHBE):**
  - Bounded the pipeline blob writer queue (`min(256 MiB, commit_headroom / 8)`) with Condvar backpressure and shared a single D3D12 device across offline shader preparation.
- **Ray Reconstruction descriptor ring & tight-budget VRAM headroom (#114, #99 — PR #150 by @NAJEMWEHBE):**
  - Replaced per-frame `CreateDescriptorHeap` + destroy in RR G-buffer conversion with a persistent shader-visible descriptor heap ring, lazy optional guides, and reserved tight-budget VRAM headroom.
- **DLSS / CPU polish (#67, #88, #40 — PR #151 by @NAJEMWEHBE) & particle light-atlas `precise` restore (#106 — PR #152 by @NAJEMWEHBE):**
  - Monotonic `DLSS_MOST` (never transiently drops 4× on resume), non-finite/non-positive `pre_exposure` sanitization, direct `list7.OMSetDepthBounds` (no per-call `QueryInterface`), zero-alloc stack tag arrays in `streamline::tag()`, and restored 1,721 `precise` qualifiers on `2561af9577c47289.compute.hlsl`.
- **Automatic foreign `shader-replace` safety & PC Setup cleanup:**
  - Automatically falls back to the unreplaced translated shader if D3D12 refuses a root signature or PSO using a foreign/stale `shader-replace` override, and flags foreign shader packs in **PC Setup** with one-click **Remove foreign shaders**.
- **Experimental Dynamic Weather Fix (opt-in, off by default):**
  - Ported from `sov87/larp-weather-fix` & LarpCity PR #3715 (`@sov87`, `@maxdoorman`, GPL-3.0-or-later) with atomic 11-hook install and full rollback on partial failure. Enable under **Settings → Game → Dynamic Weather Fix (Experimental)** (`LARP_WEATHER_FIX=1`).
- **Launcher & XeSS UX polish:**
  - Clarified Intel's hardware 2× cap for XeSS Frame Generation on NVIDIA/AMD GPUs (3×/4× require Intel Arc), auto-clamped 3×/4× to 2× in the launcher for FSR and non-Intel XeSS, and removed the broken `Ray Tracing: Off` toggle (migrating legacy `rt: "off"` configs to hardware RT).

## 0.5.1 — Audio Crackling & Frame-Pacing Hotfix (No Shader Recompile)

Drop-in hotfix over `v0.5.0` with **zero shader-cache or PSO-cache invalidation** (all `v0.5.0` compiled shaders stay intact):

- **Fixed audio crackling regression on 6-core / busy CPUs:**
  - `placement::SetThreadPriority` now always preserves `THREAD_PRIORITY_TIME_CRITICAL` so the game's real-time audio mixer is never clamped down to `ABOVE_NORMAL` on `<=12T` CPUs.
  - Restored `THREAD_PRIORITY_HIGHEST` for `larp-apu` (Opus audio decode) and `larp-dsp` (FFT convolution reverb) on all CPUs so heavy render/translator threads never preempt audio.
- **Fixed frame pacing & micro-stutter across 30/40/60 FPS caps and 8C+ CPUs:**
  - Restored frame-cap `SPIN_MARGIN` from `250 µs` back to `1500 µs` (`1.5 ms`) to absorb Windows `sleep()` timer overshoot for smooth capped frame pacing.
  - Restored `larp-relay` (GPU submit) and `larp-land` (fence landing) worker priority to `ABOVE_NORMAL` on `<=12T` CPUs and full MMCSS `"Games"` on `>12T` CPUs instead of dropping them to `NORMAL`.
  - Ported LarpCity `#5602`: raised `fence_wait_detour` `WaitOnAddress` safety-net timeout from `1 ms` to `25 ms`, eliminating tens of thousands of spurious 1 ms OS timer wakeups per session.
  - Restored DirectStorage decompression workers to `BELOW_NORMAL` priority so streaming bursts never preempt frame submission or audio.

## 0.5.0 — Massive City CPU Speedup (+27%), Intel XeSS 3.0.2 (SR & FG), RTX 50 White Cutscenes Fix & NVIDIA Visual Overhaul

> **One-time shader recompile:** This release includes DXIL compiler optimizations and the RTX 50 auto-exposure fix, so your shader cache will rebuild once after updating (click **Prepare Shaders** before playing). All saves, settings, and runtimes stay intact.

### Major Performance (+27.1% CPU-bound City FPS)
Measured in symmetric alternating A/B runs vs `v0.4.15` on an RTX 3070 + 6C/12T CPU (Series S, RT Hardware):
- **City Spin (CPU-bound, 720p DLSS Ultra Perf):** `30.60 → 38.90 FPS` (**+27.1%**), 1% low `28.10 → 34.80 FPS` (**+23.8%**), median CPU frame prep `9.00 → 5.90 ms` (**−34.4%**).
- **City Spin (1080p DLSS Quality):** `28.70 → 31.20 FPS` (**+8.7%**), 1% low `26.00 → 28.70 FPS` (**+10.4%**), median CPU frame prep `9.60 → 5.10 ms` (**−46.9%**).
- **Prologue (GPU-bound, 1080p DLSS Quality):** `50.20 → 51.40 FPS` (**+2.4%**).
- **What's under the hood:**
  - Multi-threaded deferred command lists + true async compute queue enabled by default, batch-stealing `thin::submitted` with priority promotion, lock-free `HostHeap::make_from` / `resource::hosted` / `DONE_WAITERS`, and `WaitOnAddress` fence waits.
  - Zero-copy standing descriptor table fast path, `byte_views` SRV cache (~2,500 SRVs/frame), `HostList` MRU/dirty-mask tracking, minimal-span `SetRoot32BitConstants`, sharded barrier-aware heap-feed coalescing, O(1) wave-batched `mips_send`, and 128-byte unrolled AVX2 `safecopy`.
  - 6-core scheduler pack (bounded watch backoff, empirical 6-translator default, 4-class DirectStorage priority, ToolHelp32 D3D Background Thread throttling, `NtQuery` overlay telemetry) and 8 GB VRAM shield (cold-residency tuning + fixed `0x887A0001` illegal `SetResidencyPriority` on placed mips).
  - Shader compiler upgrades: OceanDrive `fold_simple_diamonds` + 4-lane descriptor loads, CFG simplification (`#3758`), parallel shader indexing, and cold-compile dedup (`#4434`).

### Intel XeSS 3.0.2 Super Resolution & Frame Generation (2×–4×)
- **Full Intel XeSS 3.0.2 support:** Works on **NVIDIA GPUs** as well as Intel/AMD. Includes **XeSS Super Resolution** and **XeSS Frame Generation (2×, 3×, 4×)** with **1-click Install XeSS** in the launcher (Play, Settings, and Runtimes, verified via pinned SHA-256).
- **Recommended Frame Generation:** In testing on NVIDIA GPUs, **XeSS Frame Generation** currently delivers the smoothest frame pacing and cleanest horizontal camera pans compared to DLSS FG and FSR FG.
- **Streamline DLSS-G overhaul:** Upgraded Streamline swap chains to 4 back buffers (`LARP_SL_BUFFERS`, default `4`), proxied direct command queue + DXGI factory, automatic NVIDIA Reflex On when DLSS FG is active, `use_markers_to_optimize = false`, `VALID_UNTIL_PRESENT` tagging, and validated camera/projection constants (`LARP_SLFG_NO_CAMERA=1` toggle) + Alt-Tab and map-screen auto re-arm (`#67`).

### Visual & Stability Fixes
- **RTX 50 white cutscenes / auto-exposure runaway fixed (PR #142 by @nuntax; fixes #39, #40, #54, #90, #115, #146):** Stops `narrow_raw_loads` from shifting leading components on wide `rawBufferLoad` calls, fixing solid-white 21:9 letterboxed cutscenes on Blackwell / 610.x drivers while keeping trailing-component trimming.
- **NVIDIA black objects, tree model swapping & flickering fixed (#109, #31, #63):** Retired 13 hand-written graphics-stage shader replacements that lacked the `#2811` `USER_ZERO` fix and added automatic stale-shader pruning during launcher updates (all 92 compute replacements remain active).
- **Unbounded commit charge during shader/pipeline compilation fixed (#129):** Throttles bulk pipeline compilation workers automatically whenever Windows available commit headroom runs low (plus `LARP_PIPELINE_WORKERS` override).
- **Ray-traced sunlight leaks indoors fixed (#66):** Applied `fast_trace_flags` only to TLAS ray queries instead of BLAS geometry.
- **Prevent display sleep & zombie headless window (#96, #121):** Keeps the display awake during gamepad play (`SetThreadExecutionState`) and exits cleanly if the game window handle is destroyed externally.
- **20-second stall stack dumps & clearer crash diagnostics (#122, #119, os error 1455):** Captures thread stacks at 20 s (before the title's 30 s watchdog kills the process), classifies `0xC0000005` watchdog exits and Windows pagefile OOM (`os error 1455`) accurately, and moves noisy `RT-HOST` messages off stderr (`#42`).

### New Launcher Controls & Polish
- **World & Performance sliders (applied live):** Draw Distance, Crowd Density, and Traffic Density under **Settings → Graphics** to cut CPU load in the city.
- **Allow Tearing toggle (#145):** Turn Off under **Settings → Graphics** (`LARP_NO_TEARING=1`) if you see horizontal tearing on non-VRR or hybrid laptop displays.
- **20 FPS cap option (#144):** Added `20` to FPS Cap choices (Play, Graphics, and F10 menu) for lower-end CPUs pairing a 20 FPS base with 2×/3× Frame Generation.
- **Subrender Workers clamped to 5–8 (#95):** Matches the runtime bitmask cap so selecting higher values never silently falls back to 5.
- **Launcher fixes:** Clear `Experimental` badges (`#79`), `dataDir` path warning (`#60`), fixed failure banner action buttons (`refineFailureNotice`), and merged community PRs `#74` (window restore) and `#82` (runtime download polish).

## 0.4.15 — Fixed v0.4.14 Package (Correct Game Executable)

- **v0.4.14 shipped an old `vodka.exe`:** the v0.4.14 download had the new launcher but a game executable from before v0.4.12. Ultrawide, DualSense triggers and haptics, DLAA / Ultra Quality, the City CPU Pack, the NVIDIA black-objects fix and the `mods` folder did not work, even though the launcher showed their options. This release ships the right `vodka.exe` with everything listed for 0.4.12–0.4.14. Update and everything works as described; no settings change is needed.
- **Release check:** both programs now carry a build ID, and the release script refuses to package an executable from any other build, so this cannot happen again. `vodka.exe` writes its build ID at the top of its log.
- **VI-Ultrawide credits** are back in `licenses\` (left out of the v0.4.14 zip).

## 0.4.14 — City CPU Pack (+7% FPS), DualSense Adaptive Triggers & Haptics, DLAA / Ultra Quality, Simple F9 Overlay

Drop-in update over `v0.4.13` with **zero shader-cache or PSO-cache invalidation**:

- **City CPU Performance Pack (+2.25 fps / +7.4% median in city A/B benchmark on RTX 3070, even larger on CPU-bound setups):**
  - **8-shard fed graphics heap (`#3859`):** eliminates global mutex contention across worker threads and copies upload bytes outside the lock.
  - **Pager refusal spin-loop backoff (`#3746`):** stops streaming threads from burning a full CPU core when VRAM budget saturates in the city.
  - **Intel `CLZERO` load-time binary patching (`#4648`):** replaces Xbox `clzero` zeroing loops with native x86-64 thunks on Intel CPUs instead of trapping via Windows VEH exceptions.
  - **Multi-threaded row-band texture detile (`#3635`):** splits large (>= 16 MiB) texture detiles across up to 4 threads.
  - **Faster decompression, audio & memory:** `libdeflate 1.27` (3x faster zlib), `libopus 1.5.2`, XMA 2-level O(1) VLC + `quant_table()`, and 256 MB arena page retention (`LARP_ARENA_KEEP`, default 256 MB).
  - **Direct GPU alias copies (`LARP_ALIAS_DIRECT`):** copies same-family aliased textures directly on the GPU; opt-in `LARP_ASYNC_COMPUTE=1` for true compute queue.
- **DualSense adaptive triggers, PS5 rumble, light bar & USB haptics (#48, #52, #55):** ported from LarpCity (`#1525`, `#840`, `#1380`, `#1672`) with launcher controls under **Controls** (adaptive triggers, trigger strength, light bar, USB haptics).
- **Native / DLAA and Ultra Quality upscaler modes (PR #46 by @endcerro):**
  - **Native / DLAA (1.0):** renders at full output resolution (DLAA on DLSS, Native AA on FSR). Series X only (hidden and safely clamped to Quality on Series S).
  - **Ultra Quality (0.77):** 1472x832 at 1080p, between Quality and Native, works on both profiles.
- **Simple F9 Performance Overlay:** pressing **F9** now cycles **Off → Simple** (compact 2-row corner HUD: FPS, frame-gen rate, frame time, and 1% low) **→ Full** (graph, lows, GPU, CPU, busiest thread, RAM, VRAM breakdown, pipelines) **→ Off**. `LARP_PERF_OVERLAY=mini` starts in Simple mode.
- **Controller tutorial pop-ups fix:** detects connected Xbox/XInput controllers at startup (matching PlayStation detection) so tutorial pop-ups show controller prompts instead of keyboard keys.
- **Smarter crash banner & launcher guard (#32):** GPU reset (`0x887A0005`) banners only suggest fixes not yet applied in PC Setup (with 1-click **Apply missing fixes** / **Open Graphics Settings** / **Open Logs Folder** buttons), and the launcher refuses to spawn `vodka-launcher.exe` recursively if mistakenly selected instead of `vodka.exe`.

## 0.4.13 — Ultrawide, CPU in the Overlay

- **Ultrawide support (#35):** new **Ultrawide** toggle in the Graphics page. With it on, the game renders at your monitor's own resolution (21:9 such as 3440x1440, 32:9 such as 5120x1440, or any other shape) with the HUD, menus and loading art laid out for it. This is [VI-Ultrawide](https://github.com/outcome/VI-Ultrawide) v0.1.9 by **outcome**, built into `vodka.exe`; thanks to outcome for it. Options (fixed resolution, FOV, HUD size) are in `ultrawide\uw-options.ini`. Off by default.
- **CPU in the performance overlay (F9):** VODKA's CPU use, the whole PC's, and the busiest thread as a share of one core (shown in orange from 90 %, where that thread limits the frame rate).

## 0.4.12 — Black Textures Fix, PC Setup, Mods Folder

- **Fewer black or flashing cars, faces, props and terrain on NVIDIA (#31, #36, #38):** ported LarpCity's fix (PR #2811) for an NVIDIA driver bug that hands some shaders an older draw's data, which got worse over a session and happens on every VRAM size. The shader cache is rebuilt once after updating.
- **New PC Setup page:** checks pagefile, NVIDIA shader cache profile, the GPU used on two-GPU PCs, hardware-accelerated GPU scheduling, driver, game files, controller remappers, overlays, RAM and disk, and the right settings for your VRAM (Series S; texture detail −2 on 6 GB cards). **Apply all recommended** fixes them in one go. Opens once on first start.
- **Import saves from LarpCity:** PC Setup finds LarpCity saves (or a folder you pick) and copies them in, backing up your VODKA saves first.
- **Mods folder:** `.dll` / `.asi` mods in `mods\` beside `vodka.exe` load before the game starts (ported from LarpCity; `.asi` files beside ViceHook are left to it; `LARP_NO_MODS=1` turns it off).
- **MFG-Unlocker menu no longer pops up on first start:** VODKA already configures it; open it with its hotkey when you need it.
- **Clearer crash messages:** `0xE06D7363` crashes now say what failed with a hint, and crashes while preparing shaders get their own advice (click Prepare Shaders again; it continues where it stopped).
- **NVIDIA only:** VODKA is now stated as NVIDIA-only. AMD users: please use LarpCity's AMD build.

## 0.4.11 — Series S at 4K Crash Fix

- **Series S no longer crashes at start with a 4K output (`0x80000003` at `+0x247af2d`):** switching the console profile to Series S after playing on Series X (which saves a 3840x2160 output), or choosing 4K on Series S, crashed the game right away. VODKA now sizes the title's back-buffer memory for 4K on both profiles.

## 0.4.10 — Update Mirror

- **Updates keep working when GitHub is down:** the launcher checks GitHub first and falls back to the mirror at [git.gtahub.st/skuza/vodka](https://git.gtahub.st/skuza/vodka) when GitHub cannot be reached or the download fails. Each download is still checked against the `SHA256SUMS.txt` of the release it came from.

## 0.4.9 — Foliage Vertex Explosion Fix

- **No more vertex explosions on palms, plants and ground cover (#16):** the four hand-written mesh shader replacements added in v0.4.6 (`adc5c689`, `89a62261` foliage, `a6a6702e` ground cover, `b7a81f5b` PBR mesh) are no longer shipped, and `vodka.exe` skips them even if an older copy is still in `shader-replace\` (the launcher update only adds files); the layer's own translated shaders are used for them again. The foliage ones mixed up meshlets in packed groups, so some triangles joined vertices from the wrong meshlet. Thanks to @dliedke for narrowing it down.

- **Clearer crash message (#12, #15):** when VODKA itself stops on an internal error, the launcher now says so and shows where, instead of blaming VRAM, the pagefile or the GPU choice.

## 0.4.8 — Borderless Letterboxing on 16:10 & Ultrawide, Community & Support Links

- **Borderless fullscreen keeps the picture's shape (PR #22 by @SixEyedVixen):** on monitors that are not 16:9 (16:10 such as 2560x1600 or 1920x1200, ultrawide such as 3440x1440), borderless mode no longer stretches the 16:9 picture. The game window is sized to the picture and centred, with black bars over the rest of the monitor; the bars hide when the game is minimized and follow the window to another monitor or after a display or scaling change. 16:9 monitors behave as before. `LARP_BORDERLESS_STRETCH=1` brings back the stretched picture. Not applied under Wine.
- **Launcher:** new **Join Fluxer** (VODKA community server) and **Support VODKA** (Ko-fi) buttons at the bottom of the sidebar, above the version card. They open in your default browser.
- **README:** links to the [VODKA Fluxer server](https://fluxer.gg/KWtkSeP9) and [Ko-fi](https://ko-fi.com/skuza).

## 0.4.7 — AMD RX 9070 XT `amdxc64.dll` Crash Fix, Async Opus/DSP Audio Crackling Cure, O(1) XMA Cursor & Fixed Launcher Crash Log Reader

Drop-in stability & audio hotfix over `v0.4.6` built with **Fat LTO (`x86-64-v3`)** and `vodka-launcher.exe` `0.4.7`:

- **AMD RDNA4 / RX 9070 XT `amdxc64.dll+0x861b9f` Crash Fix (Issue #8, LarpCity `#1723`):**
  - `getDimensions` on descriptor-heap buffers now uses a dedicated non-uniform handle (`size_view_handle` in `lower.rs`), `merge()` keeps uniform and non-uniform heap-handle indices apart (`heap_index_kinds` in `opt.rs`), and `fold_uniform_wave_reads` no longer clears `nonUniformIndex` on handles feeding `getDimensions`. Fixes the repeatable `0xC0000005` (`read 0x8`) crash in `amdxc64.dll` during shader compilation on RX 9070 XT (Adrenalin 25.x / 26.x).
- **Audio Crackling Fix — Async Opus Decode & DSP Reverb + O(1) XMA Reads (Issue #7, LarpCity `#3858` & `#3828`):**
  - **Async Opus & DSP Convolution (`apu.rs`, `dsp.rs`, `LARP_AUDIO_ASYNC`, default on):** Moves Opus packet decoding (`1..=4` `THREAD_PRIORITY_HIGHEST` workers) and 1024-frame FFT convolution reverb (`1..=2` `THREAD_PRIORITY_HIGHEST` workers) off the title's real-time audio mixing thread, preventing audio crackles during frame pacing or streaming spikes.
  - **O(1) Sequential XMA Frame Cursor (`xma.rs`, `audio.rs`):** Adds `PacketCursor` to carry the within-packet frame index across sequential XMA reads instead of rescanning from `first_frame_bit` on every frame (`O(N^2)` → `O(1)`).
- **Fixed Launcher Crash Log Lookup (`launcher/src-tauri/src/process.rs`, Issue #9):**
  - Fixed `read_recent_crash_tail` resolving `data\data\7952987A\crashes.log` instead of `data\7952987A\crashes.log`, so exact `0x80000003` offsets (like `+0x2237178` missing/corrupt `appdata0.rpf`) and faulting DLLs are now diagnosed reliably.

## 0.4.6 — Live Mid-Game KBM/PS5/Xbox Button Prompts, Native PS5/DS4 Controller Support (No SDL3 Needed), Crash Diagnostics & LarpCity Stability/Streaming PRs (0% Shader & PSO Cache Impact)

Drop-in update over `v0.4.5` with **0% DXIL shader-cache and 0% PSO-cache invalidation** (all cached shaders, pipelines, saves, settings, and runtimes stay intact). Built with **Fat LTO (`x86-64-v3`)** and `vodka-launcher.exe` `0.4.6`:

- **Live Mid-Game Auto-Switching Button Prompts (`Prompts = auto` — KBM ↔ PS5 ↔ Xbox, ported from LarpCity `#3135`):**
  - Embeds PC key caps, PlayStation symbols, and stock Xbox icons together into a single live Scaleform icon movie (`larp_live.LiveIcon`) with an `ApplicationDomain.getDefinition` detour, so **every prompt already on screen** (HUD, instructional buttons bar, weapon wheel, map, settings, doors, vehicles, QTEs) switches live on the very next frame based on the last active input device, with stick-drift filtering and a 4-count raw mouse motion threshold so bumping the desk doesn't flip prompts.
- **Native Windows HID PlayStation Controller Support (`gameinput/playstation.rs`):**
  - DualSense, DualSense Edge, DualShock 4, and Sony Wireless Adapter now work out of the box over **USB and Bluetooth** with **zero `SDL3.dll` required** (automatically falls back to native HID whenever SDL3 is not installed or doesn't claim the pad), fixing "No controller input" reports on PS5/PS4 pads.
- **Ported LarpCity Stability & Streaming PRs:**
  - **`#3033` (`fence.rs`, `queue.rs`):** Held queue `Wait`/`Signal` entries now retain a COM reference (`FenceRef`), preventing `0xC0000005` use-after-free crashes when a fence is released while queued.
  - **`#3951` (`dstorage.rs`):** Per-worker `ReOpenFile` handle pool eliminates Windows `FILE_OBJECT` lock serialization across storage workers (~4× faster parallel archive reads during loading and driving).
- **Friendly Crash Diagnostics in VODKA Launcher (`launcher/src-tauri/src/process.rs`):**
  - Automatically reads `data\7952987A\crashes.log` on non-zero exit and displays plain-English causes & fixes for `0xC0000005`, `0x887A0005`/`0x887A0006` (GPU device removed), `0xC0000409` (`WaterTarget`/iGPU/pagefile), `0x80000003` (exact `+0x...` game assertion offsets), and exit `78` (unsupported GPU).
- **Known Issue:**
  - **Glass RT reflections (#5):** Jason's body/clothes are missing in glass ray-traced reflections (only hair/cap/beard silhouette appears); tracked in [#5](https://github.com/skuza-oss/vodka/issues/5).

## 0.4.5 — HDR10 Output, Ray Tracing Off Moved to Advanced & Missing `shader-replace` Pre-Launch Guard (0% Shader & PSO Cache Impact)

Drop-in update over `v0.4.4` with **0% DXIL shader-cache and 0% PSO-cache invalidation** (all cached shaders, pipelines, saves, settings, and runtimes stay intact). Built with **Fat LTO (`x86-64-v3`)** and `vodka-launcher.exe` `0.4.5`:

- **HDR10 Output (`hdr = on` / `LARP_HDR=1`, ported from Darner/bandaid):**
  - Queries Windows HDR display luminance via `IDXGIOutput6` (`XDisplayTryEnableHdrMode`), sets `DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020` + HDR10 static metadata on 10-bit swap chains, and falls back cleanly to SDR when Windows HDR is off.
  - Handles two-plane HDR10 presentation (Series S HUD plane over HDR10 scene) with sRGB→BT.2020→PQ UI conversion at configurable paper white (`LARP_HDR_PAPER_WHITE`, default 150 nits), PQ-encodes the in-game `F9`/`F10` overlays, and wires `TRANSFER_PQ` into FSR Frame Generation.
  - Selectable via **VODKA Launcher** (**Settings → Graphics → HDR10**), the in-game **F10 → Picture** menu, `settings.ini` (`hdr = on | off`), or `LARP_HDR=1`.
- **Moved Ray Tracing Off to Advanced (`launcher`):**
  - Removed **Ray tracing** from the **Play** screen Quick Settings and moved it to **Settings → Advanced** with a clear warning, since GTA VI relies on hardware RTGI/reflections and turning RT Off causes broken indoor lighting and blown-out bloom.
- **Friendly Missing `shader-replace` Pre-Launch Check (`launcher`):**
  - Validates that the `shader-replace` folder exists beside `vodka.exe` before launching and shows a clear message telling users to extract the full `vodka-win64.zip` archive instead of failing with exit code 1.

## 0.4.4 — Redesigned VODKA Launcher UI (Downhill Revived-Style Shell, Archivo Typography & Interface Scaling) (0% Shader & PSO Cache Impact)

Drop-in launcher update over `v0.4.3` with **0% DXIL shader-cache and 0% PSO-cache invalidation** (all cached shaders, pipelines, saves, settings, and runtimes stay intact; `vodka.exe` runtime is identical to `v0.4.3` Fat LTO `x86-64-v3`):

- **New Downhill Revived-Style Launcher Shell (`launcher/src/shell.css`, `main.ts`):**
  - Clean sidebar rail with the VODKA wordmark and a persistent footer bar holding live status, **Prepare Shaders**, and the **Play / Stop** button.
  - Bundled **Archivo** webfont (`archivo-latin.woff2` / `archivo-italic-latin.woff2`, SIL OFL) and rebuilt layout strictly using the 14 existing theme tokens so every color theme continues to sync seamlessly.
  - Redesigned **Play** screen quick-settings rows, live FPS/stats panel, unified page headers, and cleaner **Settings** tab bar.
- **Interface Size / WebView Zoom (`Appearance → Interface size`):**
  - Added live UI scaling powered by Tauri's `getCurrentWebview().setZoom(...)` (with `core:webview:allow-set-webview-zoom` capability) and updated default window dimensions (`1040×700`, minimum `820×560`, dark `#0c0b0a` background on startup to prevent white flash).

## 0.4.3 — HDR-Safe AMD RCAS/CAS Sharpening (Replacing NIS) + Native Hybrid Rockstar PC Keyboard & Mouse + PC Key-Cap Prompts (0% Shader & PSO Cache Impact)

Drop-in update over `v0.4.2` with **0% DXIL shader-cache and 0% PSO-cache invalidation** (all cached shaders, pipelines, saves, settings, and runtimes stay intact). Built with **Fat LTO (`x86-64-v3`)**, `_Mtx_init_in_situ` verified, `384/384` unit tests passing, and `vodka-launcher.exe` `0.4.3`:

- **HDR-Safe AMD RCAS & CAS Sharpening (`larp-gpu/sharpen.rs`, replaces NVIDIA NIS):**
  - Dropped NVIDIA NIS (`nis/` removed) and added native compute shaders for **AMD FidelityFX RCAS** (default — analytical anti-ringing lobe bounds + single-pixel denoise damping for RT/DLSS) and **AMD FidelityFX CAS** (3×3 contrast-adaptive micro-contrast), selectable live via **VODKA Launcher** (**Settings → Upscaling & Frame Gen**), the in-game **F10 overlay**, `settings.ini` (`upscaler_sharpener = rcas | cas`), or `LARP_SHARPENER`.
  - Both shaders wrap linear pre-tonemap HDR in a hue-preserving perceptual Reinhard transform with a local neighborhood radiance ceiling, eliminating NIS's dark halos, shimmering midtones, and bloom blowups.
  - Default upscaler sharpening is now subtle **`0.2` HDR-safe RCAS** (`Auto (0.2)`), easily adjustable (`0.1`–`1.0`) or disabled (`Off`) live.
- **Native Hybrid Rockstar PC Keyboard & Mouse Support (ported from `CNF-Mouse-Keyboard`, `Night6767/NativeKeyboardandMouse`, `Darner`, and `larpcity/larp`, GPL-3.0-or-later):**
  - **Surgical Native RAGE Action Bridge (`larp-hle/native_actions.rs`):** Scroll-wheel weapon switching (`WheelUp`/`WheelDown` on foot and in Weapon Wheel, leaving Map zoom & Menus untouched), `H` headlights without ducking, `G` quick-throw / detonate explosives, `X` swap camera shoulder while aiming (suppresses jump), `Ctrl` underwater dive, `RMB` car/boat drive-by aim without braking or opening Weapon Wheel, and **0 ms** instant minigame right-stick detection (lockpicking, hotwiring, fishing).
  - **Per-Seat Driving, Boats, Aircraft & Smart Camera Auto-Center (`larp-hle/vehicle.rs`, `mouselook.rs`):** Land vehicles (`W`/`S` gas/brake, `Shift`/`Ctrl` lean, `Space` handbrake, `LMB` fire, `RMB` aim), boats (`Space` stays boat-to-boat jump), Cinematic Camera (`Space` Auto Drive, `LMB`/`RMB` speed), aircraft (`Q`/`E` rudder yaw, `Space` fire), wheelchair detection, and `VehicleAutoCenter = auto` (1.5 s GTA V PC free-look hold, `F8` cycles live).
  - **PC Keyboard Key-Cap & PlayStation Button Prompts (`larp-game/prompts.rs`, `Prompts = auto`):** Replaces on-screen Xbox icons with crisp vector PC key caps dynamically matching `bindings.ini` (switchable to `auto`, `keys`, `xbox`, or `playstation`).
  - **Live `F10 → Controls` Editor & Upgraded Launcher Keybinds Tab (`menu.rs`, `bindings.rs`, `launcher`):** Live in-game rebinding (including `Mouse1`–`Mouse5` and `CapsLock`) with atomic saves, `0xE000` extended scan codes, Settings header/separator hover skip & scroll-edge clipping, controller coexistence without stationary mouse stealing focus, automatic default `bindings.ini` creation, and `Classic` in-game controller scheme reminders.

## 0.4.2 — Borderless Fullscreen Default, Window Modes & Alt-Tab Pipeline Compilation Fix (0% Shader & PSO Cache Impact)

Drop-in update over `v0.4.1` with **0% DXIL shader-cache and 0% PSO-cache invalidation** (all cached shaders, pipelines, saves, settings, and runtimes stay intact). Built with **Fat LTO (`x86-64-v3`)**, `_Mtx_init_in_situ` verified, `274/274` unit tests passing, and `vodka-launcher.exe` `0.4.2`:

- **Window Modes (`Borderless Fullscreen` default + `Windowed`) — ported from `larpcity/larp` (`#116`, `#804`, `#1650`, `#2533`):**
  - Launches into **Borderless Fullscreen** by default with Direct Flip / Independent Flip (MPO), G-SYNC/VRR support, and instant Alt+Tab.
  - Added **Window mode** (`Borderless` | `Windowed`) to the **VODKA Launcher** (**Settings → Graphics**), the in-game **F10 overlay** (live switching, `When::Now`), `settings.ini` (`display_mode`), and `LARP_DISPLAY_MODE` env var, while keeping **Alt+Enter** instant toggling in sync.
  - Added **Per-Monitor DPI v2** borderless placement (`PerMonitorDpiAwareness`) so 125%/150%/200% Windows scaling places borderless windows at exact physical monitor pixels, plus oversized-swapchain / Composed Flip `WM_ACTIVATE` topmost Z-order handling so Alt+Tab never gets trapped behind the game.
- **Fixed Alt-Tab Pipeline Compilation Slowdown on Windows 11 (`larp-hle/runtime.rs`, `larp-gpu/pipeline/make.rs`):**
  - Opted the process out of `PROCESS_POWER_THROTTLING_EXECUTION_SPEED` (Windows 11 EcoQoS / background CPU throttling) in addition to `PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION`.
  - Opted `larp-pipelines-*` compile workers out of `THREAD_POWER_THROTTLING_EXECUTION_SPEED` and kept them at `THREAD_PRIORITY_NORMAL` during bulk startup/loading pipeline compilation (`HOLD` / `AT_PHASES`), automatically dropping back to `THREAD_PRIORITY_BELOW_NORMAL` once gameplay begins so Alt-Tabbing to a browser no longer starves pipeline builds.

## 0.4.1 — Fixed Warm-Start & Startup Blocky Shadows + DLSS Ray Reconstruction Car-Window & Denoiser Fixes (0% Shader Cache Impact)

Drop-in update over `v0.4.0` with **0% DXIL shader-cache invalidation** (all 25,689 translated shaders stay cached; static-sampler PSO blobs re-save once on first launch via NVIDIA's driver cache). Built with **Fat LTO (`x86-64-v3`)**, `_Mtx_init_in_situ` verified, `211/211` `larp-gpu` + `larp-game` unit tests passing, and `vodka-launcher.exe` `0.4.1`:

- **Warm-Start Blocky Shadows & Scrambled Static Samplers Fix (ported `larpcity/larp` `#1858` + `#3431`):**
  - Added [samplers.rs](crates/larp-gpu/src/pipeline/samplers.rs) priming all **27** static samplers in a fixed deterministic order right after `D3D12CreateDevice` on Windows NVIDIA and hashing their hardware table places into PSO blob names — permanently fixing warm-start blocky shadows and sampler mismatches across launches.
- **First-30s Blocky / Missing Shadows Fix (`pipeline/host.rs`):**
  - Kept depth-only shadow-map / static shadow-cache passes (`NumRenderTargets == 0`) synchronous while leaving depth-tested color world geometry (`NumRenderTargets > 0`) asynchronous, preventing dropped shadow casters during initial shadow-cache population.
- **DLSS Ray Reconstruction Car-Window Red Artifact & Shadow Grain Fix (`run.rs`, `larp-game`, `dlss.rs`, `rr.rs`, `rr/convert.rs`):**
  - Stopped automatically disabling the title's shadow and reflection spatial denoisers under `ray_reconstruction = on` (eliminating red/salmon car-window reflection blotches, stationary shadow grain, and `-16%` to `-34%` reflective-scene GPU regressions; `LARP_TITLE_DENOISERS=0` / `=reflections` kept as opt-in switches).
  - Wired `DLSS.Input.Bias.Current.Color.Mask` into DLSS Ray Reconstruction (preferring the title's reactive transparency mask with a computed `R8_UNORM` bright-specular reactive fallback).

## 0.4.0 — Open-World Performance Sprint (+19.7% City FPS vs LarpCity v1.2.6-rc.2), DLSS Ray Reconstruction, Lock-Free Recording & Water Foam Fix

Major performance, visual quality, and correctness release built with **Fat LTO (`x86-64-v3`)** and `_Mtx_init_in_situ` verified:

> **Note:** Because `v0.4.0` includes the `#3145` DXIL optimizer and water-foam shader fixes, shaders will re-translate once on first launch (or ahead of time via `vodka.exe prepare-shaders`). Your saves, settings, and runtimes are untouched.

- **Open-World CPU & GPU Performance Sprint (`larp-gpu`, `larp-formats`, `larp-hle`, `apps/larp`):**
  - **Lock-Free Recording & Sharded Hot Maps (`subrender.rs`, `draw.rs`, `list.rs`, `passes.rs`, `texevents.rs`):** Sharded hot lookup maps, cached `DispatchMesh` List7 recording paths, and eliminated recording-thread mutex contention — cutting dense open-world City CPU frame prep by **38.1%** (`3.9 ms` vs `6.3 ms` on `LarpCity v1.2.6-rc.2`).
  - **GPU Queue Overlap & Coalesced Uploads (`host.rs`, `heapfeed.rs`, `fence.rs`, `mips.rs`):** Coalesced graphics uploads, early copy-fence dispatch, deferred detiling, `mimalloc` global allocator, **AVX2 BCPack** texture decompression, and 2-worker XMA audio decoding (`#2458`).
  - **DXIL Shader Optimizer (`larpcity/larp` `#3145`, `#3096`, `#3121`, `#1965`):** Multi-pass bitcode optimizer (`opt.rs`) + updated hand-written compute shader replacements (`111` signed `.dxil` total, including `b1317a69b11072be`).
- **DLSS Ray Reconstruction & RTX 20/30 INT8 Acceleration (`larp-gpu`, `vodka-launcher.exe` `0.4.0`):**
  - Ported **DLSS Ray Reconstruction** (`PR #930`, `rr.rs` + G-buffer conversion) and RTX 20/30 **INT8 DLSS-G acceleration (`dlssg_sm86`)** with full launcher & `scripts/get-runtimes.ps1` support.
- **Expanding Water Foam Bug Fix & Upstream Water/SSR Fixes (`larp-shader`):**
  - **Water Foam Simulation Fix (`bitcode.rs`, `lower.rs`):** Guarded `v_mul_legacy_f32` (`0.0 * ±Inf` / `0.0 * NaN` always returns `0.0`), expanded `strict_fp_insts()` across the full backward dataflow cone of `dx.op.isSpecialFloat.*` / `ORD` / `UNO` and non-finite producers/consumers (`ShallowWaterSim:CS_SweepX/Y/Sweep`, `PS_FoamIntensity`, `PS_InteractionFoam`), and preserved the `< 1.0` clamp in `fract()` under `fast_fp` (`ShallowWaterSim:CS_AdvectionStep`) — fixing the expanding white foam band covering open water.
  - **Upstream Water/SSR Fixes:** Ported `larpcity/larp` `#3251` (`rcp_quantized`/`rcp_rounded`, fixing 4×4 water/glass SSR squares on NVIDIA) and `#3531` (`CS_CullWaterPatchesUsingCalmingInfo` + plane-shot idle LDS read fault). All `148/148` `larp-shader` unit tests pass.

### Benchmark Summary (`v0.4.0` vs `LarpCity v1.2.6-rc.2` — Back-to-Back Warm Runs)
Measured on **RTX 3070 8 GB + Ryzen 5 7600**, Xbox Series S preset, **1920×1080 DLSS Quality (Preset K)**, **Hardware Ray Tracing ON**, **Native / Frame Generation OFF**, 8 workers, `-NoCardTimes`:

| Benchmark | **VODKA v0.4.0** | LarpCity `v1.2.6-rc.2` (`06c7b857`) | Gain |
| --- | ---: | ---: | ---: |
| **City — Median (120 s open world)** | **`30.4 fps`** (`33.0 ms`) | `25.4 fps` (`39.4 ms`) | **+19.7%** (`+5.0 fps` / `-6.4 ms`) |
| **City — Matched Draws (`8.4k–9.1k`)** | **`29.8 fps`** | `26.0 fps` | **+14.6%** (`+3.8 fps`) |
| **City — 1% Low (p99 frametime)** | **`23.4 fps`** (`42.8 ms`) | `20.4 fps` (`49.1 ms`) | **+14.7%** (`+3.0 fps`) |
| **City — CPU Frame Prep** | **`3.9 ms`** | `6.3 ms` | **-38.1%** (`-2.4 ms`) |
| **Prologue — Median (best of 2 `rc.2`)** | **`47.0 fps`** | `43.2 fps` | **+8.8%** (`+3.8 fps`) |
| **Prologue — 1% Low (p99 frametime)** | **`36.2 fps`** | `33.0 fps` | **+9.7%** (`+3.2 fps`) |
| **Prologue — Peak VRAM** | **`6,122 MB`** | `6,414 MB` | **-292 MB** |

## 0.3.2 — Phone/Map/Shirt Streaming Fix, DLSS MIP Bias, Boxon CPU/Bandwidth Turbo, First-Person View & DualSense Touchpad (0% Shader & PSO Cache Impact)

Drop-in update over `v0.3.1` with **0% shader-cache and 0% PSO-cache invalidation** (keeps your entire warm shader/PSO cache, saves, settings, and runtimes). Built with **Fat LTO (`x86-64-v3`)**, `_Mtx_init_in_situ` verified, and **234+ unit tests passing**:

- **Phone/Map Stall & Stuck Low-Res Shirt/Textures Fix (`larpcity/larp` `#2411`, fixes `#2026` & `#2062`):**
  - Preserves the native `3977 MB` total streaming pool on 8 GB GPUs while still scaling category targets (`2416 MB`), reserves large-block costs before allocation, and allows existing small-page slots to be reused at the budget limit — fixing black/delayed in-game phone & map screens and character clothing/world textures getting stuck blurry.
- **Automatic DLSS/FSR Texture Sharpness (`larpcity/larp` `#2018`, `LARP_MIP_BIAS`):**
  - Applies NVIDIA's official `log2(render_w / display_w) - 1.0` sampler LOD bias (`auto`, `auto-soft`, or explicit float; `LARP_MIP_BIAS=0` to disable) while DLSS/FSR is active so textures stay crisp under DLSS Quality.
- **Black Phone Photos & Heap Leak Fixes (`larpcity/larp` `#2259`, `#1836`, `#1903`):**
  - Brackets `copy_into_block` readbacks with `COPY_SOURCE` Enhanced Barriers (fixing black in-game phone camera photos on AMD), evicts per-heap caches when descriptor heaps are destroyed (`#1836`), and computes F9 1%/0.1% frame-time lows consistently in O(N) (`#1903`).
- **City CPU, Write-Watch & Copy-Queue Turbo (`Androtim/MiniXS` `#482` / `CaullenOmdahl/Boxon` + `larpcity/larp` `#1066`, `#1073`, `#1161`, `#1566`, `#1602`, `#1926`, `#2158`, `#2159`, `#2167`):**
  - 64-way address-striped `watch.rs` (`JOURNALS[64]`, `WRITE_WATCH_LOCKS[64]`, two-level lock-free `PUBLISHED` bitmap, off-lock VEH block opening) + single-pass mapped-view alias lookup (`#1926`).
  - 4 KiB sub-page dirty tracking (`LARP_DIRTY_4K`) + 2 MiB `cold_skip` (`LARP_COLD_SKIP`) cutting shadow upload bandwidth, plus hybrid 1.5 ms frame-pacing spin tail (`frame.rs`) and dynamic `avrt.dll` MMCSS `"Games"` worker boost (zero static import).
  - Early copy-fence signaling during prep (`#1161`), preordered disjoint copy streaming (`#1066`/`#1073`), coalesced `heapfeed` copy regions (`#1602`), seqlock `finals` bounds (`#1566`), sorted-cursor RT instance scan (`#2167`), and retained allocator/query capacities (`#2158`/`#2159`).
  - **Measured gains (even before Fat LTO):** Prologue 1% low jumped to **`36.70 fps`** (new all-time record, **+11.30 FPS vs v0.2.2**), `3000–4500` draws broke **`40.70 fps`**, `cpu_med` hit **`2.90 ms`**, and City `7000+` draws 1% low jumped to **`27.60 fps`** (with `LARP_CARD_TIMES=1`).
- **HLE Stability & QOL Pack (`larpcity/larp` `#86`, `#2151`, `#2215`, `#2217`, `#2287`, `#2392`, `#2485`, `#2514`):**
  - **First-Person View Toggle (`#86`):** Toggle first-person camera via **`F7`**, the **`F10` menu**, or `LARP_FIRST_PERSON=1` (diagnostic capture moved to `F6`).
  - **DualSense / DualShock 4 Touchpad (`#2485`):** Touchpad click now maps cleanly to `VIEW` (camera/interaction).
  - **Keep Compiled Pipelines on Exit/Restart (`#2514`)**, zero-alloc keyboard polling (`#2151`), `ID3D12Fence::SetEventOnCompletion(NULL)` blocking (`#2215`), `XTaskQueueTerminate` & `XAsyncGetStatus` race fixes (`#2217`/`#2287`), and `xmem` placeholder joins (`#2392`).

## 0.3.1 — Black Close-Up Terrain & Streamed Texture Fixes (0% Shader Cache Impact)

Fixes black ground/terrain textures appearing up close (and intermittent black placed-texture slots) with **zero shader-cache invalidation**:

- **First-Filled Mip Level View Clamping (`LARP_FILLED_LEVELS`, default ON; `=0` to disable) — ported from `DropItLikeItsHot` (`RicerBoy/DropItLikeItsHot`) / `larpcity/larp` `#764`:**
  - When a placed texture's finer mip levels (`mip 0`/`mip 1`) have unmapped pages that would otherwise sample as zeros (rendering normal from afar on coarse mips, then black up close), views now clamp to the first mip level whose bytes are all present (`shown_from`) and re-check every 8 frames (`filled_watch`) to automatically upgrade the slot once finer mips arrive.
- **Placed Descriptor Remake & Pending Heap Queue Fix — ported from `larpcity/larp` `#939` + `Androtim/MiniXS` `#469` / `#471`:**
  - Fixes a `normalize_placed_desc()` interaction where re-placing a texture of the same shape at the same address reused the prior normalized descriptor key, causing `mirror` / `texture_drain` to skip rebuilding the D3D12 SRV before `unmake_shown` nulled the old texture's slot (black squares/ground patches).
  - `placed_record()` and `texture_drain()` now force `descriptor::remake()`, and `remake()` shares `with_host_or_pending()` so slots written before a shader-visible heap materializes are queued in `heap.pending` instead of silently dropped.
- **DirectStorage Unrun Mip-Read Cleanup — ported from `larpcity/larp` `#2231`:**
  - Calls `larp_gpu::mips::landed(into, false)` whenever unrun mip reads are dropped in `close_lane` or early-return `queue`, preventing leaked transient mip buffers and stuck `reads_pending` state.

## 0.3.0 — Major FPS & 1% Low Overhaul, Audio Crackling Cure, RAM/VRAM Leak Fixes, Fat LTO + PGO & Themed Overlays

Massive performance, stability, audio, memory, and UX release built with **Fat LTO + real Prologue/City Profile-Guided Optimization (`x86-64-v3`)**, integrating verified fixes from upstream `larpcity/larp` (GPL-3.0-or-later) and **GIMZZY v3.0.0** (GPL-3.0-or-later):

- **Audio Crackling Cure (`larp-hle` — ported from GIMZZY v3.0.0):**
  - Elevated the XMA decoder thread to `THREAD_PRIORITY_TIME_CRITICAL` with Windows MMCSS `"Pro Audio"` registration (`critical=true mmcss=true`) and preserved Windows wake priority boosts (`LARP_PRIORITY_BOOST=keep`).
  - Enabled x86_64 MXCSR Flush-to-Zero + Denormals-Are-Zero (`0x8040`, default ON; `LARP_DENORMALS=keep` to opt out) on all title and audio threads to eliminate denormal CPU spikes.
  - Added a 60 ms decoded-ahead XMA lead buffer, pooled `(VecDeque<i16>, Vec<i16>, Vec<u8>)` audio scratch wired to VODKA's `xma::read_frame_into()`, non-blocking `try_lock()` instant refill in `advance_read()` (with ring wrap fix), 50 ms `dry_since` underrun hold + `refill` resume, and pooled `OpusDecoder` instances in `apu.rs`.
- **RAM & VRAM Leak Fixes + Hitch Elimination (`larp-gpu`, `larp-hle` — GIMZZY v3.0.0 + upstream `#1017`, `#1403`, `#1549`, `#1585`, `#1717`):**
  - Added NVIDIA DXCache working-set trimmer (`drivercache.rs`, `LARP_DRIVER_CACHE_TRIM`, default ON) using `VirtualUnlock` — reclaimed up to **2,992 MB (~3.0 GB)** of system RAM working set in live open-world runs.
  - Added non-blocking `sweepfree` retirement (`LARP_SWEEP`, `LARP_BURY_LAG=64`) eliminating multi-second GPU settle hitches, and `cardwait` (`LARP_CARD_WAIT`) with 1 s wait slices and device-removal watchdog.
  - Gated diagnostic `PLACED_RAW`/`PLACED_TWINS` tables behind `#[cfg(feature = "diagnostics")]`, normalized placed descriptors with an unconditional 1M ownerless cap, and added a lock-free epoch-validated per-frame placed-view shape ring (`LARP_VIEW_SHAPES`).
  - Ported size-segregated texture heaps (`#1017`, preserving VODKA's 32 MiB compact mode), 16 MiB GPU-owned copy slabs (`#1717` `ownedslab.rs`), 4-arena idle staging cap (`#1403`), DirectStorage RAM-capped workers & exact 48-byte store keys (`#1549` + GIMZZY `dstorage/store.rs`), and BCPack/XMA/Opus/DSP scratch reductions (`#1585`).
  - Peak Prologue VRAM dropped by **>1.0 GB** (`7428 MB` → **`6415 MB`**); City open-world peak VRAM sits at **`5867 MB`** on RTX 3070 8 GB with Hardware RT ON.
- **CPU, GPU, DXR & Compute RT Performance (`larp-gpu`, `larp-formats`, `shaders/replace`):**
  - Optimized **81 compute-only RT & shadow HLSL replacements** (removed release `u252` counter atomics in all 6 `RaytraceVBuffer` shaders — dropping the #1 RT shader `6d7fe7745ab9c6d8` from `1.442 ms peak / 0.425 ms avg` to `< 0.10 ms`; added 253 `RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES` flags across 48 `RayQuery` shaders; kept all vertex/mesh/pixel `SV_Position` untouched). All 110 `.dxil` validated with Windows SDK `dxil.dll`.
  - Ported `#1444` 2 MiB VRAM `LiveSlab` + `RwLock` fast path + `INSTANCES` `Load4` + scoped UAV barriers, plus `LARP_RT_FAST_TRACE` (`PREFER_FAST_TRACE` for TLAS & static BLAS).
  - Ported scoped Enhanced `D3D12_BUFFER_BARRIER`s, `#1477` 64→1 group-aggregated clamp atomics, `#1437`/`#1447`/`#1459`/`#1526`/`#1713`/`#1716` (CLOCK-pinned RTV/DSV cache, seqlock `regions.rs`, `OnceLock` plans, macro-tile LUT detile/tile), `#1712` pre-decoded `[u64; 4]` records & lock-free `mirror_sampler_fast`, `#1432` chunk-stealing `WideBatch`, `#1400` `IN_AIR` fast path, `#1700` single-pass store classifier, `#1640` non-blocking quad-mask base-PSO fallback, and `#1684`/`#1719` sharded parallel PSO blob writers + 256-bucket `DiskIndex` (**world entry dropped from `52.4 s` → `42.4 s`**).
  - Ported GIMZZY `sendprep` (`LARP_SEND_AS_PREPARED`, splitting heavy submissions into up to 3 dependency-closed groups for up to **1.29 ms/frame** of CPU/GPU overlap and **+4–7 FPS 1% low**), `placeline` (`LARP_PLACE_MOVE`, promoting hot spilled read-only shadows back into VRAM up to 64 MiB/frame), and `cullfirst` (`LARP_CULL_FIRST`, preventing depth-pyramid/culling PSO skips).
- **Shader Translator & Correctness Fixes (`larp-shader`, `larp-gpu`, `larp-hle`):**
  - Ported GIMZZY `meshexact`/`meshcounts` (`LARP_MESH_EXACT`, exact `setMeshOutputCounts`), `interphigh` (`LARP_INTERP_HIGH_HALF`, fixing `v_interp_p2_f16` high half/clamp/omod), and `f16native` (`LARP_F16_NATIVE`), plus upstream `#1092`, `#1140`, `#1769`/`#1874`, `#1860`, `#1837` (signed overflow SCC), and `#1465` (barrier widening guard).
  - Ported `#1418` purple-outline NaN/visibility guards (`7c649c422f6208e4`, `b96880482a17f632`, `c4183d3cbee28e8e`) and 9 upstream stability/correctness fixes (`#1436` thick 3D mip layout, `#1127` APU checked bounds, `#1864` null staged SRVs, `#1755` `stage::changed`, `#1735` slot recycle race, `#1820` typed buffer validation, `#1818` neutral gray waiting texture fallback, `#1774` readback seqlock race, `#1679` zero-alloc replacement hash lookup).
- **Themed In-Game Overlays & Launcher UX (`vodka-launcher.exe` `0.3.0`):**
  - Synchronized all 3 in-game overlays (`F9` performance HUD, `F10` menu, Compiling Pipelines banner) to the launcher's active palette via `LARP_OVERLAY_THEME` (default Ember dark + orange).
  - Moved Palette Studio into **Settings → Game & Paths**, added an interactive **Settings → Keybinds** tab backed by `bindings.ini` (`bindings.rs`), and added a Lazy Pipelines visual-stutter warning.
- **Fat LTO + Profile-Guided Optimization (`vodka.exe`, `x86-64-v3`):**
  - Built with `lto = "fat"`, `codegen-units = 1`, and a merged `9.71 MB` LLVM PGO profile (`31,246` functions, `539B` counter hits) trained across both Prologue and dense 7000+ draw City — delivering an extra **+4.10 FPS median / +4.50 FPS on `500–2000` draws / −0.50 ms CPU prep** on top of Round 3.5 thin-LTO, with `_Mtx_init_in_situ` verified for full VC++ Redistributable compatibility.

### Benchmark Summary (`v0.3.0` — RTX 3070 8 GB + Ryzen 5 7600, 1080p Series S, DLSS Quality, Hardware RT ON, Native / No FG)

- **Apples-to-Apples Same-Path `v0.2.2` → `v0.3.0` (`LARP_CARD_TIMES=1`, `-Fast`):**
  - Overall Median: `38.70` → **`50.00 fps` (`20.00 ms`, +29.2% / +11.30 FPS)**
  - Overall Mean: `39.67` → **`47.14 fps` (+7.47 FPS)** · 1% Low: `25.40` → **`33.40 fps` (+31.5% / +8.00 FPS)**
  - CPU Prep Median: `6.20 ms` → **`3.00 ms` (>2× faster)** · `500–2000` draws: `49.50` → **`55.70 fps`** · `3000–4500` draws: `30.20` → **`37.60 fps`**
- **Full 120 s Prologue (`-NoCardTimes`):** `49.70 fps` median, **`47.11 fps` mean**, `55.20 fps` (`500–2000`), `38.60 fps` (`3000–4500`), `36.90 fps` (`4500–7000`), **`42.4 s` world entry (−10.0 s vs v0.2.2)**, **`6415 MB` peak VRAM (−1,013 MB vs v0.2.2)**.
- **Full 120 s City (`-NoCardTimes`, 7000+ draws):** **`33.00 fps` median**, **`32.96 fps` mean**, `37.70 fps` (`3000–4500`), `33.10 fps` (`4500–7000`), `32.00 fps` (`7000+`), **`48.4 s` world entry**, **`5867 MB` peak VRAM**.

## 0.2.2 — NVIDIA Shadow, Water & Reflection Fixes + GPU/CPU Perf Pack

Ported battle-tested shadow, graphics, ray-tracing, and CPU/GPU performance fixes from Community Enhanced larp (`gamingwithhomie/larp`, GPL-3.0-or-later):

- **Tiled Sun, Hair & Local-Light Shadow Fixes (`#432`, `#1249`, `1903165`, `b7a19c6`, `eae4837`, `11db1ac`, `4e4e005`):**
  - Fixed 16×16 blocky/staircase local-light shadows (`CS_ShadowRenderTiledMiscCB`) and dark square sun/hair shadows on 32-lane NVIDIA GPUs (`9` `CS_ShadowRenderTiled*` programs now translate in exact wave-exchanged form with `LOOPS_OPEN` + Darner's `CS_TransmissionVolumetrics_Tiled` stall guard).
  - Fixed `R32_UINT` shadow classifier UAV typing, cascade tile-list scalar `UINT` SRV reads (`191ecaed66eea3b1.compute.hlsl`), and heap-picked buffer atomics on typed `R32_UINT`/`R32_SINT` views.
- **Water Mosaic, Car/Window Reflections & Shader Correctness (`#1090`, `#1293`, `#1347`, `#1691`):**
  - Added hand-written `1aa247ed3653b616.compute.hlsl` (`CS_TransmissionVolumetrics_GenerateTiles`) fixing the dark water tile mosaic near lights on NVIDIA (110 replacement shaders total).
  - Fixed approximate wave32 reflection/probe/shadow passes (`CS_GenerateShadowMasks*`, `CS_DeferredFallback_*`, `CS_Gather_Reference`, `CS_ResolveVBuffer_Voxels`, `CS_IrradianceCache_Shade*`, `CS_TV_Tiled*`) for cleaner vehicle paint and glass reflections.
  - Emitted `textureLoad.i32` for integer `image_load` views and widened/non-uniformed scalar descriptors joined across per-lane skips.
- **Ray-Tracing Stability & Performance (`7e0a7f0`, `d6fd4bf`, `#1690`):**
  - Added `RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES` to translated `RayQuery` calls for faster hardware triangle traversal.
  - Stripped `ALLOW_COMPACTION` on in-place BLAS updates to prevent NVIDIA `Xid 109` / 10 s `CardWait` hangs.
  - Guarded heap-indexed RT light records with `SHIFT_STRUCTURE` (`shows_structure`) to prevent RDNA 2 world-entry crashes.
- **GPU/CPU Hot-Path Optimizations (`#1587`, `#1576`, `#1683`, `#1223`, `#1642`):**
  - Zero-allocation write-watch clean-guard scan, binary-searched ahead runs, and single-block VEH fast path (`watch.rs`).
  - Stamped prefix cursor in `slotfree.rs` eliminating $O(N^2)$ deferred-free rescans.
  - In-place resting-block settlement in `pager.rs`, lock-free `peek_host_pipeline()` for read-only draw probes, and symmetric dual-CCD L3 domain pinning in `placement.rs`.

## 0.2.1 — Zero-Stutter Async PSO Compilation, Auto `nvprofile` & Series S TAAU Fallback

- **Async Geometry / Shadow / Depth-Only / Quad-Mask PSO Compilation** *(ported from OceanDrive by SpaYco)*: Non-lasting depth-tested world geometry, depth-only/shadow, and quad-mask geometry pipelines now compile asynchronously on background workers instead of stalling the render thread, eliminating almost all mid-gameplay shader-compilation stutters while keeping compute, bake, fullscreen lighting, post-processing, and UI passes synchronous. Set `LARP_WAIT_PIPELINES=1` to force synchronous compilation for deterministic benchmarks.
- **Slow PSO Stall Telemetry:** Any remaining synchronous `wait_for` pipeline stall `>= 50 ms` now logs its duration, kind (`compute`, `bake`, `graphics_depth`, `graphics_no_depth`), render-target count, and whether it compiled inline.
- **Automatic NVIDIA Shader-Heap Profile (`nvprofile`) on Play:** On NVIDIA GPUs, `vodka-launcher.exe` now silently ensures the driver shader-heap profile is registered for `vodka.exe` before launching (prompting UAC once only if administrator permission is needed, and continuing cleanly if declined).
- **Series S Native TAAU Fallback:** Hooks `frame_upscaler_pick_mode` even when DLSS/FSR is off or unavailable so Series S cleanly falls back from `FFX_FSR4` to the title's native TAAU instead of stalling or failing on unsupported Xbox FSR4 shaders.

## 0.2.0 — Auto-Updater & `vodka.exe` Rename

- **GitHub Releases Auto-Updater:** `vodka-launcher.exe` now checks `skuza-oss/vodka` GitHub Releases automatically on startup (plus a manual **Check updates** button in the sidebar footer). When a newer release is available, clicking **Update & Restart** downloads `vodka-win64.zip`, verifies its SHA-256 digest against `SHA256SUMS.txt`, updates `vodka.exe`, `shader-replace/`, `scripts/`, and self-replaces `vodka-launcher.exe` atomically while preserving saves (`data/`), `settings.ini`, shader caches, and installed runtimes.
- **Renamed Core Executable to `vodka.exe`:** Renamed the core runner binary from `larp.exe` to `vodka.exe` across Cargo packaging, release builds, and the launcher UI. Existing `launcher-config.json` files pointing to `larp.exe` automatically migrate to `vodka.exe` on load.

## 0.1.1 — Heat Haze Toggle, App Icon & MSVC Compatibility Fix

- **Heat Haze Toggle (`heat_haze` / `LARP_HEAT_HAZE=0`):** Added an experimental **Heat Haze** toggle in **VODKA → Settings → Graphics → Post-Processing & Screen Effects**, `settings.ini`, and the in-game `F10` menu. Patches the 4 `PS_EarlyComposite_HeatHaze_*` pixel shaders and 2 `CS_*ApplyDiffusionInScattering_HeatHaze` compute shaders to take their built-in zero-heat-haze paths — skipping heat shimmer distortion, motion-vector perturbation, and 6–8 spherical noise texture samples per pixel while keeping sky and atmospheric in-scattering intact.
- **Fixed `0xc0000005` in `MSVCP140.dll!_Mtx_lock` on older VC++ Redistributables:** Compiled `D3D12MemAlloc.cpp` with `_DISABLE_CONSTEXPR_MUTEX_CONSTRUCTOR` so `larp.exe` initializes `std::mutex` safely on every Visual C++ 2015–2022 Redistributable version (`< 14.40` and `>= 14.40`).
- **VODKA `V` App Icon:** Replaced the launcher executable icon with a multi-resolution (`16×16`–`256×256`) Ember dark + orange `V` icon.

## 0.1.0 — VODKA (by skuza)

First standalone Windows x64 release of **VODKA**. It includes an x86-64-v3 core binary (`larp.exe`), the custom-titlebar **VODKA** Tauri v2 desktop launcher (`vodka-launcher.exe`) with the default dark + ember-orange theme, 109 compiled replacement shaders, a SHA-256 manifest, and a verified runtime downloader (`scripts/get-runtimes.ps1`).

| Sprint | Changes |
| --- | --- |
| 1 | Removed recurring draw, barrier, and range allocations, reduced lock and COM traffic, and added 1080p output and DLSS controls. |
| 2 | Coalesced copy-queue drains, reduced descriptor allocation overhead, cached root signatures, and added integer-range DXIL optimizations. |
| 3 | Hoisted redundant descriptor operations, vectorized raw buffer loads, simplified sampler and lane operations, and added depth-of-field and foliage replacements. |
| 4 | Bypassed a redundant geometry-shader path, deferred state replay, and improved depth-twin and barrier handling. Added fast-math and native DXIL operations where applicable. |
| 5 | Coalesced command lists and batched ray-tracing BVH barriers. Widened more raw loads and added native SM 6.6 replacements for classification, terrain, and deferred lighting. |
| 6 | Coalesced maintenance lists, reused ray-tracing work, and made NIS sharpening zero-copy. Added native floating-point class tests, fold optimizations, and post-processing and foliage replacements. |
| 7 | Extended copy-back coalescing and read-only depth-twin synchronization. Removed redundant bitcasts, widened more loads, and added native SM 6.6 replacements for mesh and global illumination shaders. |
| 8 | Coalesced trailing copy-back and comparison work, tightened depth-twin subresource synchronization, and trimmed a 128 MiB spare DEFAULT heap. Added guarded select elimination and further Wave32 replacements for material masks, pedestrian meshes, cloud, and hair shaders. |
| Release Polish | Fixed `DepthFunc = EQUAL` Z-fighting black spots on character skin/clothing below the neck by keeping RDNA2 unfused `v_mad_*` / `v_mac_*` as separate `fmul + fadd` (disabling `FMad` contraction and LLVM `fast` `UnsafeAlgebra` flags in `larp-shader`, and using exact `precise` unfused `SV_Position` math in `ped_mesh_common.hlsli`). Restored `precise` qualifiers on the 83 stock RT/compute replacement shaders. Added `larp prepare-shaders` for offline disk cache prewarming with live progress output. Built the player-first minimal monochrome Tauri v2 launcher with instant auto-save, clean underline settings tabs, contextual option dimming, quick graphics controls on Play, built-in **Universal MFG-Unlocker v1.7.3** (`dashdogy/MFG-Unlocker`) for native RTX 20/30/40 Streamline DLSS Frame Generation + Reflex, live palette studio, and verified runtime manager. Fixed `LARP_CAPTURE` (`note_gpu_work`) so full-res 1080p PNG captures work reliably. |
| Community Fixes | Ported 16 verified stability, accuracy, VRAM, and performance fixes from [gamingwithhomie/larp](https://github.com/gamingwithhomie/larp): save-slot recovery & identity checks (`d522834`, `4a13f4b`), unfilled indirect draw/mesh record guards (`037e2b7`), rebound descriptor stride-table lifetime retention (`a3eef66`), GPU-owned buffer copy synchronization (`c2821e4`), disjoint GPU write-range readback preservation (`eb7ea1f`), byte-exact BC7 dictionary index decoding (`7aecddd`), `Wait32BitValueX` guest mask enforcement (`7f6b7a3`), Chapter 1 boat/binoculars view-finish hang fix (`cf2ef8f`), per-submission buffer upload deduplication (`a7b8618`), auto-lowered stream budget on `<10 GiB` GPUs (`a086408`), earlier unused mip & idle upload arena reclamation (`e159429`), 64 MiB shadow snapshot pool cap with lock-free drops (`ed3d31d`), `RwLock` on RT structure map + cached `empty_gpu`/`counts_gpu` addresses (`da4376e`), hoisted 3×4 transform loads in the RT `TRIANGLES` compute shader (`8a84753`), and idle `query::drawn` fast-path + diagnostics-gated `halves` atomics (`de3ab30`). |

| Post-Processing | Ported experimental post-processing screen-effect toggles from Darner `v2026.12.04.01` / VIda / ZiZc3 VI-Patch & `gamingwithhomie/larp` PR #591: **Depth of Field** (`depth_of_field`), **Vignette** (`vignette`), **Aim & Speed Vignette** (`aim_vignette`, build 1.0.2.1), and **Dark Screen Edges** (`dark_edges`), with per-program shader cache keying (so only the ~10–13 modified shaders re-translate when toggled off), composite shader-replacement bypass when stripped, in-game `F10` menu entries, and dedicated **Post-Processing & Screen Effects** toggles in **VODKA → Settings → Graphics**. |

D3D12 submissions fell from **152.5 to 78 command lists per frame**. Level 1–5 DXIL compiler optimizations removed **more than 28,000 static DXIL instructions** from the benchmark shader corpus.

### Benchmark Summary (Prologue Cutscene — RTX 3070 8 GB, 1080p, Series S, DLSS Quality, Hardware RT ON, Native / No FG, 8 workers, Warm Cache)

- **Original `cnf` v2 (`ce75e9b`):** `40.20 fps` median (`25.60 ms`), `36.34 fps` mean, `60.5 s` load, `7511 MB` peak VRAM.
- **VODKA Final (`x86-64-v3`):** **`49.70 fps` median (`20.10 ms`, +23.6%)**, **`45.59 fps` mean (+25.5%)**, **`52.4 s` load (-13.4%)**, **`7428 MB` peak VRAM (-83 MB)**.
  - `500–2000` draws: `43.80` → **`52.50 fps`** (+19.9%)
  - `2000–3000` draws: `32.70` → **`47.90 fps`** (+46.5%)
  - `3000–4500` draws: `27.60` → **`35.90 fps`** (+30.1%)
  - `4500–7000` draws: `31.50` → **`35.90 fps`** (+14.0%)

The project is GPL-3.0-or-later and credits VIctory, XCL, Darner, larp (CNF build), and community contributors in the [README](README.md). The source and release archives contain no game files, game code, game assets, or proprietary SDK binaries. See [LICENSE](LICENSE) for the distribution terms.
