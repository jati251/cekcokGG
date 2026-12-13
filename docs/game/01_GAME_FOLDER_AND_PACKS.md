# 01 — Struktur Folder Game, Arsip RPF8, DLL & Pack

Dokumentasi isi direktori retail **`C:\Games\Grand Theft Auto VI\game`** (build Xbox Series / Scarlett `1.0.2.1`).

---

## 1. Executable & Manifest Utama

| File | Ukuran | Fungsi |
|---|---|---|
| `game_scarlett_master.exe` | 120,181,760 B (~114.6 MiB) | Binary utama GTA VI RAGE 9 (PE64 x86-64, GDK/Scarlett). Target utama `cekcokgg.exe run`. |
| `MicrosoftGame.Config` | 2,542 B | Manifest GDK: `TitleId=7952987A`, `Version=1.0.2.1`, `TargetDeviceFamily=Scarlett`, `SMTEnabled=true`, `PersistentLocalStorage=2048MB`, `XboxLockhartTitleMemory=Advanced`, `XboxAnacondaTitleMemory=Advanced`, serta 39 locale bahasa. |
| `microsoft_gameconfig.bin` | 8,192 B | Versi biner terkompilasi dari `MicrosoftGame.Config`. |
| `appxmanifest.xml` | 3,394 B | Manifest paket MSIX/AppX Xbox. |
| `Catalog000.bin` | 815,104 B | Katalog integritas/verifikasi paket Xbox. |
| `layout_3202719e-b4b4-421c-9f8f-70d1c4a7d60b_xs.xml` | 13,698 B | Chunk layout untuk streaming/install Xbox Series (`_xs`). |
| `gameos.xvd` | 348,069,888 B (~332 MiB) | Image virtual disk GameOS Scarlett (tidak dieksekusi langsung oleh `cekcokGG`; API-nya di-HLE oleh `larp-hle`). |
| `darner.exe` | 41,270,784 B (~39.4 MiB) | Tool/companion executable bawaan di direktori instalasi lokal. |
| `resources.pri`, `xbs_*.png`, `Update.alignmentchunk` | ~2.7 MiB total | Aset shell Xbox (logo, splash screen, PRI resource index). |

---

## 2. DLL Bawaan Title (Loaded / Hooked oleh `cekcokGG`)

`cekcokGG` memuat DLL title melalui `larp_loader::load_title_dlls` dan meng-hook beberapa di antaranya pada level fungsi/HLE:

| DLL | Ukuran | Peran di Game & Penanganan di `cekcokGG` |
|---|---|---|
| `XboxBvhBuilder.dll` | 884,224 B | Builder akselerasi Ray Tracing BVH sisi Xbox (RDNA2 BVH4). Di PC, `larp-gpu::rt` mencegat build BLAS/TLAS dan membangunnya via **host D3D12 DXR 1.1** (`PREFER_FAST_TRACE` + slab allocation). |
| `amd_fidelityfx_upscaler_xbox.dll` | 786,432 B | Upscaler FSR bawaan Xbox. `cekcokGG` dapat menggantinya di level hook dengan **NVIDIA DLSS**, **AMD FSR 3.1/4**, atau **Intel XeSS**. |
| `amd_fidelityfx_loader_xbox.dll` | 13,312 B | Loader FidelityFX Xbox. |
| `Bink2Scarlett.dll` | 255,488 B | Decoder video Bink 2 untuk intro & cutscene (`movies.rpf`). Di-attach oleh `larp_hle::modules::bink` (mendukung `skip_intro`). |
| `libHttpClient.GDK.dll` | 975,856 B | Klien HTTP GDK Xbox (networking/telemetry). |
| `XCurl.dll` | 199,152 B | Wrapper libcurl Xbox. |
| `msvcp140*.dll`, `vcruntime140*.dll`, `concrt140.dll`, `vccorlib140.dll`, `vcomp140.dll` | ~1.6 MiB total | Runtime C++ MSVC / OpenMP / Concurrency yang di-bundle bersama game. |

---

## 3. Arsip RPF8 Root (~129.8 GB)

Semua aset utama game disimpan dalam format kontainer **RPF8** (RAGE Package File v8), di-stream langsung melalui **DirectStorage Xbox (`dstorage`)** yang di-HLE oleh `crates/larp-hle/src/modules/dstorage.rs`:

| Arsip RPF8 | Ukuran | Isi Utama |
|---|---|---|
| `levels.rpf` | 76,155,065,056 B (~70.92 GiB) | Geometri peta dunia Leonida/Vice City, building, prop, terrain, LOD/SLOD. |
| `audio.rpf` | 28,543,454,672 B (~26.58 GiB) | Bank audio, dialog, radio, SFX, Foley. |
| `movies.rpf` | 8,832,481,776 B (~8.23 GiB) | Video pre-rendered Bink 2 (`.bk2`). |
| `navmeshes.rpf` | 6,707,512,496 B (~6.25 GiB) | Navigation mesh untuk AI pejalan kaki & kendaraan. |
| `packs.rpf` | 4,798,213,264 B (~4.47 GiB) | Indeks & aset pack inti. |
| `anim.rpf` | 4,407,626,384 B (~4.10 GiB) | Klip animasi karakter, kendaraan, dan cutscenes. |
| `data.rpf` | 481,544,304 B (~459.2 MiB) | Metadata XML/PSO, timecycle, konfigurasi dunia, handling, ped/vehicle popgroups. |
| `shaders.rpf` | 411,695,600 B (~392.6 MiB) | **Seluruh shader Xbox/RDNA2** (VS, PS, CS, MS, AS) dalam format kontainer RAGE/SGD5. Sumber utama translasi DXIL (`larp-shader`). |
| `textures.rpf` | 192,585,024 B (~183.7 MiB) | Tekstur global/bersama (UI, lookup table, noise, environment maps). |
| `common.rpf` | 6,642,192 B (~6.3 MiB) | Konfigurasi engine dasar, skema, font, teks lokalisasi dasar. |
| `script.rpf` | 4,358,960 B (~4.2 MiB) | Bytecode skrip RAGE (`.ysc` / skrip utama). |
| `appdata0.rpf` | 8,880 B | Metadata aplikasi kecil. |

---

## 4. Direktori `pack/` (~28.6 GiB)

Subfolder `pack/` memisahkan konten cerita, konten global tambahan, minigame, dan **struktur pre-built BVH4 Ray Tracing**:

| Folder Pack | Arsip & Ukuran | Peran |
|---|---|---|
| `pack/story000/` | `story000.rpf` (~18.65 GiB), `story000_script.rpf` (~74.4 MiB), `data/` | Aset utama mode Story (misi, karakter, lokasi unik, skrip cerita). |
| `pack/core_bvh4/` | `core_bvh4.rpf` (~7.73 GiB) | **Geometri BVH4 pre-built** untuk Ray Tracing dunia inti (dipakai bersama `XboxBvhBuilder.dll` / diterjemahkan ke DXR BLAS di host PC). |
| `pack/core_restofworld/` | `core_restofworld.rpf` (~1.21 GiB), `data/` | Aset tambahan dunia (streaming eksterior/interior). |
| `pack/shared_minigame000/` | `shared_minigame000.rpf` (~773 MiB), `data/` | Aset minigame bersama. |
| `pack/story000_restofworld/` | `story000_restofworld.rpf` (~189 MiB) | Aset tambahan dunia khusus Story. |
| `pack/shared_minigame000_bvh4/` | `shared_minigame000_bvh4.rpf` (~59.1 MiB) | Data BVH4 Ray Tracing untuk aset minigame. |
| `pack/core_restofworld001/` | `core_restofworld001.rpf` (~773 KiB), `data/` | Patch/ekstensi kecil dunia. |
| `pack/core_licenses/` | `core_licenses_data.rpf` (~13.2 KiB) | Metadata lisensi konten. |
| `pack/story000_bvh4/` | `story000_bvh4.rpf` (~5.5 KiB) | Data BVH4 Ray Tracing kecil khusus Story. |

---

## 5. Direktori `data/ttdb/` (Texture / Tile Database)

Subfolder `C:\Games\Grand Theft Auto VI\game\data\ttdb\` menyimpan database streaming tekstur/material yang terbagi menjadi **11 kategori**:

- `graphics/` — Tekstur & LUT sistem render.
- `interiors/` — Aset interior bangunan.
- `lighting/` — Tekstur pencahayaan, light cookie, probe.
- `maps/` — Peta radar / minimap / pause map.
- `peds/` — Tekstur karakter & pejalan kaki.
- `props/` — Tekstur objek/prop lingkungan.
- `terrain/` — Tekstur permukaan tanah & deformasi.
- `ui/` — Elemen antarmuka (HUD, ikon, menu).
- `vehicles/` — Tekstur & livery kendaraan.
- `vfx/` — Tekstur partikel, asap, api, cuaca.
- `weapons/` — Tekstur senjata.

> **Catatan Mount Drive di `cekcokGG`:**
> Saat dijalankan, `apps/larp/src/run.rs` me-mount seluruh direktori game ini sebagai drive **`G:`** dan direktori data sementara per-TitleID (`%LOCALAPPDATA%\cekcokgg\data\7952987A\temp`) sebagai **`T:`**, sedangkan savegame & `settings.ini` disimpan di `%LOCALAPPDATA%\cekcokgg\data\7952987A\`.
