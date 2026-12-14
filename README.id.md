<div align="center">

![cekcokGG Banner](assets/banner.png)

# cekcokGG `v0.6.10`

<p>
  <a href="README.md"><img src="https://img.shields.io/badge/EN-334155?style=for-the-badge" alt="EN" /></a>
  <a href="README.id.md"><img src="https://img.shields.io/badge/ID-6366f1?style=for-the-badge" alt="ID" /></a>
</p>

**Compatibility layer Xbox Series untuk Windows x64** (fork dari **VODKA** / `larp`) yang berfokus pada frame rate mulus, penggunaan RAM/VRAM lebih hemat, dukungan NVIDIA RTX, AMD Radeon, handheld Intel Arc UMA, dukungan eksperimental Linux (Proton/Wine), serta lokalisasi bawaan **Bahasa Indonesia (`id-ID`)**.

[![Versi](https://img.shields.io/badge/versi-v0.6.10-6366f1?style=flat-square)](CHANGELOG.md)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64%20%7C%20Linux%20(Proton%2FWine)-0ea5e9?style=flat-square)](#spesifikasi-minimum)
[![GPU](https://img.shields.io/badge/GPU-NVIDIA%20%7C%20AMD%20Radeon%20%7C%20Intel%20Arc-10b981?style=flat-square)](#spesifikasi-minimum)
[![Lokalisasi](https://img.shields.io/badge/id--ID-650%2C331%20entri-f59e0b?style=flat-square)](CHANGELOG.md)
[![Lisensi](https://img.shields.io/badge/lisensi-lihat%20LICENSE-64748b?style=flat-square)](LICENSE)

---

### Navigasi

[**Mulai Cepat**](#mulai-cepat-untuk-pemain) &nbsp;·&nbsp;
[**Profil**](#profil-konsol) &nbsp;·&nbsp;
[**Spesifikasi**](#spesifikasi-minimum) &nbsp;·&nbsp;
[**Panduan Setup**](#panduan-instalasi-lengkap) &nbsp;·&nbsp;
[**Kontrol (F9/F10)**](#kontrol--overlay-f9--f10) &nbsp;·&nbsp;
[**Troubleshooting**](#pemecahan-masalah--faq) &nbsp;·&nbsp;
[**Build dari Source**](#build-dari-source-developer) &nbsp;·&nbsp;
[**Changelog**](CHANGELOG.md)

</div>

---

> [!IMPORTANT]
> **Tidak menyertakan file game.** Repositori ini dan arsip rilisnya tidak berisi binary game, aset, save data, cache, maupun DLL SDK berpemilik. Anda harus menyediakan salinan legal gim Xbox Series Anda sendiri (`game_scarlett_master.exe`).

> [!WARNING]
> **Proyek eksperimental.** `cekcokGG` adalah fork yang sedang aktif dikembangkan dari **VODKA** (`larp`). Selalu cadangkan (backup) save data Anda dan ekstrak `cekcokGG` ke **subfolder tersendiri** (misalnya `<folder_game>\cekcokGG\`), jangan dicampur langsung di root folder yang sama dengan `game_scarlett_master.exe`.

---

## Mulai Cepat (Untuk Pemain)

1. **Unduh & ekstrak** `cekcokgg-win64.zip` ke **subfolder di dalam folder game Anda** (misalnya `C:\Games\Grand Theft Auto VI\cekcokGG\`).
   - Menaruhnya di subfolder dalam direktori game membuat `cekcokgg-launcher.exe` otomatis mendeteksi `game_scarlett_master.exe`.
   - **Jangan** campur langsung file hasil ekstrak di folder yang sama persis dengan `game_scarlett_master.exe`.
   - Pastikan `cekcokgg.exe`, `cekcokgg-launcher.exe`, `shader-replace\`, dan `scripts\` tetap berada dalam satu folder.
2. **Buka `cekcokgg-launcher.exe`.**
   - Pilih folder game Anda yang berisi `game_scarlett_master.exe`.
   - Buka tab **Setup** (**PC Setup**) untuk memasang runtime yang dibutuhkan (D3D12 Agility SDK, SDL3, serta DLSS / FSR / XeSS) dan memperbaiki peringatan driver/pagefile.
3. **Pilih Profil & Bahasa, lalu klik Play.**
   - **Profil:** `Xbox S` *(bawaan, seimbang)*, `Low` *(FPS tertinggi untuk GPU kelas bawah)*, atau `Xbox X` *(kualitas tertinggi)*.
   - **Bahasa:** `English` atau `Bahasa Indonesia (Mod)` *(sudah tertanam langsung di `cekcokgg.exe` — berjalan offline tanpa perlu file JSON tambahan)*.
   - *(Disarankan sebelum main pertama kali)* Klik **Prepare Shaders** untuk mengurangi stutter saat bermain.

[↑ Atas](#cekcokgg-v0610)

---

## Yang Baru di v0.6.10

- **Preset GPU Sweet-Spot Default ON (`LARP_SWEET_SPOT`, opt-out via `LARP_SWEET_SPOT=0`):** Mengaktifkan *tuning* GPU *visual-safe* ala Digital Foundry secara bawaan di `Xbox S` / `Xbox X` — Tier-2 VelocityVRS (`VRS+` / `foveated`), *half-rate volumetric local-light compute* (`LARP_COMPUTE_THROTTLE=half`), *velocity-gated* `Smart` interleaved phases (`LARP_INTERLEAVED_PHASES=smart`), *scoped D3D12 barriers* (`VODKA_SCOPED_BARRIERS=1`), ReBAR `upload-only` untuk GPU VRAM ≥ 10 GB (`LARP_GPU_UPLOAD=upload-only`), serta 11 *micro-cuts* RAGE 9 tanpa menyentuh RTGI, `ssro_sample_count = 4`, `draw_scale = 100%`, crowd/traffic, maupun resolusi tekstur penuh.
- **Porting VODKA v0.7.2–v0.7.3 Promoted Bindings & Hot Path Zero-Alloc:** Memporting Promoted Bindings, `CardConstPool`, cache VSH5, hotfix sun-tile RTX 40, `fast-bcpack`, detile pool, thin scheduling, `mips` `RwLock`, serta menghilangkan alokasi heap per-panggilan di `thin::barrier_groups` / `submitted`, `draw::Root::Constants`, `barriers::bracket`, dan `host::object_send`.
- **Mode Recovery Opt-In yang Diperkuat & Upgrade Telemetri F9:** Menambahkan `LARP_RAM_TRIM=targeted` (eviksi cache driver/shader dingin tanpa *page-fault storm* RAM aktif), guard near-field/disocclusion di `half_rate_rt.hlsli`, *anti-cascade transition settling* di `drs.rs`, `LARP_DYNAMIC_CULL` dengan cooldown 10s & clamp `0..=4`, indikator `Bound` (`GPU-bound` / `CPU-bound`) di F9 Full HUD, serta memperbaiki bug F9 `Main thread 0%` (offset `UniqueProcessId` `0x50`).

<details>
<summary>Sorotan Versi Sebelumnya (v0.6.9)</summary>

- **Kompilasi Pipeline Lebih Cepat & Sharded Packfiles:** Menambahkan 16 packfile blob pipeline append-only (`pack-00.bin`..`pack-0f.bin`), pre-translasi shader unik 2-fase paralel di seluruh core CPU, penjadwalan compute Longest-Processing-Time (LPT), serta fast-path `RwLock`/lock-free pada warm manifest.
- **Optimasi Menyeluruh CPU, GPU & RAM/VRAM:** Menghapus dead copy root-arg graphics, sharding `SETTERS` 64-arah dengan probe SwissTable SSE2, pemangkasan idle upload/DirectStorage/scratch, parking thread XMA/rumble saat idle, batching `VirtualProtect` per halaman 4 KiB di PE loader, jeda timer/DOM/IPC WebView2 saat minimized, serta optimasi DXIL `RayQuery` & `trace_shadow_rays.hlsli`.

</details>

<details>
<summary>Sorotan Versi Sebelumnya (v0.6.8)</summary>

- **Single-Instance Guard & Reset Tampilan Home Saat Exit:** Menambahkan single-instance mutex Windows di `cekcokgg-launcher.exe` (mencegah munculnya 2 jendela launcher saat game keluar) serta otomatis mengembalikan tampilan Home & tombol seperti sebelum Play saat game exit normal.
- **Penyempurnaan Core GPU, HLE & Lokalisasi:** Polesan tambahan pada barrier D3D12, `cardmem`, `descriptor/host`, `draw`, `drs`, `mip_bias`, `residency`, `sharpen`, pengaturan HLE, hook, dan lokalisasi.

</details>

<details>
<summary>Sorotan Versi Sebelumnya (v0.6.7)</summary>

- **Motion Blur Default Off:** `motion_blur` otomatis `off` di semua profil (`Low`, `Xbox S`, dan `Xbox X`) untuk visual lebih bersih dan FPS lebih baik saat kamera bergerak.
- **Audit Performa Core GPU, DXIL & Engine:** Penambahan subsistem `async_residency`, `detile_gpu`, `perf_flags`, dan `refill`, penyempurnaan barrier/queue/cardmem/rt/shader-cache D3D12, pembaruan pass optimizer DXIL & shader pengganti, serta polesan HLE, ultrawide, dan launcher.
- **Hook Lokalisasi ke-5 & Dokumentasi:** Penambahan hook `LookupTextToAtString`, pencegahan revert `SAPA`/`EJEK`, penambahan [`README.id.md`](README.id.md), panduan ekstrak ke subfolder game, dan dokumentasi workflow GitHub Actions.

</details>

<details>
<summary>Sorotan Versi Sebelumnya (v0.6.5)</summary>

- **Lokalisasi Bahasa Indonesia (`id-ID`) Offline Bawaan (`650.331` entri):** Tertanam langsung di `cekcokgg.exe` dengan 5 runtime hook yang mencakup UI, Scaleform, Help Tips, prompt 3D, dialog, dan subtitle cutscene.
- **Performa & Kompatibilitas:** Perbaikan toggle **Async Compute Queue** di Launcher (`LARP_ASYNC_COMPUTE=0|1`), urutan startup `--console handheld` / `--console pascal-4gb`, sanitasi Enhanced Barrier compute, race `submitahead`, dan aktivasi native RAGE VRS di Intel Arc.
- **v0.6.3–v0.6.4:** Menonaktifkan `LARP_RT_BEHIND_CULL` secara default (mengatasi kedipan bercak GI/bayangan interior), precompile shader Phone/Gallery/Snapmatic saat startup, dan pintasan gamepad F9/F10.

</details>

<details>
<summary>Sorotan Versi Awal (v0.6.0–v0.6.2)</summary>

- **Dukungan AMD Radeon & Linux Eksperimental (Porting dari VODKA v0.7.0–v0.7.1):** Kebijakan shader/pipeline AMD Radeon (`LARP_PLAIN_INTS`, `LARP_COHERENT_VIEWS`, `LARP_BVH_FENCES`, `LARP_HEAP_FIRST_LANE`, `LARP_NO_LIVE_QUADS`, `LARP_KILLS_GO_ON`, `LARP_AMD_FAST_FP`, `LARP_CLASSIFIER_UINT`, `LARP_HEAP_NONUNIFORM`, skip prepass kaca mobil RDNA 2 / RX 9000, guard compiler SEH `amdxc64.dll`, fallback Wave64→Wave32), launcher Linux Python/Tk, wrapper Proton/Wine di [`linux/`](linux/README.md), dan `--prepare-mode` (`full` / `balanced` / `fast`).
- **Fondasi Inti (`v0.6.0–v0.6.1`):** Profil konsol 3 tingkat (`Low` / `Xbox S` / `Xbox X`), pengurangan pipeline warm startup (`106k → 8k`), desain ulang Launcher Home & overlay F9/F10, serta dokumentasi internal GTA VI di [`docs/game/`](docs/game/README.md).

</details>

Lihat [`CHANGELOG.md`](CHANGELOG.md) untuk riwayat versi lengkap. &nbsp;|&nbsp; [↑ Atas](#cekcokgg-v0610)

---

## Profil Konsol

Pilih salah satu dari 3 tingkatan terpadu melalui **Launcher**, **F9/F10**, `settings.ini` (`performance_profile`), `LARP_PROFILE`, atau `--console <profile>`:

| Profil | Flag CLI | Upscale Bawaan | Cocok Untuk |
| --- | --- | --- | --- |
| **Low** | `--console low` | Performance (50%) | GPU entry-level / 6 GB & FPS maksimal (`85%` draw scale, `50%` keramaian/lalu lintas, `low` BVH/RT shadow/volumetrics/air/rambut/tessellation, `0.65×` imposter) |
| **Xbox S** *(Bawaan)* | `--console xbox-s` | Balanced (58%) | PC harian — 100% visual asli Xbox Series S dengan optimasi engine/VRAM/RT PC |
| **Xbox X** | `--console xbox-x` | Quality (67%) | GPU kelas atas (VRAM 12 GB+) — 100% visual asli Xbox Series X dengan optimasi engine/VRAM/RT PC |

Mode CLI khusus **`--console handheld`** (Intel Arc / handheld UMA) dan **`--console pascal-4gb`** (fallback 4 GB / GPU lama non-DXR) juga didukung. Pengaturan apa pun yang Anda ubah secara manual di **F10** atau `settings.ini` akan selalu menimpa nilai bawaan profil.

> [!NOTE]
> Jebakan visual/FPS yang sudah diketahui (`LARP_RAM_TRIM`, `LARP_RTGI_ONLY`, Foveated `VRS+` di desktop, dll.) didokumentasikan di [`docs/THINGS_THAT_DONT_WORK.md`](docs/THINGS_THAT_DONT_WORK.md).

[↑ Atas](#cekcokgg-v0610)

---

## Spesifikasi Minimum

- **OS:** Windows 10 atau 11 (64-bit) *(atau Linux x86-64 eksperimental via Proton / Wine + vkd3d-proton — lihat [`linux/README.md`](linux/README.md))*.
- **CPU:** x86-64-v3 (dukungan AVX2 — mayoritas CPU Intel Haswell / AMD Ryzen atau lebih baru).
- **GPU:** Direct3D 12 dengan Shader Model 6.6 & Resource Binding Tier 3:
  - **NVIDIA GeForce RTX 20 / 30 / 40 / 50** — DLSS SR/RR/FG, Reflex, hardware RTGI.
  - **AMD Radeon RX 6000 / 7000 / 9000 & APU Ryzen Z1/Z2** — AMD FSR 3.1/4, FSR Frame Gen, proteksi shader/compiler Radeon.
  - **Intel Arc / Handheld UMA Core Ultra** — Intel XeSS + native RAGE VRS.
  - **GPU 4 GB / Lama** — fallback VRAM rendah / non-DXR otomatis (`--console pascal-4gb`).
- **Runtime:** Direct3D 12 Agility SDK `1.620.2`, SDL3, dan DLL upscaler GPU Anda — diunduh otomatis sebelum bermain oleh `cekcokgg-launcher.exe`, `cekcokgg.exe`, atau `scripts\get-runtimes.ps1`.
- **Memori:** Disarankan 16 GB RAM (Windows pagefile aktif — tab **Setup** di Launcher akan memeriksanya untuk Anda).

[↑ Atas](#cekcokgg-v0610)

---

## Panduan Instalasi Lengkap

### Opsi A — Launcher GUI (`cekcokgg-launcher.exe`, Disarankan)

1. *(Opsional)* Verifikasi hash unduhan Anda melalui PowerShell:
   ```powershell
   Get-FileHash -Algorithm SHA256 .\cekcokgg-win64.zip
   ```
   Cocokkan hasilnya dengan `SHA256SUMS.txt`.
2. Ekstrak `cekcokgg-win64.zip` ke subfolder tersendiri di dalam direktori game Anda (mis. `C:\Games\Grand Theft Auto VI\cekcokGG\`) agar launcher otomatis mendeteksi `game_scarlett_master.exe` tanpa mencampur file di root folder game.
3. Jalankan **`cekcokgg-launcher.exe`**.
4. Arahkan ke folder game Anda yang berisi **`game_scarlett_master.exe`** (mis. `C:\Games\Grand Theft Auto VI\game`).
5. Buka tab **Setup** (**PC Setup**) dan terapkan perbaikan yang disarankan (Windows pagefile, versi driver, DLL runtime).
6. Pilih **Profile** (`Low`, `Xbox S`, atau `Xbox X`) serta **Game Language** (`English` atau `Bahasa Indonesia (Mod)`).
7. Klik **Prepare Shaders** sebelum sesi bermain pertama untuk mengurangi stutter awal.
8. Klik **Play**.

### Opsi B — Command Line (`cekcokgg.exe`)

```powershell
# 1. (Opsional) Unduh DLL runtime secara manual (jika tidak, otomatis berjalan sebelum launch)
.\scripts\get-runtimes.ps1 -Components D3D12,DLSS,Streamline,MFG,XeSS,FSR,SDL3

# 2. (Opsional) Pre-compile shader secara offline
.\cekcokgg.exe prepare-shaders "C:\Games\Grand Theft Auto VI\game" --pipelines

# 3. Jalankan game
.\cekcokgg.exe run "C:\Games\Grand Theft Auto VI\game\game_scarlett_master.exe" --execute --console xbox-s
```

- **Profil:** `--console low`, `--console xbox-s` *(bawaan)*, `--console xbox-x`, `--console handheld`, `--console pascal-4gb`.
- **Bahasa Indonesia lewat CLI:** atur `$env:LARP_GAME_LANGUAGE = "id-ID"` sebelum menjalankan `cekcokgg.exe`.
- **Cek folder aktif:** `.\cekcokgg.exe config`.

### Opsi C — Linux (Eksperimental)

Linux x86-64 berjalan secara eksperimental via **Proton (umu-launcher)** atau **Wine + vkd3d-proton** dengan launcher desktop Python/Tk (`linux/launcher.py`) serta skrip CLI (`linux/setup.sh`, `linux/run.sh`). Lihat [`linux/README.md`](linux/README.md).

### Pengaturan In-Game, Save Data & Mod

- **Kontrol In-Game yang Disarankan:** Atur **Pause → Settings → Controls** ke **`Classic`** agar `Shift` = Sprint, `Ctrl` = Jongkok, `Space` = Lompat/Rem Tangan, `R` = Reload, `Q` = Berlindung, dan ikon tombol PC langsung sesuai.
- **Save Data & Pengaturan:** `%LOCALAPPDATA%\cekcokgg\data`
- **Cache Shader & Pipeline:** `%LOCALAPPDATA%\cekcokgg\cache` *(aman dihapus saat troubleshooting)*
- **Impor Save LarpCity:** Tersedia di tab **Setup** pada Launcher.
- **Mod:** Letakkan mod `.dll` / `.asi` tepercaya di dalam folder `mods\` di samping `cekcokgg.exe` (atau atur `LARP_MODS_DIR`; nonaktifkan semua mod dengan `LARP_NO_MODS=1`).

[↑ Atas](#cekcokgg-v0610)

---

## Kontrol & Overlay (F9 / F10)

Mendukung raw mouse aiming 1:1 native, kontrol mengemudi/perahu/pesawat yang kontekstual, aksi native RAGE (`H` lampu depan, `G` lempar cepat/ledakkan, `X` ganti bahu, `Ctrl` dive, `RMB` bidik saat menyetir tanpa mengerem, scroll-wheel ganti senjata), serta pergantian otomatis ikon tombol PC / PlayStation / Xbox.

| Tombol | Fungsi |
| --- | --- |
| **`F9`** | Ganti mode HUD performa: **Off → Simple** (FPS, FG, frametime, 1% low) **→ Full** (grafik, GPU/CPU, RAM/VRAM, pipeline) **→ Off** |
| **`F10`** | Buka menu pengaturan in-game **cekcokGG v0.6.9** & editor **Controls** langsung (resolusi, profil, upscaler, HDR, post-FX, keybind) |
| **`F5`** | Paksa toggle konteks kontrol Berjalan Kaki (On-Foot) |
| **`F6`** | Kunci / buka kunci kursor |
| **`F7`** | Toggle Kamera Orang Pertama (First-Person View) |
| **`F8`** | Ganti mode auto-center kamera kendaraan (`auto` / `off` / `on`) |
| **`[` / `]`** | Ubah `AimSensitivity` secara langsung |
| **`Alt+Enter`** | Toggle Borderless Fullscreen / Windowed |

[↑ Atas](#cekcokgg-v0610)

---

## Pemecahan Masalah & FAQ

<details>
<summary>Windows SmartScreen / antivirus memperingatkan tentang <code>cekcokgg.exe</code> atau <code>cekcokgg-launcher.exe</code></summary>

Binary rilis komunitas belum ditandatangani (unsigned), sehingga Windows SmartScreen mungkin menampilkan *"Windows protected your PC"*. Verifikasi hash SHA-256 terhadap `SHA256SUMS.txt`, lalu klik **More info → Run anyway** (atau tambahkan pengecualian/exclusion untuk folder `cekcokGG` Anda).

</details>

<details>
<summary>Launcher terbuka kosong atau gagal dijalankan (WebView2 tidak terpasang)</summary>

`cekcokgg-launcher.exe` menggunakan **Microsoft Edge WebView2 Runtime**. Pasang dari halaman resmi Microsoft WebView2, atau jalankan `cekcokgg.exe` langsung lewat CLI.

</details>

<details>
<summary>Game crash saat memuat shader atau kehabisan memori (Out of Memory)</summary>

1. Buka tab **Setup** di Launcher dan perbesar **Windows pagefile** Anda (system-managed atau ≥ 16–32 GB di SSD).
2. Beralih ke profil **`Low`** atau tutup aplikasi latar belakang yang berat (browser, overlay).
3. Jalankan **Prepare Shaders** sekali sebelum bermain.

</details>

<details>
<summary>Driver AMD reset / TDR atau kompilasi shader Intel Arc macet</summary>

- **AMD Radeon:** Matikan **Async Compute Queue** di Launcher (`LARP_ASYNC_COMPUTE=0`) jika pembaruan driver mengalami ketidakstabilan, dan pastikan Anda memakai driver Adrenalin terbaru.
- **Intel Arc:** `cekcokGG` secara otomatis mengaktifkan batas tunggu 15 detik per pipeline (`LARP_PIPELINE_WAIT_TIMEOUT_SECS=15`) untuk mencegah deadlock kompilasi `igc-default64.dll`.

</details>

<details>
<summary>Apakah saya perlu file tambahan <code>lang\id-ID\*.json</code> untuk Bahasa Indonesia?</summary>

Tidak. Mulai `v0.6.4`, terjemahan Bahasa Indonesia (`id-ID`) lengkap sebanyak 650.331 entri sudah tertanam langsung di dalam `cekcokgg.exe` dan bekerja 100% offline.

</details>

<details>
<summary>Di mana lokasi log saat ingin melaporkan bug?</summary>

Periksa `%LOCALAPPDATA%\cekcokgg\data\<TITLE_ID>\crashes.log` serta laci **Console** di layar Home Launcher.

</details>

[↑ Atas](#cekcokgg-v0610)

---

## Build dari Source (Developer)

<details>
<summary>Prasyarat, pemaketan rilis & deploy lokal</summary>

### Prasyarat

- **Rust** via `rustup` (versi toolchain ditentukan di [`rust-toolchain.toml`](rust-toolchain.toml))
- **Visual Studio Build Tools** dengan workload **Desktop development with C++** (x64) dan **Windows SDK**
- **DirectX Shader Compiler (`dxc.exe`, x64)** — terdeteksi otomatis dari `$env:DXC`, Windows Kits, `C:\VulkanSDK`, atau `PATH`
- **Node.js** dan **pnpm** (atau `corepack`) untuk `cekcokgg-launcher.exe`

### Build & Pemaketan Rilis Satu Perintah

```powershell
.\scripts\build-release.ps1
```

Menghasilkan:
- `dist\cekcokgg-win64\` (folder portabel siap pakai)
- `dist\cekcokgg-win64.zip` (arsip rilis portabel)
- `dist\SHA256SUMS.txt` (checksum SHA-256)

Flag berguna:
- `-AllowDirty` — bangun arsip uji lokal meski ada perubahan yang belum di-commit.
- `-NativeCpu` — kompilasi dengan `-C target-cpu=native` untuk kecepatan maksimal di CPU Anda sendiri *(tidak portabel)*.
- `-Lto thin -CodegenUnits 16` — kompilasi uji lokal jauh lebih cepat dibanding Fat LTO bawaan.
- `-PgoGenerate` / `-PgoUse <path>` — build Profile-Guided Optimization dua tahap.
- `-TargetDir <path>` — letakkan artefak build Cargo di drive/folder lain.
- `-SkipBuild` — kemas ulang binary yang sudah dibangun dari commit yang sama.

### Skrip Deploy Lokal

```powershell
# Deploy ke slot runner Americas Launcher
.\scripts\deploy-americas.ps1 -Build

# Deploy CLI + Launcher sekaligus ke target portabel/shortcut lokal
.\scripts\deploy.ps1 -Launcher
# atau tentukan folder portabel kustom:
.\scripts\deploy.ps1 -Launcher -PortableDir "C:\Games\cekcokGG"
```

Untuk cross-build CLI Windows di Linux, lihat [`linux/README.md`](linux/README.md) (`bash linux/build.sh`).

### GitHub Actions (CI & Rilis Otomatis)

- **Rilis Windows (`.github/workflows/release.yml`):** Berjalan di `windows-2025` (otomatis jalan saat push tag `v*` atau manual lewat **Actions → Release → Run workflow** dengan input `tag` opsional). Mengompilasi `cekcokgg.exe` + `cekcokgg-launcher.exe`, mengemas `cekcokgg-win64.zip` + `SHA256SUMS.txt`, lalu mempublikasikan GitHub Release.
- **Cek Linux (`.github/workflows/linux.yml`):** Berjalan di `ubuntu-24.04` pada pull request yang menyentuh `linux/` atau file build inti (serta lewat `workflow_dispatch`) untuk menjalankan `shellcheck`, `linux/tests/launcher.sh`, dan pengujian paket Python/Tk.

</details>

[↑ Atas](#cekcokgg-v0610)

---

## Kontrol Environment Lanjutan

<details>
<summary>Buka referensi variabel environment (profil, RT/VRS, VRAM, AMD Radeon, overlay)</summary>

| Variabel | Nilai | Fungsi |
| --- | --- | --- |
| `LARP_PROFILE` | `low` / `xbox-s` / `xbox-x` | Pilih profil konsol tanpa mengedit `settings.ini` |
| `LARP_GAME_LANGUAGE` | `en-US` / `id-ID` | Aktifkan lokalisasi Bahasa Indonesia bawaan lewat CLI |
| `LARP_ASYNC_COMPUTE` | `1` / `0` | Paksa dual-queue async compute ON atau OFF |
| `LARP_DRS` | kosong / `<fps>` / `off` | Closed-loop HyperDRS (opt-in di desktop) |
| `LARP_VRS` | `auto` / `foveated-aggressive` / `foveated` / `on` / `off` | Auto: native content-aware RAGE VRS (termasuk Intel Arc) |
| `LARP_RT_LITE` / `LARP_CHRONO_RT` | `1` / `0` | Opt-in Hybrid RT Lite & ChronoRT |
| `LARP_NO_RT_LIGHTWEIGHT` | `1` / `0` | Mode Zero-RT Lightweight (24 shader zero-ray + skip BVH) |
| `LARP_INTERLEAVED_PHASES` | `off` / `smart` / `safe` / `all` / `super-low` | Irama RenderPhase off-screen |
| `LARP_IMPOSTER_SCALE` | `0.35`–`2.0` | Skala jarak perpindahan imposter pohon |
| `LARP_BVH_MICRO_FILTER` | `0`–`256` | Minimum segitiga untuk geometri RT BVH non-opaque |
| `LARP_2M_VIEWS` | `1` / `0` | Opt-in 2M descriptor heap (bawaan dibatasi 1M demi kompatibilitas shader) |
| `LARP_ENABLE_NATIVE_GFX` | `1` / `0` | Penggantian shader grafis DXIL native |
| `LARP_HOT_PIPELINES` | `1` / `0` | Precompile startup Smart Hot-Set (bawaan `1` di `Low`) |
| `LARP_AUDIO_LITE` | `1` / `0` | Bypass DSP konvolusi akustik & batasan worker audio |
| `LARP_RESIDENCY_PRIORITY` | `1` / `0` | DX12 `SetResidencyPriority` & penghematan residency pool D3D12MA |
| `LARP_RAM_TRIM` | `1` / `0` | Pemangkasan working-set proses latar & scratch DirectStorage |
| `LARP_ROOT_ARG_SKIP` | `1` / `0` | Eliminasi `SetGraphicsRoot*` redundan (opt-in; bawaan OFF) |
| `LARP_PIPELINE_WAIT_TIMEOUT_SECS` | `15` (Intel) / `0` (off) | Batas waktu tunggu per pipeline untuk mencegah deadlock kompilasi Intel |
| `LARP_WAIT_PIPELINES` | `1` / `0` | Paksa tunggu vs fallback pipeline non-blocking |
| `LARP_KILLS_GO_ON` / `LARP_AMD_FAST_FP` / `LARP_AMD_GLASS_PREPASS` | `all`/`rdna-exclusions`/`0` · `0`/`1` | Kebijakan shader kill, fast-FP, dan override glass prepass AMD Radeon |
| `LARP_COMPILER_GUARD` / `LARP_COPY_SLAB` | `1` / `0` | Guard compiler SEH `amdxc64.dll` AMD / penempatan owned-copy slab |
| `LARP_NO_AUTO_RUNTIMES` | `1` / `0` | Matikan unduhan otomatis DLL runtime sebelum launch |
| `LARP_NO_MODS` / `LARP_MODS_DIR` | `1` / `<path>` | Nonaktifkan atau pindahkan folder mod `.dll` / `.asi` |
| `LARP_PERF_OVERLAY` | `0` / `mini` / `1` | Status awal overlay F9 |
| `LARP_OVERLAY_THEME` | `cekcok` / `vice` / `ember` / `obsidian` / `paper` / `zinc` / `chalk` / `ink` | Override palet tema overlay F9/F10 |

</details>

[↑ Atas](#cekcokgg-v0610)

---

## Arsitektur Workspace

<details>
<summary>Buka daftar crate workspace & diagram arsitektur</summary>

```mermaid
flowchart LR
    L["launcher (Tauri)"] -->|"--console tier"| A["apps/larp (cekcokgg.exe)"]
    A -->|"profile flags"| C["larp-gpu console"]
    A --> H["hooks: RenderPhase, Tunables, Imposter, BVH, Localize"]
    A --> S["larp-hle settings: 3-tier defaults"]
    S --> G["RAGE 9 settings block"]
    C --> V["VRS / HyperDRS / RT TLAS / native DXIL"]
```

- `apps/larp/` — Entrypoint CLI/runtime (`cekcokgg.exe`): resolusi profil, retail hook, cuaca/waktu, pengunduh runtime otomatis.
- `crates/larp-gpu/` — Lapisan translasi D3D12: pipeline & cache, VRS, HyperDRS, RT/TLAS, budgeting VRAM DXGI, queue sadar-vendor, DLSS/FSR/XeSS, guard compiler SEH AMD, shader replacement, overlay F9/F10.
- `crates/larp-hle/` — Xbox Series HLE: kernel, DirectStorage, audio, GameInput, engine pengaturan 3-tier & menu F10.
- `crates/larp-game/` — Tabel khusus judul: offset hook, lokalisasi `id-ID` bawaan (`localize.rs`), katalog pengaturan.
- `crates/larp-shader/` — Translasi shader Xbox ke DXIL, workaround AMD Radeon, & pengoptimal bitcode.
- `crates/larp-core/` — Konfigurasi bersama, logging, kebijakan.
- `launcher/` — Launcher GUI Tauri 2 + TypeScript + Vite (`cekcokgg-launcher.exe`).
- `linux/` — Launcher Python/Tk Linux eksperimental & wrapper Proton/Wine.
- `shaders/replace/` — Shader pengganti HLSL yang dikompilasi menjadi `shader-replace\*.dxil`.
- `docs/` — Panduan & audit: [`THINGS_THAT_DONT_WORK.md`](docs/THINGS_THAT_DONT_WORK.md), [`SERIES_S_CALLERS_AUDIT.md`](docs/SERIES_S_CALLERS_AUDIT.md), [`PC_OPTIMIZED_ROADMAP.md`](docs/PC_OPTIMIZED_ROADMAP.md), [`docs/game/`](docs/game/README.md).
- `scripts/` — Pemaketan rilis (`build-release.ps1`), deploy lokal (`deploy.ps1`, `deploy-americas.ps1`), pengunduh runtime (`get-runtimes.ps1`).

</details>

[↑ Atas](#cekcokgg-v0610)

---

## Lisensi & Kredit Upstream

- Fork dari **VODKA** (oleh **skuza**) dan upstream **`larp`**.
- Dilisensikan di bawah ketentuan dalam [`LICENSE`](LICENSE).
