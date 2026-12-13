# 03 — Peta Memori Blok Pengaturan RAGE 9 (`0x6F8` Bytes)

RAGE 9 menyimpan seluruh konfigurasi grafis, advanced graphics, video, dan sebagian profil di dalam satu struktur flat berukuran **`0x6F8` bytes** yang diterima oleh fungsi `frame_settings_mgr_apply` (definisi lengkap ada di [crates/larp-game/src/settings.rs](file:///c:/CODE/cekcokGG/crates/larp-game/src/settings.rs)).

---

## 1. Pembagian Region Blok `0x6F8`

| Rentang Offset | Sub-Struktur RAGE 9 |
|---|---|
| `+0x010 .. +0x44F` | Profile settings |
| `+0x450 .. +0x45F` | System settings header |
| `+0x460 .. +0x4DF` | `graphics` (Gamma, FPS, Shadow, GI, Lighting, Hair, Reflection, Particle, SSS, TAA, Tessellation, Volumetrics, Water) |
| `+0x4E0 .. +0x627` | `advancedGraphics` (Async Compute, BVH, Damage, Decals, Grass/LOD/TexLOD scales, Motion Blur, RT Shadows, SSRO, Terrain, Trees, Vehicles, Volumetrics Raymarch, Water Sim/Refraction, VRS, Timecycle, Mip Bias) |
| `+0x628 .. +0x6F7` | `video` & secondary simulation (VSync / `sync_interval`, `physics_quality`) |

> **Konvensi `QUALITY` enum (`Kind::I32`):** `0 = low`, `1 = medium`, `2 = high`, `3 = ultra` (tabel enum internal `0x146D70D18` juga punya `4 = Custom`, `5 = Special` yang tidak diekspos).
> **Konvensi `When`:**
> - `Now`: langsung berlaku pada frame berikutnya saat `frame_settings_mgr_apply` dipanggil.
> - `Reset`: langsung berlaku di game, memicu re-alokasi resource renderer internal RAGE.

---

## 2. Tabel Lengkap Field Terdekode (Diurutkan Berdasarkan Offset)

### Region `graphics` (`+0x460 .. +0x4DF`)

| Offset | Key (`settings.ini`) | Tipe | Pilihan | When | Catatan Teknis |
|---|---|---|---|---|---|
| `+0x490` | `gamma` | `U32` | `0..30` (default `15` = 2.4) | `Now` | Rumus: `gamma * 0.0533 + 1.6`. |
| `+0x49C` | `desired_fps` | `U32` | `30, 40, 60` | `Now` | Disimpan di blok; belum ada reader aktif yang ditemukan. |
| `+0x4A0` | `directional_shadow_quality` | `I32` | `QUALITY` | `Reset` | Kualitas bayangan matahari (CSM). |
| `+0x4A8` | `global_illumination_quality` | `I32` | `QUALITY` | `Reset` | Kualitas RTGI ScreenProbes. **Penting:** jaga minimal `medium` di `Low` agar tidak shadow boiling. |
| `+0x4AC` | `graphics_quality_preset` | `F32` | `0, 1, 2, 3` | `Now` | Nomor preset internal; belum ada reader aktif. |
| `+0x4B0` | `hair_quality` | `I32` | `QUALITY` | `Reset` | Kualitas pass render rambut & budget strand. |
| `+0x4B4` | `lighting_quality` | `I32` | `QUALITY` | `Now` | Kualitas pencahayaan deferred/tiled. |
| `+0x4B8` | `local_shadow_quality` | `I32` | `QUALITY` | `Reset` | Kualitas bayangan lampu lokal. |
| `+0x4BC` | `mirror_quality` | `I32` | `QUALITY` | `Reset` | Kualitas refleksi cermin. |
| `+0x4C0` | `particle_quality` | `I32` | `QUALITY` | `Now` | Kualitas partikel VFX. |
| `+0x4C4` | `reflection_quality` | `I32` | `QUALITY` | `Reset` | Kualitas refleksi RT/SSR. |
| `+0x4C8` | `subsurface_scatter_quality` | `I32` | `QUALITY` | `Reset` | Subsurface scattering (kulit karakter, dll.). |
| `+0x4CC` | `taa` | `I32` | `0, 1, 2` | `Reset` | TAA bawaan game (`1` default). |
| `+0x4D0` | `tessellation` | `I32` | `QUALITY` | `Now` | Level tessellation global. |
| `+0x4D4` | `texture_quality` | `I32` | `QUALITY` | `Now` | Belum ada reader aktif (gunakan `texture_detail` layer hook). |
| `+0x4D8` | `volumetrics_quality` | `I32` | `QUALITY` | `Now` | Kualitas fog & light shafts volumetrik. |
| `+0x4DC` | `water_quality` | `I32` | `QUALITY` | `Now` | Kualitas permukaan air. |

### Region `advancedGraphics` (`+0x4E0 .. +0x627`)

| Offset | Key (`settings.ini`) | Tipe | Pilihan | When | Catatan Teknis |
|---|---|---|---|---|---|
| `+0x4F0` | `async_compute_enabled` | `Bool` | `off, on` | `Now` | Mengizinkan RAGE memakai antrean async compute. |
| `+0x4F4` | `alpha_transmission` | `I32` | `QUALITY` | `Now` | Transmisi cahaya pada daun/kain tipis. |
| `+0x4F8` | `bvh_quality` | `I32` | `QUALITY` | `Now` | **Kritis VRAM RT!** Native Xbox S = `low` (~145 MB RT VRAM). Menaikkan ke `medium` menambah +212 MB RT VRAM! |
| `+0x4FC` | `damage_models_enabled` | `Bool` | `off, on` | `Now` | Model kerusakan kendaraan & objek. |
| `+0x500` | `decal_quality` | `I32` | `QUALITY` | `Now` | Kualitas decal. |
| `+0x504` | `decoration_resolution_shift` | `I32` | `0..3` | `Reset` | Shift power-of-two resolusi tekstur dekorasi. |
| `+0x508` | `deepsurface_quality` | `I32` | `QUALITY` | `Reset` | Deformasi salju/lumpur/pasir. |
| `+0x50C` | `directional_screen_space_shadow_quality` | `F32` | `0..3` | `Now` | Screen-space shadow matahari. |
| `+0x514` | `fur_display_quality` | `I32` | `QUALITY` | `Now` | Kualitas bulu/fur. |
| `+0x518` | `grass_lod` | `F32` | `0.25..4` | `Now` | Skala jarak detail rumput. |
| `+0x51C` | `hair_gpu_memory_budget` | `I32` | `QUALITY` | `Now` | Budget memori GPU untuk rambut. |
| `+0x520` | `hair_simulation_quality` | `I32` | `QUALITY` | `Now` | Kualitas simulasi fisika rambut. |
| `+0x524` | `lod_scale` | `F32` | `0.25..4` | `Now` | Skala jarak detail objek (LOD). |
| `+0x528` | `tex_lod_scale_global` | `F32` | `0.25..4` | `Now` | Skala jarak LOD tekstur global. |
| `+0x52C` | `tex_lod_scale_mat_high` | `F32` | `0.0625..1` | `Now` | Skala jarak tekstur material high. |
| `+0x530` | `tex_lod_scale_mat_med` | `F32` | `0.125..2` | `Now` | Skala jarak tekstur material medium. |
| `+0x534` | `tex_lod_scale_mat_low` | `F32` | `0.25..4` | `Now` | Skala jarak tekstur material low. |
| `+0x538` | `tex_lod_scale_buildings` | `F32` | `0.25..4` | `Now` | Skala jarak tekstur bangunan. |
| `+0x53C` | `tex_lod_scale_objects` | `F32` | `0.25..4` | `Now` | Skala jarak tekstur objek. |
| `+0x540` | `tex_lod_scale_hd` | `F32` | `0.25..4` | `Now` | Skala jarak tekstur model HD. |
| `+0x544` | `tex_lod_scale_orphan_hd` | `F32` | `0.25..4` | `Now` | Skala jarak tekstur orphan HD. |
| `+0x548` | `tex_lod_scale_lod` | `F32` | `0.5..8` | `Now` | Skala jarak tekstur LOD jauh. |
| `+0x54C` | `tex_lod_scale_slod1` | `F32` | `1..16` | `Now` | Skala jarak SLOD level 1. |
| `+0x550` | `tex_lod_scale_slod2` | `F32` | `2..32` | `Now` | Skala jarak SLOD level 2. |
| `+0x554` | `tex_lod_scale_slod3` | `F32` | `4..64` | `Now` | Skala jarak SLOD level 3. |
| `+0x558` | `tex_lod_scale_slod4` | `F32` | `8..128` | `Now` | Skala jarak SLOD level 4. |
| `+0x55C` | `small_cull_threshold` | `F32` | `0, 0.5, 1, 2, 4` | `Now` | Ukuran minimum objek kecil sebelum di-cull (efektif memangkas CPU draw calls). |
| `+0x560` | `max_tex_upgrades_per_frame` | `I32` | `1..40` | `Now` | Batas upgrade mip tekstur per frame. |
| `+0x564` | `texture_streaming_quality` | `I32` | `QUALITY` | `Now` | Kualitas streaming tekstur. |
| `+0x568` | `lens_flares_screen_res_div_exponent` | `I32` | `0..4` | `Now` | Pembagi resolusi lens flare (`1 / 2^n`). |
| `+0x56C` | `motion_blur` | `Bool` | `off, on` | `Reset` | Motion blur bawaan game (mematikan ini terbukti menaikkan FPS signifikan). |
| `+0x570` | `motion_blur_limit` | `F32` | `4..32` (def `16`) | `Now` | Panjang maksimum motion blur. |
| `+0x574` | `motion_blur_scale` | `F32` | `0.25..2` (def `1`) | `Now` | Intensitas motion blur. |
| `+0x578` | `particle_lighting_quality` | `I32` | `QUALITY` | `Reset` | Kualitas pencahayaan partikel. |
| `+0x57C` | `ped_max_texture_quality` | `I32` | `QUALITY` | `Now` | Batas tekstur pejalan kaki. |
| `+0x580` | `ped_prop_max_texture_quality` | `I32` | `QUALITY` | `Now` | Batas tekstur prop pejalan kaki. |
| `+0x584` | `pom_quality` | `I32` | `QUALITY` | `Now` | Parallax Occlusion Mapping. |
| `+0x588` | `rt_directional_shadows` | `I32` | `QUALITY` | `Now` | **RT shadow matahari.** Native Xbox S = `low`. |
| `+0x58C` | `rt_local_shadows` | `I32` | `QUALITY` | `Now` | **RT shadow lampu lokal.** Native Xbox S = `low`. |
| `+0x590` | `rt_lod_light_shadows` | `Bool` | `off, on` | `Now` | RT shadow lampu jauh. |
| `+0x591` | `rt_dynamic_shadows` | `Bool` | `off, on` | `Now` | RT shadow objek bergerak. |
| `+0x594` | `scaling_mode` | `I32` | `0..10` (`1/1`..`29/30`) | `Reset` | Skala render internal bawaan title (diabaikan saat DLSS/FSR/XeSS aktif). |
| `+0x59C` | `shadow_alpha_shadow_quality` | `I32` | `QUALITY` | `Now` | Kualitas bayangan objek alpha/transparan (dedaunan). |
| `+0x5A0` | `shadow_alpha_tinted_shadows` | `Bool` | `off, on` | `Now` | Bayangan berwarna pada kaca/transparan. |
| `+0x5A4` | `shadow_grass_shadows` | `I32` | `QUALITY` | `Now` | Kualitas bayangan rumput. |
| `+0x5A8` | `shadow_long_shadows` | `Bool` | `off, on` | `Now` | Long shadows (matahari rendah). |
| `+0x5A9` | `shadow_particle_shadows` | `Bool` | `off, on` | `Now` | Bayangan partikel. |
| `+0x5AC` | `shadow_soft_shadows` | `I32` | `QUALITY` | `Reset` | Kualitas soft shadow. |
| `+0x5B0` | `sharpen_enabled` | `Bool` | `off, on` | `Now` | Pass sharpening bawaan title (matikan jika memakai RCAS/CAS upscaler). |
| `+0x5B4` | `sharpen_intensity` | `F32` | `0..2` | `Now` | Intensitas sharpening (belum ada reader aktif). |
| `+0x5B8` | `ssro_sample_count` | `I32` | `1, 2, 4, 8` | `Now` | **Penting:** Jaga minimal `4` di desktop! Menurunkan ke `1` atau `2` menyebabkan temporal shadow boiling & kontak shadow bergetar. |
| `+0x5BC` | `terrain_quality` | `I32` | `low, medium, high` | `Reset` | Kualitas geometri & shading terrain. |
| `+0x5C4` | `transfer_queues_enabled` | `Bool` | `off, on` | `Now` | Mengizinkan penggunaan copy/transfer queue. |
| `+0x5C8` | `tree_quality` | `I32` | `QUALITY` | `Now` | Kualitas pohon. |
| `+0x5CC` | `tree_tessellation_enabled` | `Bool` | `off, on` | `Now` | Tessellation batang/cabang pohon. |
| `+0x5D0` | `imposter_quality` | `I32` | `QUALITY` | `Now` | Kualitas imposter jarak jauh. |
| `+0x5D4` | `vehicle_lod_bias` | `F32` | `-1..1` | `Now` | Bias LOD kendaraan. |
| `+0x5D8` | `vehicle_max_texture_quality` | `I32` | `QUALITY` | `Now` | Batas tekstur kendaraan. |
| `+0x5DC` | `vehicle_hd_count` | `I32` | `0..8` | `Now` | Jumlah kendaraan HD serentak. |
| `+0x5E0` | `volumetrics_lighting_quality` | `I32` | `QUALITY` | `Reset` | Kualitas pencahayaan volumetrik. |
| `+0x5E4` | `volumetrics_raymarch_quality` | `I32` | `QUALITY` | `Reset` | Jumlah step raymarch fog & light shafts. |
| `+0x5E8` | `volumetrics_raymarch_resolution_unclamped` | `Bool` | `off, on` | `Reset` | Raymarch volumetrik resolusi penuh (tanpa clamp). |
| `+0x5EC` | `water_lighting_quality` | `I32` | `QUALITY` | `Reset` | Kualitas pencahayaan air. |
| `+0x5F0` | `water_reflection_res_x` | `I32` | `256..2048` | `Now` | Lebar render target refleksi air. |
| `+0x5F4` | `water_reflection_res_y` | `I32` | `128..1024` | `Now` | Tinggi render target refleksi air. |
| `+0x5F8` | `water_reflection_ssr` | `Bool` | `off, on` | `Now` | SSR pada permukaan air. |
| `+0x600` | `water_refraction_quality` | `I32` | `QUALITY` | `Reset` | Kualitas refraksi bawah air. |
| `+0x604` | `water_simulation_quality` | `I32` | `QUALITY` | `Reset` | Kualitas simulasi air. |
| `+0x608` | `water_surface_wave_sim_quality` | `I32` | `QUALITY` | `Now` | Simulasi gelombang permukaan air. |
| `+0x60C` | `water_tessellation_quality` | `I32` | `QUALITY` | `Now` | Tessellation air. |
| `+0x610` | `weapon_max_texture_quality` | `I32` | `QUALITY` | `Now` | Batas tekstur senjata. |
| `+0x614` | `world_height_shadow_quality` | `F32` | `0..3` | `Now` | Kualitas height-map shadow dunia. |
| `+0x618` | `map_msaa` | `Bool` | `off, on` | `Now` | MSAA pada minimap/pause map. |
| `+0x619` | `vrs_enabled` | `Bool` | `off, on` | `Now` | Variable Rate Shading native RAGE. |
| `+0x61C` | `timecycle_quality` | `I32` | `QUALITY` | `Now` | Kualitas efek time-of-day. |
| `+0x620` | `manual_mip_bias` | `F32` | `-2..1` | `Now` | Bias mip tekstur manual (`< 0` lebih tajam). |

### Region `video` & Simulation (`+0x628 .. +0x6F7`)

| Offset | Key (`settings.ini`) | Tipe | Pilihan | When | Catatan Teknis |
|---|---|---|---|---|---|
| `+0x664` | `sync_interval` | `U32` | `1..4` | `Reset` | `video.vSync`; hanya mengatur FPS jika frame-rate cap = 0. |
| `+0x6E8` | `physics_quality` | `I32` | `QUALITY` | `Now` | Kualitas pass simulasi fisika sekunder. |
