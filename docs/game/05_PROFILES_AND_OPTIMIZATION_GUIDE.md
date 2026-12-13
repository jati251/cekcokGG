# 05 — Arsitektur 3 Profile (`Low`, `Xbox S`, `Xbox X`) & Panduan Optimasi

Dokumentasi bagaimana `cekcokGG` memetakan 3 profile utama ke mode konsol GTA VI (`0x60` / `0x64`), blok pengaturan RAGE 9, dan fitur core PC yang selalu aktif.

---

## 1. Perbandingan 3 Profile Pakem (`Console` Enum)

Definisi kanonikal ada di [crates/larp-gpu/src/console.rs](file:///c:/CODE/cekcokGG/crates/larp-gpu/src/console.rs), [crates/larp-hle/src/settings.rs](file:///c:/CODE/cekcokGG/crates/larp-hle/src/settings.rs), dan Launcher (`launcher/src-tauri/src/config.rs` & `launcher/src/controls.ts`).

| Aspek | `Low` (`low`) | `Xbox S` (`xbox-s`, Default) | `Xbox X` (`xbox-x`) |
|---|---|---|---|
| **Enum Rust** | `Console::Low` | `Console::XboxS` | `Console::XboxX` |
| **Label UI / F10 / HUD** | `Low` / `cekcokGG · Low` | `Xbox S` / `cekcokGG · Xbox S` | `Xbox X` / `cekcokGG · Xbox X` |
| **Guest Device Type** | `0x60` (Series S) | `0x60` (Series S) | `0x64` (Series X) |
| **Guest Title Memory** | `7,776 MiB` | `7,776 MiB` | `10 GiB GPU + 3.5 GiB std` |
| **RAGE 9 Graphics Override** | `ULTRA_LIGHT_SOFT_DEFAULTS` (ringan, BVH/RT shadow `low`, GI `medium`, `ssro=4`, 50% crowd/traffic, 70% draw scale) | **ZERO override** (100% original default Xbox Series S) | **ZERO override** (100% original default Xbox Series X) |
| **Core PC Engine/GPU/DXIL Opts** | **Aktif (Core)** | **Aktif (Core)** | **Aktif (Core)** |
| **Turbo (`drs` + `max_aniso` cap)** | Default ON (`LARP_TURBO=0` untuk matikan) | Default OFF | Default OFF |
| **Native / DLAA Upscaler** | Dibatasi (guest Series S `0x60`) | Dibatasi (guest Series S `0x60`) | **Didukung** (Series X `0x64`) |
| **Live Switch di F10** | Ya (langsung aktif frame berikutnya) | Ya (reset `soft_default` ke `None`) | Ya (reset `soft_default` ke `None`) |

> **Kompatibilitas Mundur (Legacy Aliases):**
> Nilai lama di `settings.ini`, `launcher-config.json`, `LARP_PROFILE`, atau `--console` tetap otomatis dipetakan agar tidak memecahkan konfigurasi lama:
> - `low-end`, `ultra-light`, `super-low`, `handheld`, `pascal-4gb`, `potato` → **`low`**
> - `balanced`, `pc-optimized`, `series-s`, `med`, `medium` → **`xbox-s`**
> - `high`, `ultra`, `series-x` → **`xbox-x`**

---

## 2. Optimasi Core PC (Selalu Aktif di `Low`, `Xbox S`, & `Xbox X`)

Sejak commit `c3308c0`, semua optimasi host/emulator yang tidak menurunkan visual dipromosikan menjadi fitur **core** untuk ketiga profile:

1. **VRAM Shield & Memory Management:**
   - `cardmem.rs` (`placement_cap`): menyisakan ruang VRAM aman untuk DLSS/FSR/FG dan mencegah crash `0x887A0005`.
   - `drivercache.rs`: trimming berkala `DXCache` driver agar tidak membengkak di RAM/VRAM.
   - `ownedslab.rs`, `pager.rs`, `texheap.rs`, `shadow.rs`: manajemen slab, arena keep, block sizing, dan copy budget sesuai kapasitas VRAM GPU host.
2. **Texture & Mip Streaming:**
   - `mips.rs`: relief mip otomatis saat tekanan VRAM tinggi.
   - `mip_bias.rs`: auto negative mip bias saat upscaler aktif agar tekstur tetap tajam.
3. **Ray Tracing & BVH Host (`rt.rs`):**
   - Behind-camera TLAS prop/foliage pruning (`LARP_RT_BEHIND_CULL`).
   - Slab `PREFER_FAST_TRACE`, distant `FORCE_OPAQUE`, vectorized `TRIANGLES` (`vb.Load2`), dan scoped UAV barriers.
4. **Threading & Command Recording:**
   - `apps/larp/src/subrender.rs`: 5 worker default yang menjaga async compute native RAGE 9.
   - `list/thin.rs`, `queues.rs`, `pipeline/make.rs`: deferred command list translation, vendor-aware queue tuning (NVIDIA/AMD/Intel), dan pipeline worker scaling adaptif.
5. **DXIL Compiler & Zero-GS Native Shaders:**
   - `larp-shader`: `USER_ZERO` hoisting, `arcp`, dynamic `FMad`, guarded `CondBr` LICM, `coalesce_raw_stores`, `Load4`, exact range bounds.
   - `shader_replace.rs`: 7 shader native `#2811` Zero-GS + 20 shader `RTShadowTrace32*` yang sudah dioptimasi.

---

## 3. Cheat Sheet Environment Variable (`LARP_*`) untuk Debugging & A/B Test

| Env Var | Nilai | Fungsi |
|---|---|---|
| `LARP_PROFILE` | `low` \| `xbox-s` \| `xbox-x` | Override profile aktif. |
| `LARP_TURBO` | `1` \| `0` | Paksa nyala/mati DRS + MaxAniso cap. |
| `LARP_ZERO_GS` | `0` | Matikan 7 shader native Zero-GS untuk A/B test. |
| `LARP_RT_BEHIND_CULL` | `0` \| `1` | Matikan/paksa behind-camera TLAS pruning. |
| `LARP_RT_LITE` | `1` \| `0` | Aktifkan mode Hybrid RT Lite (hemat 300–600 MB VRAM di GPU 6 GB). |
| `LARP_NO_RT_LIGHTWEIGHT` | `1` \| `0` | Mode 0-ray RT untuk GPU non-DXR / 4 GB VRAM. |
| `LARP_D3D12_DEBUG` | `1` | Aktifkan D3D12 debug layer untuk diagnosa GPU fault / TDR. |
| `LARP_SUBRENDER_WORKERS` | `0` \| `5..8` | Override jumlah thread perekam command list. |
| `LARP_DYNAMIC_CULL` | `1` | Opt-in dynamic `small_cull_threshold` saat FPS turun. |

---

## 4. Aturan Emas & Guardrail Eksperimen

1. **Selalu jaga `bvh_quality = low`, `rt_directional_shadows = low`, `rt_local_shadows = low` di `Low`:** Native Xbox Series S memakai `low` (~145 MB RT VRAM). Mengubahnya ke `medium` justru membengkakkan RT VRAM menjadi ~357 MB (+212 MB) dan membuat `Low` lebih lambat dari `Xbox S`!
2. **Jangan turunkan `ssro_sample_count` di bawah `4` atau `global_illumination_quality` di bawah `medium` pada desktop:** Menurunkan keduanya memicu *temporal shadow boiling* & foliage flicker parah.
3. **Jangan ubah RAGE graphics overrides di `Xbox S` atau `Xbox X`:** Keduanya dirancang sebagai baseline original konsol 1:1 dengan seluruh kecepatan datang dari layer core PC.
4. **Cek [../THINGS_THAT_DONT_WORK.md](../THINGS_THAT_DONT_WORK.md)** sebelum menyentuh `RayQuery`, CFG compiler pass, atau `RTGI_ONLY` di desktop.
