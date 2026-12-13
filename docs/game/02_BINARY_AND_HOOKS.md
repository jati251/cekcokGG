# 02 — Arsitektur Binary `game_scarlett_master.exe` & Katalog Hook

Referensi teknis struktur biner **`game_scarlett_master.exe`** (build `1.0.2.1`) dan seluruh detour/code-patch yang dipasang oleh `cekcokGG` ([crates/larp-game/src/lib.rs](file:///c:/CODE/cekcokGG/crates/larp-game/src/lib.rs) & [crates/larp-game/src/hooks.rs](file:///c:/CODE/cekcokGG/crates/larp-game/src/hooks.rs)).

---

## 1. Identitas Binary & Deteksi Konsol (Guest Mode)

- **File:** `game_scarlett_master.exe` (PE64 x86-64, 120,181,760 bytes)
- **BLAKE3:** `b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93`
- **Identifikasi Konsol (`XSystemGetDeviceType` / `console_mode`):**
  Disediakan oleh [crates/larp-hle/src/modules/xsystem.rs](file:///c:/CODE/cekcokGG/crates/larp-hle/src/modules/xsystem.rs):
  - **`0x60` (Xbox Series S / Lockhart):** Dipakai oleh profile **`Low`** dan **`Xbox S`**. Title memory = `(0, 7_776 MiB)`. Game secara native memilih preset Series S (1080p target, `bvh_quality = low`, `rt_directional_shadows = low`, `rt_local_shadows = low`, ~145–190 MB RT VRAM).
  - **`0x64` (Xbox Series X / Anaconda):** Dipakai oleh profile **`Xbox X`**. Title memory = `(10 GiB GPU-optimal, 3.5 GiB standard)`. Game memilih preset Series X (4K target, kualitas RAGE & RT lebih tinggi, mendukung mode upscaler `native` / DLAA).

> Lihat juga [../SERIES_S_CALLERS_AUDIT.md](../SERIES_S_CALLERS_AUDIT.md) untuk audit detail fungsi di dalam game yang membaca device type `0x60` vs `0x64`.

---

## 2. Verified Code Patches (`KNOWN_BUILDS` di `crates/larp-game/src/lib.rs`)

### A. Button Prompts Hook (`key_prompts`)
Memungkinkan penggantian ikon tombol Xbox ke ikon Keyboard/Mouse PC atau PlayStation secara dinamis:
- `movie_address_builder`: RVA `0x062F3388` (pointer)
- `string_assign`: RVA `0x00EBBA60`
- `class_lookup`: RVA `0x058F2B90` (prologue: `56 57 53 48 83 EC 60` -> `push rsi; push rdi; push rbx; sub rsp, 0x60`)

### B. Title Denoiser Patches (`denoiser_filters` & `denoiser_histories`)
Digunakan saat **DLSS Ray Reconstruction** aktif (`denoiser_filters`) atau saat `LARP_TITLE_DENOISERS=0` (`denoiser_histories`):

| Patch | RVA | Grup | Fungsi |
|---|---|---|---|
| `reflections: spatial filter off` | `0x015EB674` | `denoiser_filters` | Mematikan filter spasial refleksi bawaan game agar DLSS RR men-denoise langsung. |
| `reflections: blur count 0` | `0x01EED726` | `denoiser_filters` | Menyetel jumlah pass blur refleksi ke 0 (`xor ecx, ecx`). |
| `reflections: history length 1` | `0x0358E470` | `denoiser_histories` | Membatasi panjang history temporal refleksi ke 1 frame. |
| `reflections: history length 1 (second)` | `0x0358E486` | `denoiser_histories` | Path kedua panjang history temporal refleksi. |
| `reflections: camera cut each frame` | `0x0022AF09` | `denoiser_histories` | Memaksa reset temporal refleksi tiap frame. |
| `GI: camera cut each frame` | `0x0022A3E9` | `denoiser_histories` | Memaksa reset temporal GI tiap frame. |

---

## 3. Subsistem Detour & Hook di `crates/larp-game/src/hooks.rs`

Seluruh hook pada build `1.0.2.1` memvalidasi byte prologue sebelum memasang detour (`Function { rva, entry, rip_relative }`). Berikut ringkasan 28 subsistem hook utama yang terpetakan:

### A. Memory, Pager & GPU Buffer Management
1. **`Pieces`** (`gbuf_create_resource`, `tex_lock`, `gctx_set_root_srv`, `cctx_set_root_srv`, `xmem_bvh_title_geometry_from_drawable_q`, `gbuf_uav_alias_slot_create_q` + 13 in-place load rewrites `+0x18 -> +0x38`): Memetakan buffer streaming title menjadi sub-alokasi ("pieces") di dalam buffer host D3D12.
2. **`StreamedChunks`** (`xmem_pager_writeback_ranges_if_unaliased_q`, `xmem_stream_free_single_chunk_q`, `xmem_resource_map_release_q`, `gbuf_vertex_copy_fill*`): Melacak siklus hidup chunk fisik antara Window A (CPU) dan Window B (GPU) milik streaming pager RAGE.
3. **`StreamPager`**, **`HeapEvents`**, **`FrameHeapGlobals`**, **`TransientPages`**, **`WcHeapWrites`**, **`WatchedRings`**: Melacak penulisan CPU ke write-combined heap, ring buffer transient per-frame, dan pembebasan halaman memori agar sinkronisasi host GPU minim stall dan `0 MB/frame` spill.
4. **`CopyBack`** & **`ReadbackCalls`**: Menangani readback GPU→CPU (seperti rain height range `RainHeightRange` dan query CPU).

### B. Rendering, Upscaler, Texture & Settings
5. **`SettingsManager`**: Meng-hook `frame_settings_mgr_apply` untuk menyuntikkan blok `0x6F8` byte setting grafis RAGE 9 secara live (F10 menu & `settings.ini`) tanpa perlu restart game.
6. **`UpscalerMode`** & **`Viewports`** & **`Capacities`**: Mengintersep konfigurasi resolusi render/output, kapasitas render target, serta kamera viewport (termasuk pose kamera world-space yang dikirim ke `larp_gpu::rt` untuk behind-camera TLAS pruning).
7. **`MipCounts`** (`crates/larp-game/src/mips.rs`): Mengontrol level mipmap tekstur yang di-stream (`texture_detail`: full / -1 / -2 level) dan relief otomatis saat VRAM tertekan.
8. **`RenderPhases`**, **`GlobalTables`**, **`DescriptorTables`**, **`ViewItems`**, **`MaterialInstances`**, **`RecordPool`**: Melacak fase render RAGE (shadow, G-buffer, lighting, RT, post-FX), descriptor table, dan material instance.
9. **`WaterSetB`** & **`VideoPlanes`**: Sinkronisasi buffer air dan plane video Bink 2.
10. **`FenceWait`**: Intersepsi penantian GPU fence dari thread title.

### C. Gameplay, Camera, Audio & CPU Simulation
11. **`Subrender` (`crates/larp-game/src/subrender.rs` & `apps/larp/src/subrender.rs`)**: Mengatur jumlah thread perekam command list RAGE (core PC memilih 5 worker default untuk menjaga async compute native RAGE).
12. **`Population`**: Kontrol live **`crowd_density`** (pejalan kaki & skenario, 0%–150%) dan **`traffic_density`** (kendaraan jalan & parkir, 0%–150%).
13. **`FirstPerson`**: Toggle kamera orang pertama (jalan kaki & berkendara, hotkey `F7`).
14. **`Weather`**: Perbaikan / kontrol cuaca (`LARP_WEATHER_FIX=1`).
15. **`AimVignette`**: Patch kode biner untuk mematikan vignette gelap & shift exposure saat membidik atau melaju kencang (`aim_vignette = off`).
16. **`Speech`** & **`Tunables`**: Hook dialog/audio dan tunable engine RAGE.
