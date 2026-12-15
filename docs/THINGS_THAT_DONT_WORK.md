# Things That Don't Work (Known Traps, Visual Glitches & Regressions)

> **Purpose:** Hard-won lessons from live GTA VI testing and codebase audits in `cekcokGG`.  
> **Rule:** Never re-enable any item below by default without live A/B GPU verification (Scene A/B/C + Night/Driving).

---

## 1. World Shadow Boiling, Foliage Crawling & Lighting "Disco Flicker"
- **Loose Lane-Pair Shadow Borrowing (`LARP_HALF_RATE_RT=1` / `LARP_HALF_RATE_RT_SHADOWS`):**
  - *Symptom:* Temporal shadow boiling / blotchy shifting patches on asphalt, **striped line flicker ("flicker garis-garis")** on temporal RT shadow passes, jittering shadow edges on static objects (EV charger, character shirt/pants terminator), weak/fluctuating contact shadows on trash bins, and leaf-edge alpha-test shadow crawling on trees — even with a completely static camera. Live A/B on RTX 3080 Ti (1440p DLSS Quality, `Xbox S` SPBU Alpha) also showed **0 average FPS gain** (`40 fps -> 40 fps`).
  - *Root cause:* RAGE 9's RT shadow passes already perform temporal checkerboard sampling; stacking half-rate wave-skipping (`LARP_HALF_RATE_RT=1`) creates double-checkerboard striped line flicker even with tightened 5 cm (`0.0025f`), `dot > 0.9985f`, `LARP_RT_SHADOW_CAP 16u`, near-field `rq_tmin >= 0.02f`, partner `rq_tmin` parity (`<= 15%`), and ray-axis co-planarity (`< 0.015f`) guards.
  - *Status:* **`LARP_HALF_RATE_RT` stays strictly OFF by default** (`crates/larp-gpu/src/console.rs:is_half_rate_rt()`). Note: `LARP_CHRONO_RT` is a separate mode (lean 120 m RTGI + 0-ray collision, default ON only for `handheld`).
- **`rt_dynamic_shadows = off` on Desktop Presets:**
  - *Symptom:* Player character fails to cast a clear, grounded shadow onto the asphalt.
  - *Status:* Kept **`on`** on desktop `Low` / `Xbox S` / `Xbox X` (`crates/larp-hle/src/settings.rs`).
- **Default `LARP_ROOT_ARG_SKIP=1` (Graphics Root-Argument Redundancy Elimination):**
  - *Symptom:* Stale graphics root constants and world flicker on NVIDIA mesh pipelines.
  - *Status:* **Fixed to default OFF** for graphics in `crates/larp-gpu/src/draw.rs` (`root_arg_skip()` matches `root_arg_skip_for()`; opt-in via `LARP_ROOT_ARG_SKIP=1`, while compute root-arg skipping remains ON).
- **Default `LARP_GPU_UPLOAD=auto` (`D3D12_HEAP_TYPE_GPU_UPLOAD` / ReBAR on `Pool::FedHeap` & `Pool::Upload`):**
  - *Symptom:* World shadows, grass/foliage lighting, and shaders flicker/disco violently at night or while driving when `Pool::FedHeap` uses `GPU_UPLOAD`.
  - *Status:* **`Pool::FedHeap` stays strictly on `Standard` upload.** Added opt-in **`LARP_GPU_UPLOAD=upload-only`** (+ `_mm_sfence()`), which restricts ReBAR strictly to `Pool::Upload` staging buffers on `>= 10 GiB` VRAM GPUs (kept strictly opt-in; never auto-enabled by `LARP_SWEET_SPOT`).
- **Promoted Bindings Port (`feat/promoted-bindings`, commit `229e079`):**
  - *Symptom:* Giant black-and-white blocky square tiles and inverted/blown-out screen regions immediately upon entering the 3D world — persists even with `LARP_SWEET_SPOT=0` and `LARP_SHADER_REPLACE=off`.
  - *Status:* **Parked on `feat/promoted-bindings`** and excluded from `main` / `v0.6.11` until the promoted table/descriptor binding regression is isolated.
- **`LARP_SWEET_SPOT=1` (30 RAGE 9 Micro-Cuts + `VRS+` + `Smart` Phases) as Default-ON on `Xbox S`:**
  - *Result:* Clean visuals (0 glitches), but live A/B on RTX 3080 Ti (1440p DLSS Quality, `Xbox S` SPBU Alpha) showed **0 FPS gain** (`40 fps / 24.7 ms` -> `40 fps / 25.2 ms`, 98–99% GPU-bound), because `Xbox S` already runs most secondary effects (`volumetrics`, `tessellation`, `pom`) at low/off while RTGI + RT + internal render resolution dominate the ~25 ms GPU budget.
  - *Status:* **Kept strictly opt-in (`default OFF`, `LARP_SWEET_SPOT=1`)** on `main` / `v0.6.11`.
- **Default `LARP_DYNAMIC_CULL=1` (Live `frame_settings_mgr_apply` commits during gameplay):**
  - *Symptom:* Modifying `small_cull_threshold` frequently (3s cooldown, out-of-range `5.0`/`6.0` clamps) via `frame_settings_mgr_apply` while the world is rendering can disturb active shadow/lighting state.
  - *Status:* **Kept `OFF` by default** in `crates/larp-hle/src/settings.rs` (`LARP_DYNAMIC_CULL=1` is opt-in only, hardened in `v0.6.10` with a 10s cooldown, valid `0.0..=4.0` clamp, `mouselook::in_world()` gate, and value deduplication).
- **Starving RAGE 9's Temporal Denoiser (`global_illumination_quality = low` + `ssro_sample_count < 4` on Desktop):**
  - *Symptom:* Dropping RTGI below `medium` or `ssro_sample_count` below `4` causes temporal shadow boiling on asphalt, foliage crawling, and contact-shadow jitter on static objects even with `LARP_CHRONO_RT=0`.
  - *Status:* Desktop `Low` (`ULTRA_LIGHT_SOFT_DEFAULTS` in `crates/larp-hle/src/settings.rs`) keeps `global_illumination_quality = medium` and `ssro_sample_count = 4` as the denoiser floor while using `rt_directional_shadows = low`, `rt_local_shadows = low`, `bvh_quality = low`, `deepsurface_quality = low`, and `draw_scale = 70%`.
- **Auto-Enabling `HyperDRS` + `max_tex_upgrades_per_frame = 1..2` on Desktop `UltraLight`:**
  - *Symptom:* Confirmed in F9 telemetry: caused `1% low` to collapse from `38 fps` (Balanced) down to `7-9 fps` with `1013-1035 ms` hitches.
  - *Status:* `HyperDRS` stays **OFF by default on desktop** (`Low`/`Xbox S`/`Xbox X`, opt-in via `LARP_DRS=<fps>`), hardened in `v0.6.10` with `reset_after_transition()` + 8-frame settle window (`drs.rs`) so post-transition reset spikes never poison `p99`/EMA, and `max_tex_upgrades_per_frame` stays at `8`.
- **Disabling Hardware VRS (`Mode::Off`) vs `LARP_ENABLE_NATIVE_GFX=1` & CSM Stagger (`25`/`26`):**
  - *Symptom 1:* Disabling hardware VRS completely (`Mode::Off`) loses ~15–20% GPU pixel-shading throughput.
  - *Symptom 2:* Enabling `LARP_ENABLE_NATIVE_GFX=1` or CSM RenderPhase Stagger (`25`/`26`, `LARP_INTERLEAVED_PHASES=all`) produced a giant pixelated black box around the player character in live testing.
  - *Status:* `LARP_ENABLE_NATIVE_GFX=1` and CSM stagger (`25`/`26`) stay **disabled** (audit confirmed CSM `25`/`26` share phase `22`'s per-frame cleared depth target array, so skipping them leaves empty depth slices). `crates/larp-gpu/src/vrs.rs` enables Tier-2 VelocityVRS (`Mode::Foveated` / `VRS+`) under `LARP_SWEET_SPOT` (opt-in via `LARP_SWEET_SPOT=1` or `LARP_VRS=foveated`), while `Low` / `Xbox S` / `Xbox X` / Intel Arc default to native RAGE VRS (`Mode::On`).
- **Auto-Enabling `LARP_RAM_TRIM` (`SetProcessWorkingSetSizeEx(-1, -1, 0)`) on Desktop Profiles (`drivercache.rs`):**
  - *Symptom:* Confirmed in F9 live A/B testing: evicted ~8 GB of live game RAM (`9.9 GB -> 1.2-2.0 GB`), triggering continuous CPU page-fault storms that starved the GPU (`99% -> 86%`) and **cost -14 to -19 FPS** (`53 fps -> 34 fps`).
  - *Status:* **Global `SetProcessWorkingSetSizeEx` stays disabled by default on all desktop profiles** (`Low`, `Xbox S`, `Xbox X`; kept auto-ON only for constrained `pascal-4gb` / `handheld`). Added opt-in **`LARP_RAM_TRIM=targeted`** (`v0.6.10`) to evict only cold file-backed NVIDIA/AMD/Intel/`D3DSCache` mappings via `VirtualUnlock` without touching active `MEM_PRIVATE` game RAM.
- **Auto-Enabling `LARP_RTGI_ONLY` (`console.rs`) & `LARP_RT_LITE` (`rt.rs`) on Desktop `Low`:**
  - *Symptom:* Caused shadow/shader disco flicker and inflated RT VRAM (`186 MB -> 327 MB`) compared to `Balanced`.
  - *Status:* **Disabled by default on desktop `Low`** (kept for `handheld` / `pascal-4gb`, opt-in via `LARP_RTGI_ONLY=1` / `LARP_RT_LITE=1`).
- **Interleaving `PHASE_REFLECTION_MAP` (`18`) at 30 Hz at Night:**
  - *Symptom:* Car headlights and taillights disco-flicker at night (`apps/larp/src/hooks.rs`).
  - *Status:* `Low`, `Handheld`, and opt-in `LARP_SWEET_SPOT=1` use `LARP_INTERLEAVED_PHASES=smart`, which strictly keeps phase `18` full-rate at night (`is_night() == true`) **and** during fast driving/camera motion (`v0.6.10` velocity gate), and never skips CSM `25`/`26` or hair `48`.

---

## 2. Ray Tracing & BVH Traps
- **Default `LARP_RT_BEHIND_CULL=1` (Behind-Camera / Tiny-Prop TLAS Culling & Distant `FORCE_OPAQUE` in `rt.rs::INSTANCES`):**
  - *Symptom:* Severe temporal shadow/GI blotch flickering in interiors even with a completely static camera (large dark blotches morphing/popping across the character's shirt, floor, sofa, walls, and counter every ~0.5 s across all profiles).
  - *Root cause:* `hooks.rs` feeds `CAMERA_POSE` from all viewports (`0..16`, including reflection/secondary cameras) with `-matrix[2]` (which in Z-up RAGE 9 is `-up`, not forward) and a 4-frame staleness cutoff (`BEHIND_CULL_MAX_STALE_FRAMES`), causing `cull_enabled` / `FORCE_OPAQUE` to flip-flop in `INSTANCES` and starve 360° `ScreenProbes` / `IrradianceCache` bounce rays.
  - *Status:* **Disabled by default** in `crates/larp-gpu/src/rt.rs` (`behind_cull_enabled()` defaults `false`; opt-in via `LARP_RT_BEHIND_CULL=1`).
- **Disabling RT (`LARP_RT=off`):**
  - *Symptom:* Empty TLAS causes 100% ray misses → indoor `ScreenProbes` & `IrradianceCache` treat walls/ceilings as open HDR sky → white-out blown-out bloom in interiors.
- **Disabling Title Denoisers (`LARP_TITLE_DENOISERS=0`):**
  - *Symptom:* Red/salmon car-window reflection artifacts AND **16–34% GPU performance regression** in reflective scenes.
- **Forcing `LARP_RT_FAST_TRACE=all` on 6–8 GB GPUs:**
  - *Symptom:* Inflates static BLAS size ~1.47× on NVIDIA, overflowing fixed title RT pools and leaving holes in RT shadows. Keep default `TlasOnly`.
- **Shrinking `POOL_MB` (Sparse RT Positions Virtual Cap) below 512 MiB on Full-RT Desktop:**
  - *Symptom:* Overflows in dense city/night scenes (~240 MiB live) and causes flickering black flecks when full RT reflections are active (`crates/larp-gpu/src/rt.rs`). (Note: `256 MiB` under `LARP_RT_LITE=1` / `<7 GiB` GPUs and `128 MiB` on `handheld` remain safe when reflections are lowered.)
- **Deferring `BuildRaytracingAccelerationStructureBatched2X` (`rt.rs::built`) across frames:**
  - *Why it fails:* `title_scratch` and `post_asks` are bound synchronously to the current frame's command list; deferring across frames corrupts scratch memory / causes TDR.
- **Merging / Reusing `RayQuery` Handles Across Multiple `TraceRayInline` Sites (`static RayQuery` or hoisted local `RayQuery`):**
  - *Symptom:* Instant ~8-second GPU TDR hang (`0x887A0006` / `DXGI_ERROR_DEVICE_HUNG`) on the first world RTGI/reflection submission (e.g. `6d7fe7745ab9c6d8`, `3592426e3e9142d8`, `f22a76fcb967ee59`) when a single `RayQuery` handle is reused across divergent `TraceRayInline` branches or different TLASes (`scene0`/`scene1`) on NVIDIA DXR 1.1 drivers.
  - *Status:* Keep one dedicated `RayQuery` variable per `TraceRayInline` site; pure ALU/load optimizations inside `siteN_commits` (hoisted `t252`/`t253` cache, hardware `f32tof16`, `Load4` UV matrix) remain safe.

---

## 3. Shader & Mesh Shader Traps
- **4 Parked Foliage/PBR Mesh Shaders in `shaders/disabled/` (`RETIRED` in `shader_replace.rs`):**
  - `adc5c689b0552cc2`, `89a622617919c92a`, `a6a6702e5c2a8ba9`, `b7a81f5b96f4ca93`.
  - *Symptom:* Static `ud[...]` constant-row indexing in `cbuffer UserData` triggers NVIDIA `USER_ZERO` hazard → black objects, red foliage flicker, or tree model swapping.
- **Motion-Coarse VRS / `draw_scale < 100%` + `deepsurface=low` on `ultra-light`:**
  - *Symptom:* Pixelated / shimmering moving asphalt and road surfaces (`v0.4.2` fix).
- **Post-Optimization CFG Block-Splitting (`guard_table_shift_loads()` in `larp-shader/src/emit/bitcode/opt.rs`):**
  - *Symptom:* Instant ~8-second GPU TDR hang (`0x887A0006` / `DXGI_ERROR_DEVICE_HUNG`) on the very first world compute submission (submission `7778`), even though `dxil.dll` validated the synthetic unit test.
  - *Why it fails:* Appending split `load_blk`/`join` blocks to the end of `Module::blocks` after optimization breaks reverse post-order block ordering and splits blocks containing divergent table loads / wave ops / barriers, causing NVIDIA's DXIL compiler to miscompile or deadlock warps. Keep `listed_shift` flat `select(in_heap, offset, shift_at(index))`.

---

## 4. CPU / Memory / Threading Traps
- **Enabling `LARP_OPT_RELEASE_HELD` / `LARP_OPT_VIEW_MIRROR` (`renderopt.rs`):**
  - *Result:* Benchmarked **-4.1 FPS slower** on Ryzen 5 7600 + RTX 3070 (`renderopt.rs:7-12`). Kept opt-in (`OFF` by default). *(Note: `LARP_VIEW_STRIPES` is independent and remains **ON** by default in `renderopt.rs:48-54` to prevent heap lock contention during streaming bursts.)*
- **Lowering `g_mem_stream_pool_budget`:**
  - *Symptom:* Deadlocks non-evictable loads (map, phone) and triggers tens of thousands of streaming retries per frame.
- **Calling `SetResidencyPriority` on D3D12MA Placed Mip Textures:**
  - *Symptom:* Violates D3D12 spec and triggers `DXGI_ERROR_INVALID_CALL` (`0x887A0001`). Only alias-pool heaps (`poolheap.rs`) may use it.
- **Native / DLAA (`scale >= 0.98`) on a `0x60` (Series S) Guest:**
  - *Symptom:* Title hard-asserts at `title+0x2219650`.
- **Leaving ≥ 2 MiB Unused in Back-Buffer Budget:**
  - *Symptom:* Title hard-asserts at `title+0x247AF2D`.
- **Clamping `THREAD_PRIORITY_TIME_CRITICAL` or throttling `"D3D Background Thread"`:**
  - *Symptom:* Audio crackling on 6C CPUs and multi-second NVIDIA shader compiler priority-inversion stalls.

---

## 5. Dead Architecture (Removed in Cleanup)
- **7 `pascal-*` / `rage-diet` crates + `shaders/pascal/*.hlsl` + `draw_cull.rs`:**
  - Were never invoked in the live D3D12 hot path (CPU frustum culling is impossible on RAGE 9's GPU-driven `ExecuteIndirect` pipeline). Removed to keep builds fast and honest.
