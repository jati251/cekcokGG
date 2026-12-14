# Grand Theft Auto VI (Scarlett 1.0.2.1) — Reverse-Engineering & Engine Reference

Dokumentasi lengkap hasil inspeksi folder game (`C:\Games\Grand Theft Auto VI\game`) dan arsitektur internal **RAGE 9 / Xbox Series (Scarlett)** yang digunakan oleh `cekcokGG` untuk menerjemahkan, meng-hook, dan mengoptimalkan GTA VI di Windows x64 PC.

## Quick Identity & Fingerprint

| Field | Value |
|---|---|
| **Title** | Grand Theft Auto VI (Rockstar Games) |
| **Title ID** | `7952987A` (`MSAAppId: 000000004060F900`, `StoreId: 9NL3WWNZLZZN`) |
| **Package Version** | `1.0.2.1` (`RockstarGamesInc.28872443D20A7`) |
| **Main Executable** | `game_scarlett_master.exe` (120,181,760 bytes / ~114.6 MiB, PE64 x86-64 Scarlett) |
| **BLAKE3 (`game_scarlett_master.exe`)** | `b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93` |
| **Target Device Family** | Xbox Series X\|S (`Scarlett`), `SMTEnabled=true` |
| **Title Memory Config** | `XboxLockhartTitleMemory=Advanced` (Series S `0x60`: 7,776 MiB), `XboxAnacondaTitleMemory=Advanced` (Series X `0x64`: 10 GiB GPU + 3.5 GiB std) |
| **Persistent Local Storage** | `2048 MB` (`T:` temp, `G:` package mount) |

---

## Indeks Dokumentasi

1. **[01_GAME_FOLDER_AND_PACKS.md](./01_GAME_FOLDER_AND_PACKS.md)**
   Struktur lengkap folder `C:\Games\Grand Theft Auto VI\game`: executable, DLL bawaan Xbox/GDK, `MicrosoftGame.Config`, arsip RPF8 utama (~129 GB), subfolder `pack/` (story, BVH4, restofworld, minigame), dan kategori `data/ttdb/`.
2. **[02_BINARY_AND_HOOKS.md](./02_BINARY_AND_HOOKS.md)**
   Arsitektur `game_scarlett_master.exe`, mekanisme deteksi konsol (`0x60` Series S vs `0x64` Series X), dan katalog lengkap 28+ subsistem hook & code patch (`crates/larp-game`).
3. **[03_RAGE9_SETTINGS_BLOCK.md](./03_RAGE9_SETTINGS_BLOCK.md)**
   Peta memori lengkap blok pengaturan RAGE 9 (`0x6F8` bytes di `frame_settings_mgr_apply`): setiap offset dari `+0x490` hingga `+0x6E8`, tipe data, pilihan nilai, sifat live vs reset, serta peringatan nilai yang merusak visual.
4. **[04_SHADERS_RT_AND_DXIL.md](./04_SHADERS_RT_AND_DXIL.md)**
   `shaders.rpf`, pipeline translasi RDNA2 → DXIL, katalog hash shader Ray Tracing (`RTShadowTrace32*`, `ScreenProbes`, `RaytraceVBuffer`, `CollisionRaytraced`), shader native Zero-GS NVIDIA `#2811`, `XboxBvhBuilder.dll` → host DXR 1.1, serta hazard driver NVIDIA.
5. **[05_PROFILES_AND_OPTIMIZATION_GUIDE.md](./05_PROFILES_AND_OPTIMIZATION_GUIDE.md)**
   Arsitektur 3 profile `cekcokGG` (`Low`, `Xbox S`, `Xbox X`), daftar optimasi core PC yang aktif di semua profile, cheat sheet environment variable `LARP_*`, dan guardrail eksperimen.

---

## Dokumen Terkait Lainnya di `docs/`

- **[../THINGS_THAT_DONT_WORK.md](../THINGS_THAT_DONT_WORK.md)** — Daftar eksperimen yang terbukti gagal / crash / merusak visual (wajib dibaca sebelum mencoba optimasi shader atau RT baru).
- **[../SERIES_S_CALLERS_AUDIT.md](../SERIES_S_CALLERS_AUDIT.md)** — Audit caller mode Series S (`0x60`) di dalam binary game.
- **[../PC_OPTIMIZED_ROADMAP.md](../PC_OPTIMIZED_ROADMAP.md)** — Sejarah riset dan roadmap optimasi PC.
- **[../PASCAL_1050TI_ARCHITECTURE.md](../PASCAL_1050TI_ARCHITECTURE.md)** — Arsitektur fallback hardware untuk GPU non-DXR / 4 GB VRAM.

---

## Cara Setup yang Benar (How to Setup Properly)

Untuk panduan instalasi lengkap, lihat **[README.md (How to Setup Properly)](../../README.md#how-to-setup-properly)**:
1. Ekstrak `cekcokgg-win64.zip` ke folder terpisah **di luar** folder game (jangan menimpa file asli game).
2. Buka `cekcokgg-launcher.exe`, arahkan ke folder game (`game_scarlett_master.exe`), lalu jalankan **PC Setup** & unduh **Runtimes** (`D3D12` Agility SDK `1.620.2`, `SDL3`, serta `DLSS`/`FSR`/`XeSS`).
3. Pilih **Language** (`English` atau `Bahasa Indonesia (Mod)` dari `lang/id-ID/` — **catatan: pilihan bahasa hanya berfungsi jika dijalankan melalui `cekcokgg-launcher.exe`**) dan **Console Profile** (`Low`, `Xbox S` [Default], atau `Xbox X`), lalu klik **Prepare Shaders** sebelum **Play**.
4. Di dalam game, atur **Pause → Settings → Controls** ke **`Classic`**, dan gunakan **`F9`** / **`F10`** untuk HUD performa & pengaturan cekcokGG.
