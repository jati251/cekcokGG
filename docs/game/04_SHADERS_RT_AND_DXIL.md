# 04 — Shader (`shaders.rpf`), Ray Tracing (DXR 1.1) & Translasi DXIL

Dokumentasi teknis seluruh jalur shader GTA VI dari arsip **`shaders.rpf`** (~392.6 MiB) hingga kompilasi DXIL & eksekusi di host D3D12 (`crates/larp-shader`, `crates/larp-gpu/src/rt.rs`, `crates/larp-gpu/src/shader_replace.rs`).

---

## 1. Pipeline Translasi RDNA2 → DXIL (`crates/larp-shader`)

GTA VI di Xbox Series menyimpan shader dalam biner ISA **AMD RDNA2 / Scarlett** di dalam kontainer RAGE (`shaders.rpf` / format `SGD5`). `cekcokGG` menerjemahkannya secara on-the-fly (dan menyimpannya ke shader cache) menjadi **DXIL (Shader Model 6.x)** untuk dijalankan di GPU PC (NVIDIA / AMD / Intel).

### Pass Optimasi DXIL yang Aktif di `cekcokGG`
1. **NVIDIA `USER_ZERO` Hoisting:** Menghilangkan pembacaan berulang konstanta nol user-data.
2. **LLVM `arcp` (1-cycle `MUFU.RCP`) & Dynamic `FMad`:** Menurunkan divisi floating-point dan fusi multiply-add ke instruksi hardware cepat.
3. **Guarded `CondBr` LICM:** Loop-Invariant Code Motion aman di dalam cabang bersyarat.
4. **`coalesce_raw_stores` & Wide 4-Dword Scalar Loads (`Load4`):** Menggabungkan store/load memori raw buffer untuk memangkas bandwidth.
5. **Exact Range Bounds:** Menghilangkan bounds check berlebih pada akses tabel/buffer terverifikasi.

> **PERINGATAN KERAS (NVIDIA TDR `0x887A0006`):**
> **JANGAN pernah menambahkan pass post-opt yang memecah basic block (CFG block-splitting) dan menempelkan block baru di akhir `Module::blocks`** (seperti `guard_table_shift_loads()` yang sudah dihapus di commit `a20d1b7`). Hal ini merusak urutan RPO dan konvergensi warp pada compiler driver NVIDIA dan menyebabkan GPU hang pada frame dunia pertama! Detail lengkap di [../THINGS_THAT_DONT_WORK.md](../THINGS_THAT_DONT_WORK.md).

---

## 2. Katalog Shader Replacement & Hash Terpetakan (`shader_replace.rs`)

Mekanisme penggantian shader (`crates/larp-gpu/src/shader_replace.rs`) menukar payload `.dxil` berdasarkan **16 digit hex hash program title + stage** (`<hash>.<stage>.dxil`), dengan tetap mempertahankan kontrak binding `PSV0` & `.views` / `.interface`.

### A. Native Graphics Shaders — Zero-GS / DoF / Hair (`ZERO_GS_SAFE_GFX`)
7 shader grafis native hasil promosi `#2811` (aktif default, opt-out via `LARP_ZERO_GS=0`):
- **Vertex (5):**
  - `1d7b30217b395cd8.vertex`
  - `23f70fe3863757dc.vertex`
  - `25ebc92075b62822.vertex`
  - `72c739b61097456d.vertex`
  - `e732a8b4bea4c0dd.vertex`
- **Pixel (2):**
  - `456f02b52910aabc.pixel`
  - `2d0cace65bc05bb2.pixel`

### B. Ray Tracing Compute Shaders (24+ Hash Terpetakan)

#### 1. `RTShadowTrace32*` (20 Shader — Sun & Temporal RT Shadows)
- **Optimasi aktif di HLSL (`shaders/replace/`):**
  - Konversi `f32 -> f16` software IEEE-754 diganti instruksi hardware `f32tof16` (512× di seluruh 256 fungsi `siteN_commits`).
  - Hoisting cache `_larp_{rec,mat,uv}_{slot,shift}` yang menghilangkan 100% load inner-loop `t252`/`t253`.
  - Vektorisasi pembacaan matriks UV menjadi `Load4` (256×).
- **Hash Tiled Temporal RT Shadows (4):**
  - `1250dc0656b3c091`, `ffd9788ba9fec033`, `693d1d787d4a22eb`, `7ec122fc9eedf367`

> **PERINGATAN KERAS (NVIDIA DXR 1.1):**
> **JANGAN pernah menggabungkan/menggunakan ulang satu objek `RayQuery` lintas beberapa `siteN` call site** dalam satu fungsi shader! Driver NVIDIA DXR 1.1 mewajibkan handle `RayQuery` terpisah per call site (lihat commit `7fcc037` dan [../THINGS_THAT_DONT_WORK.md](../THINGS_THAT_DONT_WORK.md)).

#### 2. Local-Light RT Shadows (`trace_shadow_rays.hlsli` — 5 Hash)
- `07c93bfb77fecebb`, `002e93a6cc2aa355`, `0e64f14fae060d04`, `96ccb14ef981fd85`, `dbdbf36298727135`

#### 3. RT Reflections (`RaytraceVBuffer_*` — 6 Hash)
- `08e50a381bf0a55d`, `0fa0a1fcb90a8d21`, `381ef16494cc782d`, `41d9434155880e8a`, `6d7fe7745ab9c6d8`, `8e5d070d8d4793ea`

#### 4. ScreenProbes RTGI (`ScreenProbes_TraceRays_*` — 8 Hash)
- `ca91c1392fd098a4`, `d5f6125b52723fc9` (`BVH_{Shared,Mixed}_ShaderBinning_WithFar`)
- `306e8053bb5c7b83` (`RayBinning_BVH_Shared_ShaderBinning_WithFar`)
- `f22a76fcb967ee59` (`RayBinning_BVH_Mixed_ShaderBinning_WithFar`)
- `0f9382de73901605`, `f76abe011ea678b3`, `3adb6fc86da11a5b`, `9ac4b1d124bf5473`

#### 5. Ray-Traced Particle Collision (`CollisionRaytraced` — 1 Hash)
- `caf96a3229145fa6`

---

## 3. Host Ray Tracing & `XboxBvhBuilder.dll` → DXR 1.1 (`crates/larp-gpu/src/rt.rs`)

- Di konsol, game memakai **`XboxBvhBuilder.dll`** dan data pre-built **`pack/core_bvh4/core_bvh4.rpf`** (~7.73 GiB) untuk membangun BVH4 RDNA2.
- Di `cekcokGG`, host GPU membangun struktur akselerasi **D3D12 DXR 1.1** dengan optimasi:
  - **Slab `PREFER_FAST_TRACE`:** Memprioritaskan kecepatan traversal ray di GPU.
  - **Behind-Camera TLAS Pruning (`LARP_RT_BEHIND_CULL`, core default ON):** Memangkas prop/foliage jauh yang berada di belakang frustum kamera (pose kamera dikirim dari viewport hook).
  - **Distant `FORCE_OPAQUE` & Tiny-Prop TLAS Cull:** Menghindari any-hit shader pada objek jauh yang tidak perlu alpha-test.
  - **Scoped UAV Barriers + `keep_alive` COM Safety:** Meminimalkan pipeline stall saat membangun/mengupdate BLAS/TLAS.
  - **Vectorized `TRIANGLES` (`vb.Load2`):** Mempercepat penyalinan posisi segitiga ke sparse positions pool.
