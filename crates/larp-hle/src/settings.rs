//! The layer's settings for the title (`larp_game::settings`): the
//! settings file beside the saves, the values it gives put into the
//! title's settings blocks at the title's own points, and the menu over
//! the game that changes them (F10, [`input`]).
//!
//! How a value reaches the title: at the entry of every
//! `frame_settings_mgr_apply` ([`applying`]), the block the title is about
//! to make current gets every value of ours, so the boot apply has them
//! before anything reads them. What this run puts in is fixed at the start
//! for an option that takes effect at the next start. An option that takes
//! effect while the title runs is changed the way the title's menu pages
//! change a setting: at the entry of the condition of the settings
//! manager's update ([`asking`]), which the title asks every frame, a copy
//! of the current block with the new value goes to the manager's set. The set keeps it as
//! pending, which the update then commits through the apply, or, for a
//! field of the title's restart list, as restart-pending with a frame
//! reset asked for, which the render thread commits at its next frame
//! boundary before it makes the renderer's resources again
//! (`larp_game::settings::When::Reset`).
//!
//! An option the title takes only at its start (the output size) is given
//! at the launch by its environment variable and is in neither the file nor
//! the menu (`larp_game::settings::Setting::at_launch`).

mod file;
mod menu;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use larp_game::hooks::SettingsManager;
use larp_game::settings::{BLOCK_SIZE, Kind, SETTINGS, ScreenEffect, Setting, Target, When, size, size_of};

pub use menu::{
    BACK, CONFIRM, DOWN, FIRST_PERSON, LEFT, NEXT_PAGE, PREV_PAGE, RIGHT, TOGGLE, UP, input,
    input_with_keys,
};

/// An option's value: one of its choices, or `None`, the title's own (the
/// layer's, for one of the layer's options).
type Pick = Option<usize>;

struct Opt {
    def: &'static Setting,
    /// The file's value.
    wanted: Pick,
    /// What this run puts into the title: the file's value at the start for
    /// an option that takes effect at the next start, the last one given to
    /// the title for one that takes effect at once.
    running: Pick,
    /// A soft default supplied by an active profile/preset (`pc-optimized`,
    /// Hybrid `RT Lite`, `Turbo`, or `Handheld`). Always yields to `env` and
    /// explicit `running`/`wanted`.
    soft_default: Pick,
    /// A change of an option that takes effect at once, waiting for the
    /// manager's next update.
    queued: Option<Pick>,
    /// The title's own value as its blocks carry it where ours is not in
    /// them (read at its first apply for every option).
    title: Option<f64>,
    /// The environment's value, when a variable fixes the option: its text
    /// and the number.
    env: Option<(String, f64)>,
}

impl Opt {
    /// The number this run writes, if any.
    fn written(&self) -> Option<f64> {
        self.env
            .as_ref()
            .map(|e| e.1)
            .or_else(|| self.running.map(|i| self.def.choices[i].value))
            .or_else(|| self.soft_default.map(|i| self.def.choices[i].value))
    }

    /// When a change takes effect in this run. One of the layer's own
    /// options does not go through the title's settings manager.
    fn when(&self, live: bool) -> When {
        match self.def.when {
            When::Now | When::Reset if !live && self.def.target.in_block() => {
                When::Start("no hook of the condition of the settings manager's update")
            }
            When::Reset if matches!(self.def.target, Target::Upscaler | Target::UpscalerScale) && !larp_gpu::dlss::live() => {
                When::Start("none of DLSS, FSR and XeSS is there, or no hook of the title's frame reset")
            }
            w => w,
        }
    }

    fn text(&self, pick: Pick) -> String {
        match pick {
            Some(i) => self.def.choices[i].text.to_owned(),
            None if let Some(i) = self.soft_default => format!("default ({})", self.def.choices[i].text),
            None if let Some(ours) = self.def.target.layer_default() => format!("default ({ours})"),
            None => match self.title {
                Some(v) => format!("title ({})", self.number(v)),
                None => "title".to_owned(),
            },
        }
    }

    /// A number as its choice's text if one has it.
    fn number(&self, v: f64) -> String {
        if let Some(c) = self.def.choices.iter().find(|c| (c.value - v).abs() < 1e-4) {
            return c.text.to_owned();
        }
        if let Target::OutputSize { .. } = self.def.target {
            let (w, h) = size_of(v);
            return format!("{w}x{h}");
        }
        let t = format!("{v:.3}");
        t.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

struct State {
    path: PathBuf,
    file: file::File,
    opts: Vec<Opt>,
    menu: menu::Menu,
    /// The title's settings manager as the hooks found it, and whether its
    /// update is hooked (changes at once).
    manager: Option<&'static SettingsManager>,
    live: bool,
    /// The title's first apply was seen.
    applied: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// A change waits for the manager's update: the one thing the update's
/// hook reads while none does.
static QUEUED: AtomicBool = AtomicBool::new(false);

// The menu writes only the choice. The weather thread owns all game memory changes.
static RAIN_FIX: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static RAIN_HOOK: AtomicBool = AtomicBool::new(false);

/// None follows LARP_RAIN_FIX, so its environment value never locks F10.
pub fn rain_fix() -> Option<bool> {
    match RAIN_FIX.load(Ordering::Relaxed) {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

/// Called once during startup, after the weather update hook is ready.
pub fn set_rain_hook_available() {
    RAIN_HOOK.store(true, Ordering::Relaxed);
}

fn state() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The choice of `s` whose text is `value` (any case) or whose number it
/// is; `Some(None)` for `default`, `None` if it is neither.
fn parse(s: &Setting, value: &str) -> Option<Pick> {
    if value.eq_ignore_ascii_case("default") {
        return Some(None);
    }
    if s.target == Target::PerformanceProfile {
        match value.trim().to_ascii_lowercase().as_str() {
            "low" | "low-end" | "lowend" | "ultra-light" | "potato" => return Some(Some(0)),
            "xbox-s" | "xbox-series-s" | "series-s" | "balanced" | "med" | "medium"
            | "pc-optimized" => return Some(Some(1)),
            "xbox-x" | "xbox-series-x" | "series-x" | "high" | "ultra" => return Some(Some(2)),
            _ => {}
        }
    }
    if let Some(i) = s
        .choices
        .iter()
        .position(|c| c.text.eq_ignore_ascii_case(value))
    {
        return Some(Some(i));
    }
    let n = value.parse::<f64>().ok()?;
    s.choices
        .iter()
        .position(|c| (c.value - n).abs() < 1e-4)
        .map(Some)
}

fn parse_scale_env(text: &str, min: f64, max: f64) -> Option<f64> {
    let t = text.trim();
    let v = if let Some(pct) = t.strip_suffix('%') {
        pct.trim().parse::<f64>().ok()? / 100.0
    } else {
        t.parse::<f64>().ok()?
    };
    (v.is_finite() && (min..=max).contains(&v)).then_some(v)
}

/// The environment's value for `s`, if a variable fixes it.
fn env(s: &Setting) -> Option<(String, f64)> {
    let var = s.env?;
    let text = std::env::var(var).ok()?;
    let value = match s.target {
        Target::UpscalerScale => text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| (0.33..=1.0).contains(v)),
        Target::Field { .. } => text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|r| (1..=1000).contains(r))
            .map(f64::from),
        // One of the option's own values, by its text, or its number; off
        // also leaves the title's upscaler unhooked
        // (`larp_gpu::dlss::wanted`).
        Target::Upscaler | Target::FrameGenerator => match text.trim() {
            "0" if s.target == Target::Upscaler => Some(0.0),
            "1" => Some(1.0),
            "2" => Some(2.0),
            "3" => Some(3.0),
            t => s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(t)).map(|c| c.value),
        },
        // A strength from 0 to 1, or off.
        Target::Sharpening => match text.trim() {
            t if t.eq_ignore_ascii_case("off") => Some(0.0),
            t => t.parse::<f64>().ok().filter(|v| (0.0..=1.0).contains(v)),
        },
        // DLSS sharpening filter: rcas (0) or cas (1).
        Target::Sharpener => match text.trim().to_ascii_lowercase().as_str() {
            "0" | "rcas" => Some(0.0),
            "1" | "cas" => Some(1.0),
            _ => None,
        },
        // One of the option's own values, by its text.
        Target::Reflex => s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(text.trim())).map(|c| c.value),
        // The same, or the variable's numbers: 0 none, 1 or 2 one picture
        // to each frame, 3 two, 4 three.
        Target::FrameGeneration => match text.trim() {
            "0" => Some(0.0),
            "1" | "2" => Some(1.0),
            "3" => Some(2.0),
            "4" => Some(3.0),
            t => s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(t)).map(|c| c.value),
        },
        // One of the title's sizes, by its text (`2560x1440`).
        Target::OutputSize { .. } => s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(text.trim())).map(|c| c.value),
        // The levels down, 0 to 2 (0 or 1 for a switch), or one of the
        // option's own values.
        Target::TextureDetail | Target::FirstPerson => match text.trim() {
            "0" => Some(0.0),
            "1" => Some(1.0),
            "2" if s.target == Target::TextureDetail => Some(2.0),
            t => s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(t)).map(|c| c.value),
        },
        Target::RayReconstruction | Target::ScreenEffect(_) | Target::Hdr | Target::SkipIntro => {
            match text.trim().to_ascii_lowercase().as_str() {
                "0" | "off" | "false" | "no" => Some(0.0),
                "1" | "on" | "true" | "yes" | "all" => Some(1.0),
                _ => None,
            }
        }
        Target::PerformanceProfile => match text.trim().to_ascii_lowercase().as_str() {
            "0" | "low" | "low-end" | "lowend" | "ultra-light" | "potato" => Some(0.0),
            "1" | "xbox-s" | "xbox-series-s" | "series-s" | "balanced" | "med" | "medium"
            | "pc-optimized" => Some(1.0),
            "2" | "xbox-x" | "xbox-series-x" | "series-x" | "high" | "ultra" => Some(2.0),
            _ => None,
        },
        Target::DisplayMode => match text.trim().to_ascii_lowercase().as_str() {
            "windowed" | "window" | "0" => Some(0.0),
            "borderless" | "borderless-fullscreen" | "borderless_fullscreen" | "fullscreen" | "exclusive" | "1" => {
                Some(1.0)
            }
            _ => None,
        },
        Target::DrawScale => parse_scale_env(&text, 0.20, 1.50),
        Target::CrowdDensity | Target::TrafficDensity => parse_scale_env(&text, 0.0, 1.50),
        Target::RainFix => None,
    };
    match value {
        Some(v) => Some((text.trim().to_owned(), v)),
        None => {
            tracing::warn!("settings: {var}={text} is not a value this option takes, not used");
            None
        }
    }
}

/// Gives the layer the value of one of its own options that takes effect
/// while the title runs (`None`: its default); nothing for the others.
fn ours(target: Target, value: Option<f64>) {
    use larp_gpu::reflex::{self, Mode};
    match target {
        Target::Reflex => reflex::set(match value {
            Some(0.0) => Mode::Off,
            Some(2.0) => Mode::Boost,
            _ => Mode::On,
        }),
        Target::FrameGeneration => {
            larp_gpu::dlssfg::ask(value.unwrap_or(0.0) as u32);
        }
        Target::Upscaler => larp_gpu::dlss::ask_upscaler(value.map(|v| v as u32)),
        Target::UpscalerScale => larp_gpu::dlss::ask_scale(value.unwrap_or(0.5)),
        Target::Sharpening => larp_gpu::sharpen::ask(value.unwrap_or(0.2)),
        Target::Sharpener => larp_gpu::sharpen::ask_mode(value.unwrap_or(0.0) as u32),
        Target::RayReconstruction => larp_gpu::rr::ask(value.map(|v| v != 0.0)),
        Target::FrameGenerator => larp_gpu::dlssfg::ask_generator(value.map(|v| v as u32)),
        Target::TextureDetail => larp_gpu::cardmem::ask_texture_drop(value.unwrap_or(0.0) as u32),
        Target::FirstPerson => crate::firstperson::set(value == Some(1.0)),
        Target::SkipIntro => crate::modules::bink::ask_skip(value == Some(1.0)),
        // Read once, at the first translation; the aim vignette by `apps/larp` through
        // [`screen_effect_kept`].
        Target::ScreenEffect(effect) => {
            let kept = value.is_none_or(|v| v >= 0.5);
            match effect {
                ScreenEffect::DepthOfField => larp_gpu::shader_cache::ask_depth_of_field(kept),
                ScreenEffect::Vignette => larp_gpu::shader_cache::ask_vignette(kept),
                ScreenEffect::DarkEdges => larp_gpu::shader_cache::ask_dark_edges(kept),
                ScreenEffect::HeatHaze => larp_gpu::shader_cache::ask_heat_haze(kept),
                ScreenEffect::AimVignette => {}
            }
        }
        // Borderless fullscreen by default unless windowed is chosen.
        Target::DisplayMode => larp_gpu::ask_display_mode(value.is_none_or(|v| v >= 0.5)),
        Target::Hdr => larp_gpu::hdr::ask_hdr(value.is_some_and(|v| v >= 0.5)),
        Target::CrowdDensity => crate::population::set_crowd(value.map(|v| v as f32)),
        Target::TrafficDensity => crate::population::set_traffic(value.map(|v| v as f32)),
        Target::PerformanceProfile => {}
        Target::RainFix => RAIN_FIX.store(value.map_or(0, |v| if v == 0.0 { 1 } else { 2 }), Ordering::Relaxed),
        Target::Field { .. } | Target::OutputSize { .. } | Target::DrawScale => {}
    }
}

/// How one of the layer's own options stands, where it can say: a line
/// for the menu, empty with nothing to say.
fn ours_status(target: Target) -> String {
    match target {
        Target::Reflex => larp_gpu::reflex::status(),
        Target::FrameGeneration => larp_gpu::dlssfg::status(),
        Target::Upscaler | Target::UpscalerScale => larp_gpu::dlss::status(),
        Target::Sharpening | Target::Sharpener => larp_gpu::sharpen::status(),
        Target::RayReconstruction => larp_gpu::rr::status(),
        Target::FrameGenerator => larp_gpu::dlssfg::status(),
        Target::TextureDetail => larp_gpu::cardmem::texture_drop_status(),
        Target::DisplayMode => larp_gpu::display_mode_status(),
        Target::Hdr => larp_gpu::hdr::status(),
        Target::CrowdDensity => crate::population::crowd_status(),
        Target::TrafficDensity => crate::population::traffic_status(),
        Target::RainFix if !RAIN_HOOK.load(Ordering::Relaxed) => {
            "Rain Fix unavailable. Requires the weather hook for build 1.0.2.1.".into()
        }
        Target::RainFix => String::new(),
        Target::FirstPerson
        | Target::SkipIntro
        | Target::PerformanceProfile
        | Target::ScreenEffect(_)
        | Target::DrawScale
        | Target::Field { .. }
        | Target::OutputSize { .. } => String::new(),
    }
}

/// Writes the file's text, through a new file put in its place.
fn save(path: &Path, text: &str) -> std::io::Result<()> {
    let new = path.with_extension("ini.new");
    std::fs::write(&new, text)?;
    std::fs::rename(&new, path)
}

/// Layer 1: visual-safe RAGE soft defaults active under `pc-optimized`
/// (unless `LARP_PC_OPT_RAGE_TUNING` is `"0"`, `"off"`, `"false"`, or `"no"`).
/// Never touches RTGI, primary RT shadows, or artistic screen effects.
const PC_OPT_SOFT_DEFAULTS: &[(&str, &str)] = &[
    ("vrs_enabled", "on"),
    ("volumetrics_raymarch_resolution_unclamped", "off"),
    ("shadow_particle_shadows", "off"),
    ("rt_lod_light_shadows", "off"),
    ("max_tex_upgrades_per_frame", "8"),
    ("lens_flares_screen_res_div_exponent", "2"),
];

/// Layer 2: Hybrid "RT Lite" soft defaults active when `LARP_RT_LITE` is
/// enabled (or automatically under Turbo unless opted out via `LARP_RT_LITE=0`).
/// Keeps RTGI ON (`global_illumination_quality = low`) to avoid indoor
/// lighting/bloom bugs while moving heavy secondary RT passes to lightweight /
/// screen-space fallbacks.
const RT_LITE_SOFT_DEFAULTS: &[(&str, &str)] = &[
    ("global_illumination_quality", "low"),
    ("bvh_quality", "low"),
    ("rt_directional_shadows", "low"),
    ("rt_local_shadows", "low"),
    ("rt_lod_light_shadows", "off"),
    ("reflection_quality", "low"),
    ("ssro_sample_count", "2"),
    ("water_reflection_res_x", "512"),
    ("water_reflection_res_y", "256"),
    ("vehicle_hd_count", "3"),
];

/// Layer 3: Turbo / Max-FPS soft defaults active when Turbo mode is enabled
/// (default ON under `pc-optimized`, or `LARP_TURBO=1` on any profile; opt-out
/// via `LARP_TURBO=0`). Imperceptible RAGE visual cuts that preserve RTGI,
/// denoisers, and post-FX art direction.
const TURBO_SOFT_DEFAULTS: &[(&str, &str)] = &[
    // Draw-call & geometry culling surgery (cuts distant clutter without close road LOD seams).
    ("small_cull_threshold", "2"),
    ("lod_scale", "0.75"),
    ("grass_lod", "0.5"),
    ("tree_quality", "low"),
    ("tree_tessellation_enabled", "off"),
    ("tessellation", "low"),
    ("water_tessellation_quality", "low"),
    ("water_simulation_quality", "low"),
    ("water_surface_wave_sim_quality", "low"),
    // Raster shadow, lighting, and material shader cuts.
    ("directional_shadow_quality", "low"),
    ("local_shadow_quality", "low"),
    ("shadow_soft_shadows", "low"),
    ("shadow_alpha_shadow_quality", "medium"),
    ("shadow_alpha_tinted_shadows", "off"),
    ("shadow_grass_shadows", "low"),
    ("shadow_long_shadows", "off"),
    ("directional_screen_space_shadow_quality", "0"),
    ("world_height_shadow_quality", "0"),
    ("lighting_quality", "low"),
    ("volumetrics_quality", "low"),
    ("volumetrics_lighting_quality", "low"),
    ("subsurface_scatter_quality", "medium"),
    ("pom_quality", "low"),
    ("mirror_quality", "low"),
    ("alpha_transmission", "low"),
    ("fur_display_quality", "low"),
    ("hair_simulation_quality", "low"),
    ("hair_gpu_memory_budget", "low"),
    ("water_lighting_quality", "low"),
    // Selective world-only texture LOD scaling (buildings/props/SLOD account for ~75% of TTDB
    // while leaving peds, vehicles, weapons, and UI at full resolution).
    ("tex_lod_scale_buildings", "0.75"),
    ("tex_lod_scale_objects", "0.75"),
    ("tex_lod_scale_lod", "1.5"),
    ("tex_lod_scale_slod1", "2"),
    ("tex_lod_scale_slod2", "4"),
    ("tex_lod_scale_slod3", "8"),
    ("tex_lod_scale_slod4", "16"),
    ("water_reflection_ssr", "off"),
    ("water_reflection_res_x", "256"),
    ("water_reflection_res_y", "128"),
    ("ssro_sample_count", "4"),
    ("map_msaa", "off"),
    ("draw_scale", "100%"),
    ("crowd_density", "75%"),
    ("traffic_density", "75%"),
    ("deepsurface_quality", "medium"),
    ("imposter_quality", "low"),
    ("decal_quality", "low"),
    ("particle_quality", "low"),
];

/// Layer 4: Extreme Handheld 1080p / 16 GB UMA soft defaults active when
/// `Console::Handheld` (`--console handheld` or `LARP_HANDHELD=1`) is enabled.
/// Layered above Layer 3 Turbo and Layer 2 Hybrid RT Lite (keeping
/// `global_illumination_quality = low` ON so interiors never blow out) while
/// strictly yielding to any explicit `settings.ini` or `LARP_*` override.
const HANDHELD_SOFT_DEFAULTS: &[(&str, &str)] = &[
    ("resolution", "1280x720"),
    ("upscaler", "xess"),
    ("upscaler_mode", "performance"),
    ("frame_generator", "fsr"),
    ("frame_generation", "off"),
    ("texture_detail", "2 levels down"),
    ("draw_scale", "50%"),
    ("small_cull_threshold", "4"),
    ("lod_scale", "0.5"),
    ("grass_lod", "0.25"),
    ("directional_screen_space_shadow_quality", "0"),
    ("world_height_shadow_quality", "0"),
    ("water_reflection_ssr", "off"),
    ("crowd_density", "40%"),
    ("traffic_density", "40%"),
    ("water_reflection_res_x", "256"),
    ("water_reflection_res_y", "128"),
    ("vehicle_hd_count", "1"),
];

/// Layer 5: PascalForge 4 GB VRAM / Zero-DXR soft defaults active when
/// `Console::Pascal4Gb` (`--console pascal-4gb` or `LARP_PASCAL_MODE=1`) is
/// enabled. Configures a 50% ped/traffic/LOD diet, analytical height fog /
/// low volumetrics (paired with 15 Hz decoupled volumetric compute throttle),
/// FSR 3.1 compute (540p/600p internal) at 30 FPS (40 FPS configurable),
/// single-queue submission (`async_compute_enabled = off`), RT shadows &
/// reflections off (0-ray), and Zero-DXR GI fallback (`is_zero_dxr_gi_fallback`).
const PASCAL_4GB_SOFT_DEFAULTS: &[(&str, &str)] = &[
    ("resolution", "1280x720"),
    ("upscaler", "fsr"),
    ("upscaler_mode", "performance"),
    ("upscaler_sharpening", "0.7"),
    ("frame_rate", "30"),
    ("frame_generator", "fsr"),
    ("frame_generation", "off"),
    ("async_compute_enabled", "off"),
    ("vrs_enabled", "off"),
    ("texture_detail", "2 levels down"),
    ("max_tex_upgrades_per_frame", "1"),
    ("texture_streaming_quality", "low"),
    ("ped_max_texture_quality", "low"),
    ("ped_prop_max_texture_quality", "low"),
    ("draw_scale", "30%"),
    ("lod_scale", "0.5"),
    ("grass_lod", "0.25"),
    ("small_cull_threshold", "4"),
    ("crowd_density", "25%"),
    ("traffic_density", "25%"),
    ("vehicle_hd_count", "1"),
    ("directional_screen_space_shadow_quality", "0"),
    ("world_height_shadow_quality", "0"),
    ("lighting_quality", "low"),
    ("volumetrics_quality", "low"),
    ("volumetrics_lighting_quality", "low"),
    ("volumetrics_raymarch_resolution_unclamped", "off"),
    ("subsurface_scatter_quality", "low"),
    ("pom_quality", "low"),
    ("mirror_quality", "low"),
    ("alpha_transmission", "low"),
    ("fur_display_quality", "low"),
    ("hair_simulation_quality", "low"),
    ("hair_gpu_memory_budget", "low"),
    ("tree_quality", "low"),
    ("tree_tessellation_enabled", "off"),
    ("tessellation", "low"),
    ("water_tessellation_quality", "low"),
    ("water_lighting_quality", "low"),
    // Selective world-only texture LOD scaling (buildings/props/SLOD account for ~75% of TTDB
    // while leaving peds, vehicles, weapons, and UI at full resolution).
    ("tex_lod_scale_buildings", "0.75"),
    ("tex_lod_scale_objects", "0.75"),
    ("tex_lod_scale_lod", "1.5"),
    ("tex_lod_scale_slod1", "2"),
    ("tex_lod_scale_slod2", "4"),
    ("tex_lod_scale_slod3", "8"),
    ("tex_lod_scale_slod4", "16"),
    ("water_reflection_ssr", "off"),
    ("water_reflection_res_x", "256"),
    ("water_reflection_res_y", "128"),
    ("ssro_sample_count", "1"),
    ("map_msaa", "off"),
    ("shadow_grass_shadows", "low"),
    ("shadow_long_shadows", "off"),
    ("shadow_particle_shadows", "off"),
    ("shadow_alpha_tinted_shadows", "off"),
    ("deepsurface_quality", "low"),
    ("imposter_quality", "low"),
    ("decal_quality", "low"),
    ("particle_quality", "low"),
    ("motion_blur", "off"),
    ("depth_of_field", "off"),
    ("vignette", "off"),
    ("aim_vignette", "off"),
    ("dark_edges", "off"),
    ("heat_haze", "off"),
    ("lens_flares_screen_res_div_exponent", "3"),
    ("rt_directional_shadows", "low"),
    ("rt_local_shadows", "low"),
    ("rt_lod_light_shadows", "off"),
    ("rt_dynamic_shadows", "off"),
    ("reflection_quality", "low"),
    ("global_illumination_quality", "low"),
    ("bvh_quality", "low"),
];

/// Layer 4.5: Ultra-Light RAGE 9 Diet soft defaults (DEFAULT profile for
/// RTX 20 / 30 / 40 via `--console ultra-light`, `LARP_ULTRA_LIGHT=1`, or
/// `LARP_RAGE_DIET=1`). Playable-first maximum cuts: strips volumetrics,
/// hair, fur, SSS, POM, mirrors, tessellation, grass/long/particle shadows,
/// water SSR, map MSAA, and all heavy post-FX; pairs with Zero-RT Lightweight
/// bypass & 100% volumetric compute bypass while keeping hardware VRS++,
/// Mesh Shaders, Async Compute, and DLSS + MFG 2x-4x enabled on RTX.
const ULTRA_LIGHT_SOFT_DEFAULTS: &[(&str, &str)] = &[
    ("upscaler_mode", "performance"),
    ("upscaler_sharpening", "0.3"),
    ("async_compute_enabled", "on"),
    ("vrs_enabled", "on"),
    ("draw_scale", "70%"),
    ("lod_scale", "0.5"),
    ("grass_lod", "0.25"),
    ("small_cull_threshold", "4"),
    ("max_tex_upgrades_per_frame", "8"),
    ("crowd_density", "50%"),
    ("traffic_density", "50%"),
    ("vehicle_hd_count", "1"),
    ("directional_screen_space_shadow_quality", "0"),
    ("world_height_shadow_quality", "0"),
    ("lighting_quality", "low"),
    ("volumetrics_quality", "low"),
    ("volumetrics_lighting_quality", "low"),
    ("volumetrics_raymarch_quality", "low"),
    ("volumetrics_raymarch_resolution_unclamped", "off"),
    ("subsurface_scatter_quality", "low"),
    ("pom_quality", "low"),
    ("mirror_quality", "low"),
    ("alpha_transmission", "low"),
    ("hair_quality", "low"),
    ("hair_simulation_quality", "low"),
    ("hair_gpu_memory_budget", "low"),
    ("fur_display_quality", "low"),
    ("terrain_quality", "low"),
    ("tree_quality", "low"),
    ("tessellation", "low"),
    ("tree_tessellation_enabled", "off"),
    ("water_tessellation_quality", "low"),
    ("water_lighting_quality", "low"),
    ("water_refraction_quality", "low"),
    ("ssro_sample_count", "4"),
    ("map_msaa", "off"),
    ("deepsurface_quality", "low"),
    ("imposter_quality", "low"),
    ("decal_quality", "low"),
    ("particle_quality", "low"),
    ("particle_lighting_quality", "low"),
    ("physics_quality", "low"),
    ("sharpen_enabled", "off"),
    ("directional_shadow_quality", "medium"),
    ("shadow_soft_shadows", "medium"),
    ("shadow_grass_shadows", "low"),
    ("shadow_long_shadows", "off"),
    ("shadow_particle_shadows", "off"),
    ("shadow_alpha_tinted_shadows", "off"),
    ("motion_blur", "off"),
    ("depth_of_field", "off"),
    ("vignette", "off"),
    ("aim_vignette", "off"),
    ("dark_edges", "off"),
    ("heat_haze", "off"),
    ("lens_flares_screen_res_div_exponent", "3"),
    ("rt_directional_shadows", "low"),
    ("rt_local_shadows", "low"),
    ("rt_lod_light_shadows", "off"),
    ("rt_dynamic_shadows", "on"),
    ("reflection_quality", "low"),
    ("global_illumination_quality", "medium"),
    ("bvh_quality", "low"),
    ("water_reflection_ssr", "off"),
    ("water_reflection_res_x", "256"),
    ("water_reflection_res_y", "128"),
    ("local_shadow_quality", "medium"),
    ("shadow_alpha_shadow_quality", "medium"),
    ("water_quality", "low"),
    ("water_simulation_quality", "low"),
    ("water_surface_wave_sim_quality", "low"),
    ("damage_models_enabled", "off"),
    ("decoration_resolution_shift", "2"),
    ("vehicle_lod_bias", "0.5"),
    ("texture_streaming_quality", "low"),
    ("tex_lod_scale_buildings", "0.5"),
    ("tex_lod_scale_objects", "0.5"),
    ("tex_lod_scale_lod", "1"),
    ("tex_lod_scale_slod1", "2"),
    ("tex_lod_scale_slod2", "4"),
    ("tex_lod_scale_slod3", "8"),
    ("tex_lod_scale_slod4", "16"),
];

/// Xbox Series S soft defaults (`performance_profile = xbox-s` -> `Console::XboxS`):
/// Original Xbox Series S RAGE 9 defaults with motion blur off by default
/// (keeps all PC engine/GPU/DXIL/Zero-GS/RT layer optimizations).
const XBOX_S_SOFT_DEFAULTS: &[(&str, &str)] = &[("motion_blur", "off")];

/// Xbox Series X soft defaults (`performance_profile = xbox-x` -> `Console::XboxX`):
/// Original Xbox Series X RAGE 9 defaults with motion blur off by default
/// (keeps all PC engine/GPU/DXIL/Zero-GS/RT layer optimizations).
const XBOX_X_SOFT_DEFAULTS: &[(&str, &str)] = &[("motion_blur", "off")];

/// Digital Foundry-style visual-safe GPU micro-cuts activated by default under
/// `LARP_SWEET_SPOT` (opt-out via `LARP_SWEET_SPOT=0`) on `Xbox S` / `Xbox X`.
/// Targets the heaviest secondary GPU shader/shadow/water/tessellation passes
/// while keeping RTGI, `ssro_sample_count`, `rt_dynamic_shadows`, `bvh_quality`,
/// `draw_scale`, `lod_scale`, `grass_lod`, crowd/traffic density, and full
/// texture quality 100% untouched.
const SWEET_SPOT_SOFT_DEFAULTS: &[(&str, &str)] = &[
    // Volumetrics & post-FX micro-cuts
    ("volumetrics_raymarch_resolution_unclamped", "off"),
    ("volumetrics_quality", "low"),
    ("volumetrics_raymarch_quality", "low"),
    ("lens_flares_screen_res_div_exponent", "2"),
    ("map_msaa", "off"),
    ("sharpen_enabled", "off"),
    // Secondary shadows (redundant with RT + CSM or costly in motion)
    ("rt_lod_light_shadows", "off"),
    ("shadow_particle_shadows", "off"),
    ("shadow_grass_shadows", "low"),
    ("shadow_long_shadows", "off"),
    ("directional_screen_space_shadow_quality", "0"),
    ("world_height_shadow_quality", "0"),
    // Expensive per-pixel / tessellation / secondary surface passes
    ("tree_tessellation_enabled", "off"),
    ("deepsurface_quality", "low"),
    ("pom_quality", "low"),
    ("subsurface_scatter_quality", "low"),
    ("mirror_quality", "low"),
    ("hair_simulation_quality", "low"),
    ("hair_gpu_memory_budget", "low"),
    ("fur_display_quality", "low"),
    ("particle_quality", "low"),
    ("particle_lighting_quality", "low"),
    ("decal_quality", "low"),
    // Water compute/tessellation/reflection relief
    ("water_reflection_res_x", "512"),
    ("water_reflection_res_y", "256"),
    ("water_tessellation_quality", "low"),
    ("water_refraction_quality", "low"),
    ("water_simulation_quality", "low"),
    ("water_surface_wave_sim_quality", "low"),
    // Cull tiny distant clutter (cans/pebbles) without affecting landmarks or props
    ("small_cull_threshold", "2"),
];

/// Keys actively taking effect from each soft-default layer (not overridden by
/// an explicit `settings.ini` choice or `LARP_*` environment variable).
struct SoftDefaultsApplied {
    pc_opt: Vec<&'static str>,
    rt_lite: Vec<&'static str>,
    turbo: Vec<&'static str>,
    handheld: Vec<&'static str>,
    ultra_light: Vec<&'static str>,
    pascal_4gb: Vec<&'static str>,
}

/// Whether `LARP_PC_OPT_RAGE_TUNING` permits Layer 1 soft defaults (enabled by
/// default; disabled only by `"0"`, `"off"`, `"false"`, or `"no"`).
fn pc_opt_rage_tuning_enabled(env_val: Option<&str>) -> bool {
    !env_val.is_some_and(|v| {
        matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no")
    })
}

/// Re-applies the 3-tier profile soft defaults live while the game is running.
///
/// Updates `soft_default` for every field touched by any profile preset, then
/// queues every un-overridden block field (`env.is_none() && wanted.is_none()`)
/// so the title's settings manager receives the new profile on the next frame
/// via [`asking`]. Returns the number of live fields queued.
#[cfg(test)]
fn apply_profile_live(s: &mut State, profile_choice: usize) -> usize {
    let profile_name = match profile_choice {
        0 => "low",
        2 => "xbox-x",
        _ => "xbox-s",
    };
    let mut touched = std::collections::HashSet::new();
    for &(key, _) in PC_OPT_SOFT_DEFAULTS
        .iter()
        .chain(ULTRA_LIGHT_SOFT_DEFAULTS.iter())
        .chain(XBOX_S_SOFT_DEFAULTS.iter())
        .chain(XBOX_X_SOFT_DEFAULTS.iter())
    {
        touched.insert(key);
    }
    for o in &mut s.opts {
        if touched.contains(o.def.key) {
            o.soft_default = None;
        }
    }
    let mut apply_table = |entries: &[(&'static str, &'static str)]| {
        for &(key, value) in entries {
            let Some(opt) = s.opts.iter_mut().find(|o| o.def.key == key) else {
                continue;
            };
            if let Some(Some(choice_idx)) = parse(opt.def, value) {
                opt.soft_default = Some(choice_idx);
            }
        }
    };
    match profile_choice {
        0 => {
            apply_table(PC_OPT_SOFT_DEFAULTS);
            apply_table(ULTRA_LIGHT_SOFT_DEFAULTS);
        }
        2 => {
            apply_table(XBOX_X_SOFT_DEFAULTS);
        }
        _ => {
            apply_table(XBOX_S_SOFT_DEFAULTS);
        }
    }
    let mut queued = 0usize;
    let mut layer_updated = 0usize;
    for o in &mut s.opts {
        if !touched.contains(o.def.key) || o.env.is_some() || o.wanted.is_some() {
            continue;
        }
        if o.def.target.in_block() {
            o.queued = Some(None);
            queued += 1;
        } else if matches!(
            o.def.target,
            Target::UpscalerScale
                | Target::Sharpening
                | Target::CrowdDensity
                | Target::TrafficDensity
        ) {
            // Apply live layer options immediately (DLSS/FSR/XeSS render scale,
            // sharpening, crowd/traffic density) so switching Low/Balanced/High
            // changes GPU resolution scale and world density without restarting.
            ours(o.def.target, o.written());
            layer_updated += 1;
        }
    }
    if queued > 0 {
        QUEUED.store(true, Ordering::Release);
    }
    tracing::info!(
        profile = profile_name,
        queued,
        layer_updated,
        "settings: switched profile live; applied layer options & queued RAGE settings for next frame"
    );
    queued + layer_updated
}

/// Applies Layer 1 (`pc-optimized`), Layer 2 (Hybrid `RT Lite`), Layer 3
/// (`Turbo`), Layer 4 (`Handheld`), and Layer 5 (`Pascal 4GB`) soft defaults
/// to `opts` in strict precedence order:
/// `LARP_*` env > explicit `settings.ini`/F10 > Layer 5 Pascal 4GB > Layer 4 Handheld
/// > Layer 3 Turbo > Layer 2 RT Lite > Layer 1 pc-optimized > stock title.
#[allow(clippy::too_many_arguments)]
fn apply_soft_defaults(
    opts: &mut [Opt],
    pc_optimized: bool,
    rage_tuning: bool,
    rt_lite: bool,
    turbo: bool,
    handheld: bool,
    ultra_light: bool,
    pascal_4gb: bool,
) -> SoftDefaultsApplied {
    let profile_choice: Option<usize> = opts
        .iter()
        .find(|o| o.def.target == Target::PerformanceProfile)
        .and_then(|o| o.env.as_ref().map(|e| e.1 as usize).or(o.wanted));
    let mut pc_opt_applied = Vec::new();
    let mut rt_lite_applied = Vec::new();
    let mut turbo_applied = Vec::new();
    let mut handheld_applied = Vec::new();
    let mut ultra_light_applied = Vec::new();
    let mut pascal_4gb_applied = Vec::new();
    let mut apply_layer = |entries: &[(&'static str, &'static str)], applied: &mut Vec<&'static str>| {
        for &(key, value) in entries {
            let Some(opt) = opts.iter_mut().find(|o| o.def.key == key) else {
                tracing::warn!(key, "settings: unknown soft-default key, ignored");
                continue;
            };
            let Some(Some(choice_idx)) = parse(opt.def, value) else {
                tracing::warn!(key, value, "settings: invalid soft-default value, ignored");
                continue;
            };
            opt.soft_default = Some(choice_idx);
            if opt.env.is_none() && opt.wanted.is_none() {
                applied.push(key);
            }
        }
    };
    if !matches!(profile_choice, Some(1) | Some(2))
        && (pc_optimized || turbo || handheld || ultra_light || pascal_4gb)
        && rage_tuning
    {
        apply_layer(PC_OPT_SOFT_DEFAULTS, &mut pc_opt_applied);
    }
    match profile_choice {
        Some(0) => {
            // Low (Xbox S): self-contained desktop lightweight preset (preserving the
            // desktop denoiser floor), while Handheld and Pascal 4GB still override it
            // when active.
            if !pascal_4gb {
                apply_layer(ULTRA_LIGHT_SOFT_DEFAULTS, &mut ultra_light_applied);
            }
            if handheld {
                apply_layer(HANDHELD_SOFT_DEFAULTS, &mut handheld_applied);
            }
            if pascal_4gb {
                apply_layer(PASCAL_4GB_SOFT_DEFAULTS, &mut pascal_4gb_applied);
            }
        }
        Some(1) => {
            // Xbox Series S (default): 100% original Xbox Series S RAGE 9 defaults.
            apply_layer(XBOX_S_SOFT_DEFAULTS, &mut ultra_light_applied);
            if larp_gpu::console::is_sweet_spot() {
                apply_layer(SWEET_SPOT_SOFT_DEFAULTS, &mut ultra_light_applied);
            }
        }
        Some(2) => {
            // Xbox Series X: 100% original Xbox Series X RAGE 9 defaults.
            apply_layer(XBOX_X_SOFT_DEFAULTS, &mut ultra_light_applied);
            if larp_gpu::console::is_sweet_spot() {
                apply_layer(SWEET_SPOT_SOFT_DEFAULTS, &mut ultra_light_applied);
            }
        }
        _ => {
            // Legacy console layer flags (when no explicit `performance_profile` is set):
            // `ULTRA_LIGHT` enforces desktop Low's denoiser floor above RT Lite/Turbo,
            // while `HANDHELD` and `PASCAL_4GB` always take precedence on constrained hardware.
            if rt_lite {
                apply_layer(RT_LITE_SOFT_DEFAULTS, &mut rt_lite_applied);
            }
            if turbo {
                apply_layer(TURBO_SOFT_DEFAULTS, &mut turbo_applied);
            }
            if ultra_light && !pascal_4gb {
                apply_layer(ULTRA_LIGHT_SOFT_DEFAULTS, &mut ultra_light_applied);
            } else if !handheld && !pascal_4gb && larp_gpu::console::is_sweet_spot() {
                apply_layer(SWEET_SPOT_SOFT_DEFAULTS, &mut ultra_light_applied);
            }
            if handheld {
                apply_layer(HANDHELD_SOFT_DEFAULTS, &mut handheld_applied);
            }
            if pascal_4gb {
                apply_layer(PASCAL_4GB_SOFT_DEFAULTS, &mut pascal_4gb_applied);
            }
        }
    }
    SoftDefaultsApplied {
        pc_opt: pc_opt_applied,
        rt_lite: rt_lite_applied,
        turbo: turbo_applied,
        handheld: handheld_applied,
        ultra_light: ultra_light_applied,
        pascal_4gb: pascal_4gb_applied,
    }
}

/// Builds the full option table from a parsed `settings.ini`, an environment
/// lookup, and the active soft-default flags.
#[allow(clippy::too_many_arguments)]
fn build_opts_full(
    file: &file::File,
    path: &Path,
    env_lookup: impl Fn(&Setting) -> Option<(String, f64)>,
    pc_optimized: bool,
    rage_tuning: bool,
    rt_lite: bool,
    turbo: bool,
    handheld: bool,
    ultra_light: bool,
    pascal_4gb: bool,
) -> (Vec<Opt>, SoftDefaultsApplied) {
    let mut opts: Vec<Opt> = SETTINGS
        .iter()
        .map(|def| Opt {
            def,
            wanted: None,
            running: None,
            soft_default: None,
            queued: None,
            title: None,
            env: env_lookup(def),
        })
        .collect();
    for line in file.strays() {
        tracing::warn!(
            "settings: {} line {line}: not a `key = value` line, ignored",
            path.display()
        );
    }
    for e in file.entries() {
        let Some(o) = opts.iter_mut().find(|o| o.def.key == e.key) else {
            tracing::warn!(
                "settings: {} line {}: unknown key `{}`, ignored",
                path.display(),
                e.line,
                e.key
            );
            continue;
        };
        if o.def.at_launch() {
            // Not read from the file; `default` there asks for nothing.
            if !e.value.eq_ignore_ascii_case("default") {
                tracing::warn!(
                    "settings: {} line {}: {} is given at the launch ({}), not in this file; ignored",
                    path.display(),
                    e.line,
                    e.key,
                    o.def.env.unwrap_or_default()
                );
            }
            continue;
        }
        match parse(o.def, e.value) {
            Some(pick) => o.wanted = pick,
            None => tracing::warn!(
                "settings: {} line {}: `{}` is not a value of {} ({}), ignored",
                path.display(),
                e.line,
                e.value,
                e.key,
                file::values(o.def)
            ),
        }
    }
    let applied = apply_soft_defaults(
        &mut opts,
        pc_optimized,
        rage_tuning,
        rt_lite,
        turbo,
        handheld,
        ultra_light,
        pascal_4gb,
    );
    for o in &mut opts {
        o.running = o.wanted;
    }
    (opts, applied)
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn build_opts_with_pascal(
    file: &file::File,
    path: &Path,
    env_lookup: impl Fn(&Setting) -> Option<(String, f64)>,
    pc_optimized: bool,
    rage_tuning: bool,
    rt_lite: bool,
    turbo: bool,
    handheld: bool,
    pascal_4gb: bool,
) -> (Vec<Opt>, SoftDefaultsApplied) {
    build_opts_full(
        file,
        path,
        env_lookup,
        pc_optimized,
        rage_tuning,
        rt_lite,
        turbo,
        handheld,
        false,
        pascal_4gb,
    )
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn build_opts(
    file: &file::File,
    path: &Path,
    env_lookup: impl Fn(&Setting) -> Option<(String, f64)>,
    pc_optimized: bool,
    rage_tuning: bool,
    rt_lite: bool,
    turbo: bool,
    handheld: bool,
) -> (Vec<Opt>, SoftDefaultsApplied) {
    build_opts_full(
        file,
        path,
        env_lookup,
        pc_optimized,
        rage_tuning,
        rt_lite,
        turbo,
        handheld,
        false,
        false,
    )
}

static CLI_PROFILE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Records an explicit CLI `--console` selection so [`load`] honors CLI
/// precedence over a stale `performance_profile` key in `settings.ini`.
pub fn set_cli_profile(console: larp_gpu::console::Console) {
    let encoded = match console {
        larp_gpu::console::Console::Low => 1,
        larp_gpu::console::Console::XboxS => 2,
        larp_gpu::console::Console::XboxX => 3,
    };
    CLI_PROFILE.store(encoded, std::sync::atomic::Ordering::Release);
}

fn opt_profile_choice(opts: &[Opt]) -> Option<usize> {
    opts.iter()
        .find(|o| o.def.target == Target::PerformanceProfile)
        .and_then(|o| o.env.as_ref().map(|e| e.1 as usize).or(o.wanted))
}

fn apply_console_soft_defaults(
    opts: &mut [Opt],
    applied: &mut SoftDefaultsApplied,
    choice: usize,
    handheld: bool,
    pascal_4gb: bool,
) {
    let mut apply_layer = |entries: &[(&'static str, &'static str)], dst: &mut Vec<&'static str>| {
        for &(key, value) in entries {
            let Some(opt) = opts.iter_mut().find(|o| o.def.key == key) else {
                continue;
            };
            if let Some(Some(idx)) = parse(opt.def, value) {
                opt.soft_default = Some(idx);
                if opt.env.is_none() && opt.wanted.is_none() && !dst.contains(&key) {
                    dst.push(key);
                }
            }
        }
    };
    match choice {
        0 => {
            if !pascal_4gb {
                apply_layer(ULTRA_LIGHT_SOFT_DEFAULTS, &mut applied.ultra_light);
            }
            if handheld {
                apply_layer(HANDHELD_SOFT_DEFAULTS, &mut applied.handheld);
            }
            if pascal_4gb {
                apply_layer(PASCAL_4GB_SOFT_DEFAULTS, &mut applied.pascal_4gb);
            }
        }
        2 => {
            apply_layer(XBOX_X_SOFT_DEFAULTS, &mut applied.ultra_light);
            if larp_gpu::console::is_sweet_spot() {
                apply_layer(SWEET_SPOT_SOFT_DEFAULTS, &mut applied.ultra_light);
            }
        }
        _ => {
            apply_layer(XBOX_S_SOFT_DEFAULTS, &mut applied.ultra_light);
            if larp_gpu::console::is_sweet_spot() {
                apply_layer(SWEET_SPOT_SOFT_DEFAULTS, &mut applied.ultra_light);
            }
        }
    }
}

fn cli_profile_choice() -> Option<usize> {
    match CLI_PROFILE.load(std::sync::atomic::Ordering::Acquire) {
        1 => Some(0),
        2 => Some(1),
        3 => Some(2),
        _ => None,
    }
}

/// Reads the settings file at `path`, writing it with its defaults first
/// if there is none, and says in the log what it changes. Call before the
/// title runs.
pub fn load(path: PathBuf) {
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let text = file::default_text();
            match save(&path, &text) {
                Ok(()) => println!(
                    "settings       {} written with its defaults",
                    path.display()
                ),
                Err(e) => tracing::warn!(
                    "settings: {} not written ({e}), the defaults are used",
                    path.display()
                ),
            }
            text
        }
        Err(e) => {
            tracing::warn!(
                "settings: {} not read ({e}), the defaults are used",
                path.display()
            );
            String::new()
        }
    };
    let file = file::File::parse(&text);
    let handheld = larp_gpu::console::is_handheld();
    let pascal_4gb = larp_gpu::console::is_pascal_4gb();
    let ultra_light = larp_gpu::console::is_ultra_light() && !pascal_4gb;
    let explicit_turbo = larp_gpu::console::parse_turbo_env(
        std::env::var("LARP_TURBO").ok().as_deref(),
    );
    let explicit_rt_lite = larp_gpu::console::parse_turbo_env(
        std::env::var("LARP_RT_LITE").ok().as_deref(),
    );
    // Original Xbox Series S (`Console::PcOptimized`) and Xbox Series X (`Console::SeriesX`)
    // keep 100% original console RAGE 9 defaults (zero RAGE graphics overrides) unless
    // the user explicitly opts into Low (Xbox S) or `LARP_TURBO=1`.
    let pc_opt = handheld || ultra_light || pascal_4gb || explicit_turbo == Some(true);
    let rage_tuning_env = std::env::var("LARP_PC_OPT_RAGE_TUNING").ok();
    let rage_tuning = pc_opt_rage_tuning_enabled(rage_tuning_env.as_deref());
    let turbo = explicit_turbo.unwrap_or(handheld || pascal_4gb);
    let rt_lite = explicit_rt_lite.unwrap_or(handheld);
    let (mut opts, mut applied) = build_opts_full(
        &file,
        &path,
        env,
        pc_opt,
        rage_tuning,
        rt_lite,
        turbo,
        handheld,
        ultra_light,
        pascal_4gb,
    );
    // Keep `settings::load` in sync with CLI `--console` and ensure `Xbox S` / `Xbox X`
    // soft defaults (`motion_blur = off`) apply even on a fresh `settings.ini` where
    // `performance_profile` is unset.
    if let Some(cli_choice) = cli_profile_choice() {
        if let Some(opt) = opts.iter_mut().find(|o| o.def.target == Target::PerformanceProfile)
            && opt.wanted != Some(cli_choice)
        {
            opt.soft_default = Some(cli_choice);
            if opt.env.is_none() {
                opt.wanted = None;
            }
            for o in &mut opts {
                if o.def.target != Target::PerformanceProfile {
                    o.soft_default = None;
                }
            }
            applied = apply_soft_defaults(
                &mut opts,
                pc_opt,
                rage_tuning,
                rt_lite,
                turbo,
                handheld,
                ultra_light,
                pascal_4gb,
            );
            // Re-apply explicit CLI choice table when `performance_profile` was unset in INI/env.
            if opt_profile_choice(&opts).is_none() {
                apply_console_soft_defaults(&mut opts, &mut applied, cli_choice, handheld, pascal_4gb);
            }
        }
    } else if opt_profile_choice(&opts).is_none()
        && !pc_opt
        && !rt_lite
        && !turbo
        && !ultra_light
        && !handheld
        && !pascal_4gb
    {
        let fallback_choice = match larp_gpu::console::current() {
            larp_gpu::console::Console::Low => 0,
            larp_gpu::console::Console::XboxS => 1,
            larp_gpu::console::Console::XboxX => 2,
        };
        apply_console_soft_defaults(&mut opts, &mut applied, fallback_choice, handheld, pascal_4gb);
    }
    if (pc_opt || turbo || handheld) && !rage_tuning {
        tracing::info!(
            "settings: pc-optimized RAGE soft defaults disabled by LARP_PC_OPT_RAGE_TUNING"
        );
    } else if !applied.pc_opt.is_empty() {
        tracing::info!(
            count = applied.pc_opt.len(),
            keys = %applied.pc_opt.join(", "),
            "settings: pc-optimized visual-safe RAGE soft defaults active"
        );
    }
    if rt_lite && !applied.rt_lite.is_empty() {
        tracing::info!(
            count = applied.rt_lite.len(),
            keys = %applied.rt_lite.join(", "),
            "settings: Hybrid RT Lite soft defaults active (RTGI kept on at low; secondary RT tuned)"
        );
    }
    if turbo && !applied.turbo.is_empty() {
        tracing::info!(
            count = applied.turbo.len(),
            keys = %applied.turbo.join(", "),
            "settings: Turbo / Max-FPS soft defaults active (imperceptible RAGE visual cuts; RTGI & post-FX preserved)"
        );
    } else if explicit_turbo == Some(false) && pc_opt {
        tracing::info!(
            "settings: Turbo / Max-FPS soft defaults disabled by LARP_TURBO (keeping Layer 1 pc-optimized)"
        );
    }
    if handheld && !applied.handheld.is_empty() {
        tracing::info!(
            count = applied.handheld.len(),
            keys = %applied.handheld.join(", "),
            "settings: Handheld 720p UMA soft defaults active (1280x720 + XeSS Performance + 2 levels down + RAGE handheld cuts; RTGI low preserved)"
        );
    }
    if !applied.ultra_light.is_empty() {
        tracing::info!(
            count = applied.ultra_light.len(),
            profile = larp_gpu::console::current().name(),
            keys = %applied.ultra_light.join(", "),
            "settings: profile RAGE soft defaults active"
        );
    }
    if pascal_4gb && !applied.pascal_4gb.is_empty() {
        tracing::info!(
            count = applied.pascal_4gb.len(),
            zero_dxr_gi = larp_gpu::console::is_zero_dxr_gi_fallback(),
            keys = %applied.pascal_4gb.join(", "),
            "settings: Pascal 4GB (PascalForge) soft defaults active (50% ped/traffic/LOD diet, FSR 3.1 540p/600p, 30 FPS cap, low volumetrics / 15 Hz throttle, RT off + Zero-DXR GI)"
        );
    }
    for o in &opts {
        ours(o.def.target, o.written());
    }
    let set: Vec<String> = opts
        .iter()
        .filter(|o| o.wanted.is_some())
        .map(|o| format!("{}={}", o.def.key, o.text(o.wanted)))
        .collect();
    let fixed: Vec<String> = opts
        .iter()
        .filter_map(|o| {
            o.env
                .as_ref()
                .map(|(t, _)| format!("{}={t} ({})", o.def.key, o.def.env.unwrap_or_default()))
        })
        .collect();
    println!(
        "settings       {}: {}{}",
        path.display(),
        if set.is_empty() {
            "every option at default (the title's own values)".to_owned()
        } else {
            format!(
                "{} of {} options set: {}",
                set.len(),
                opts.iter().filter(|o| !o.def.at_launch()).count(),
                set.join(", ")
            )
        },
        if fixed.is_empty() {
            String::new()
        } else {
            format!("; fixed by the environment: {}", fixed.join(", "))
        }
    );
    for o in opts.iter().filter(|o| matches!(o.def.target, Target::OutputSize { .. })) {
        let given = match (&o.env, o.running, o.soft_default) {
            (Some((_, v)), _, _) => format!("{} from {}", o.number(*v), o.def.env.unwrap_or_default()),
            (None, Some(i), _) => format!("{} from {}", o.def.choices[i].text, path.display()),
            (None, None, Some(i)) => format!("{} (profile default)", o.def.choices[i].text),
            (None, None, None) => "the title's own, its saved setting".to_owned(),
        };
        println!("resolution     the title's output size this run: {given}");
    }
    *state() = Some(State {
        path,
        file,
        opts,
        menu: menu::Menu::default(),
        manager: None,
        live: false,
        applied: false,
    });
}

/// The output size this run asks for (`LARP_RESOLUTION` env, else `settings.ini`);
/// `None` where the title keeps its own saved one. Known from [`load`] on.
pub fn output_size() -> Option<(u32, u32)> {
    let guard = state();
    let s = guard.as_ref()?;
    let o = s.opts.iter().find(|o| matches!(o.def.target, Target::OutputSize { .. }))?;
    o.written().map(size_of)
}

/// Whether this run keeps one of the title's screen effects (the variable's value, else the
/// file's at the start; kept at default and before the settings are loaded): for
/// `apps/larp`'s patch before the title runs.
pub fn screen_effect_kept(effect: ScreenEffect) -> bool {
    let guard = state();
    let Some(s) = guard.as_ref() else { return true };
    s.opts
        .iter()
        .find(|o| o.def.target == Target::ScreenEffect(effect))
        .and_then(Opt::written)
        .is_none_or(|v| v >= 0.5)
}

/// The title's settings manager is hooked: its apply always, its update's
/// condition if `live` (else every change waits for the next start).
pub fn hooked(manager: &'static SettingsManager, live: bool) {
    if let Some(s) = state().as_mut() {
        s.manager = Some(manager);
        s.live = live;
    }
    #[cfg(feature = "diagnostics")]
    if live {
        let _ = count::TABLE.set(manager);
        larp_gpu::on_report(count::report);
    }
}

/// Diagnostics: what the hooks of the manager's update and of its condition
/// saw since the last report, so a run's log says whether a change made in
/// the menu was given, held by a flag of the manager ([`asking`] gives
/// nothing while either is set), and committed by an update.
#[cfg(feature = "diagnostics")]
mod count {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    use larp_game::hooks::SettingsManager;

    /// The manager's offsets, read at every entry without the state's lock.
    pub(super) static TABLE: OnceLock<&'static SettingsManager> = OnceLock::new();
    /// Updates entered, and times the update's condition was asked.
    static CALLS: AtomicU64 = AtomicU64::new(0);
    static ASKED: AtomicU64 = AtomicU64::new(0);
    /// Of them, with the pending flag set and with the restart flag set at
    /// entry, whether or not a change of ours waited.
    static PENDING: AtomicU64 = AtomicU64::new(0);
    static RESTART: AtomicU64 = AtomicU64::new(0);
    /// Of them, with a change of ours waiting, and of those held by a flag.
    static WAITING: AtomicU64 = AtomicU64::new(0);
    static HELD: AtomicU64 = AtomicU64::new(0);
    /// Sets of ours given, and of those the title took as no change.
    static GIVEN: AtomicU64 = AtomicU64::new(0);
    static UNCHANGED: AtomicU64 = AtomicU64::new(0);

    /// At the update's entry.
    ///
    /// # Safety
    /// As [`super::updating`].
    pub(super) unsafe fn entered(manager: usize) {
        CALLS.fetch_add(1, Relaxed);
        let Some(m) = TABLE.get() else { return };
        // SAFETY: the manager's flag bytes (the caller; offsets of the table).
        let (pending, restart) = unsafe {
            (
                ((manager + m.pending_flag_at) as *const u8).read() != 0,
                ((manager + m.restart_flag_at) as *const u8).read() != 0,
            )
        };
        PENDING.fetch_add(u64::from(pending), Relaxed);
        RESTART.fetch_add(u64::from(restart), Relaxed);
    }

    pub(super) fn asked() {
        ASKED.fetch_add(1, Relaxed);
    }

    pub(super) fn waiting() {
        WAITING.fetch_add(1, Relaxed);
    }

    pub(super) fn held() {
        HELD.fetch_add(1, Relaxed);
    }

    pub(super) fn given(changed: bool) {
        GIVEN.fetch_add(1, Relaxed);
        UNCHANGED.fetch_add(u64::from(!changed), Relaxed);
    }

    /// The report's line: when the update ran or a change of ours waits.
    pub(super) fn report() {
        let take = |c: &AtomicU64| c.swap(0, Relaxed);
        let (calls, asked) = (take(&CALLS), take(&ASKED));
        let (pending, restart) = (take(&PENDING), take(&RESTART));
        let (waiting, held) = (take(&WAITING), take(&HELD));
        let (given, unchanged) = (take(&GIVEN), take(&UNCHANGED));
        let queued = super::QUEUED.load(Relaxed);
        if calls == 0 && given == 0 && !queued {
            return;
        }
        tracing::debug!(
            "settings manager's update since the last report: {calls} calls, at entry the pending flag set in \
             {pending} and the restart flag in {restart}; its condition asked {asked} times, {waiting} with a \
             change of ours waiting, {held} of them held by a flag; {given} sets given ({unchanged} taken as no \
             change); a change of ours waiting now: {}",
            if queued { "yes" } else { "no" }
        );
    }
}

/// Reads a field of a settings block.
///
/// # Safety
/// `block` must be a settings block of [`BLOCK_SIZE`] bytes.
unsafe fn read(block: *const u8, at: usize, kind: Kind) -> f64 {
    // SAFETY: inside the block, by the caller and the table.
    unsafe {
        let p = block.add(at);
        match kind {
            Kind::Bool => f64::from(p.read()),
            Kind::U32 => f64::from(p.cast::<u32>().read_unaligned()),
            Kind::I32 => f64::from(p.cast::<i32>().read_unaligned()),
            Kind::F32 => f64::from(p.cast::<f32>().read_unaligned()),
        }
    }
}

/// Writes a field of a settings block.
///
/// # Safety
/// As [`read`], and the block writable.
unsafe fn write(block: *mut u8, at: usize, kind: Kind, v: f64) {
    // SAFETY: inside the block, by the caller and the table.
    unsafe {
        let p = block.add(at);
        match kind {
            Kind::Bool => p.write(u8::from(v != 0.0)),
            Kind::U32 => p.cast::<u32>().write_unaligned(v as u32),
            Kind::I32 => p.cast::<i32>().write_unaligned(v as i32),
            Kind::F32 => p.cast::<f32>().write_unaligned(v as f32),
        }
    }
}

/// The value an option has in a settings block; `None` for one of the
/// layer's own options.
///
/// # Safety
/// As [`read`].
unsafe fn get(block: *const u8, target: Target) -> Option<f64> {
    // SAFETY: the caller's block; the offsets lie inside it (the table).
    unsafe {
        match target {
            Target::Field { at, kind } => Some(read(block, at, kind)),
            Target::OutputSize { width_at, height_at } => Some(size(
                read(block, width_at, Kind::U32) as u32,
                read(block, height_at, Kind::U32) as u32,
            )),
            Target::UpscalerScale
            | Target::Reflex
            | Target::Upscaler
            | Target::Sharpening
            | Target::Sharpener
            | Target::RayReconstruction
            | Target::FrameGeneration
            | Target::FrameGenerator
            | Target::TextureDetail
            | Target::FirstPerson
            | Target::ScreenEffect(_)
            | Target::DisplayMode
            | Target::Hdr
            | Target::DrawScale
            | Target::CrowdDensity
            | Target::TrafficDensity
            | Target::SkipIntro
            | Target::PerformanceProfile
            | Target::RainFix => None,
        }
    }
}

/// Puts an option's value into a settings block; nothing for one of the
/// layer's own options.
///
/// # Safety
/// As [`write`].
unsafe fn put(block: *mut u8, target: Target, v: f64) {
    // SAFETY: the caller's block; the offsets lie inside it (the table).
    unsafe {
        match target {
            Target::Field { at, kind } => write(block, at, kind, v),
            Target::OutputSize { width_at, height_at } => {
                let (w, h) = size_of(v);
                write(block, width_at, Kind::U32, f64::from(w));
                write(block, height_at, Kind::U32, f64::from(h));
            }
            Target::UpscalerScale
            | Target::Reflex
            | Target::Upscaler
            | Target::Sharpening
            | Target::Sharpener
            | Target::RayReconstruction
            | Target::FrameGeneration
            | Target::FrameGenerator
            | Target::TextureDetail
            | Target::FirstPerson
            | Target::ScreenEffect(_)
            | Target::DisplayMode
            | Target::Hdr
            | Target::DrawScale
            | Target::CrowdDensity
            | Target::TrafficDensity
            | Target::SkipIntro
            | Target::PerformanceProfile
            | Target::RainFix => {}
        }
    }
}

fn is_draw_scale_controlled(key: &str) -> bool {
    matches!(key, "lod_scale" | "grass_lod" | "small_cull_threshold")
}

fn draw_scale_value(opts: &[Opt]) -> Option<f64> {
    opts.iter()
        .find(|o| o.def.target == Target::DrawScale)
        .and_then(Opt::written)
}

/// Scales un-overridden draw-distance fields (`lod_scale`, `grass_lod`,
/// and inverse `small_cull_threshold` for `< 1.0`) from their captured base `o.title`,
/// or restores `o.title` when `scale` is `None`.
///
/// # Safety
/// `block` must be a writable settings block of [`BLOCK_SIZE`] bytes.
unsafe fn apply_draw_scale(block: *mut u8, opts: &[Opt], scale: Option<f64>) {
    let draw_scale_explicit = opts
        .iter()
        .find(|o| o.def.target == Target::DrawScale)
        .is_some_and(|o| o.env.is_some() || o.wanted.is_some());
    for o in opts {
        if !is_draw_scale_controlled(o.def.key) {
            continue;
        }
        // An explicit user `draw_scale` (env, ini, or menu) overrides profile
        // soft defaults on `lod_scale` / `grass_lod` / `small_cull_threshold`,
        // while yielding to explicit user overrides on those fields. A profile
        // soft-default `draw_scale` yields to profile soft defaults on those fields.
        let blocked = if draw_scale_explicit && scale.is_some() {
            o.env.is_some() || o.wanted.is_some()
        } else {
            o.written().is_some()
        };
        if blocked {
            continue;
        }
        let Some(base) = o.title else {
            continue;
        };
        let val = match scale {
            None => base,
            Some(s) => match o.def.key {
                "lod_scale" => {
                    if base > 0.0 {
                        (base * s).clamp(0.15, 4.0)
                    } else {
                        base
                    }
                }
                "grass_lod" => {
                    if base > 0.0 {
                        (base * s).clamp(0.10, 4.0)
                    } else {
                        base
                    }
                }
                "small_cull_threshold" => {
                    if s < 1.0 {
                        if base > 0.0 {
                            (base / s).min(4.0)
                        } else {
                            ((1.0 - s) * 2.5).clamp(0.0, 4.0)
                        }
                    } else {
                        base
                    }
                }
                _ => base,
            },
        };
        // SAFETY: `o.def.target` is a valid `Target::Field` within `BLOCK_SIZE` bytes of `block`.
        unsafe { put(block, o.def.target, val) };
    }
}

/// Writes all active option overrides (env, explicit user choice, or soft
/// default) into RAGE's `0x6F8` settings block, capturing the title's own
/// values on the first apply.
///
/// # Safety
/// `block` must be a writable settings block of [`BLOCK_SIZE`] bytes.
unsafe fn apply_opts_to_block(
    block: *mut u8,
    opts: &mut [Opt],
    first: bool,
    draw_scale: Option<f64>,
) -> Vec<String> {
    let mut ours = Vec::new();
    for o in opts {
        // SAFETY: the caller's block.
        let Some(was) = (unsafe { get(block, o.def.target) }) else {
            continue;
        };
        match o.written() {
            None => {
                if first
                    || o.title.is_none()
                    || !(draw_scale.is_some() && is_draw_scale_controlled(o.def.key))
                {
                    o.title = Some(was);
                }
            }
            Some(v) => {
                if first {
                    o.title = Some(was);
                }
                // SAFETY: as above, and writable (the caller).
                unsafe { put(block, o.def.target, v) };
                if first {
                    ours.push(format!(
                        "{} {} (the title's {})",
                        o.def.key,
                        o.number(v),
                        o.number(was)
                    ));
                }
                if o.def.env == Some("LARP_FRAME_RATE") && o.env.is_some() && was != v {
                    println!(
                        "frame rate     the title's settings held a cap of {was} frames a second: made {v} (LARP_FRAME_RATE)"
                    );
                }
            }
        }
    }
    ours
}

/// At the entry of `frame_settings_mgr_apply(manager, block, flag)`: our
/// values into `block`, which the title is about to make current; the
/// title's own values read from it first where ours are not in it.
///
/// # Safety
/// `block` must be the title's settings block, [`BLOCK_SIZE`] bytes,
/// writable, and not read by another thread meanwhile.
pub unsafe fn applying(block: *mut u8) {
    let mut guard = state();
    let Some(s) = guard.as_mut() else { return };
    let first = !s.applied;
    s.applied = true;
    let draw_scale = draw_scale_value(&s.opts);
    // SAFETY: `block` is writable (`BLOCK_SIZE` bytes) per caller contract.
    let mut ours = unsafe { apply_opts_to_block(block, &mut s.opts, first, draw_scale) };
    if let Some(scale) = draw_scale {
        // SAFETY: `block` is writable (`BLOCK_SIZE` bytes) per caller contract.
        unsafe { apply_draw_scale(block, &s.opts, Some(scale)) };
        if first {
            ours.push(format!("draw_scale {}%", (scale * 100.0).round() as u32));
        }
    }
    // SAFETY: the caller's block, writable.
    unsafe { ui_layout(block, first) };
    if first {
        println!(
            "settings       the title's first settings apply: {}",
            if ours.is_empty() {
                "nothing of ours in it".to_owned()
            } else {
                format!("ours put in: {}", ours.join(", "))
            }
        );
    }
}

/// The output this run's first settings apply made current.
struct RunOutput {
    /// The size the title makes its targets at, once (`(0, 0)` before it).
    size: (u32, u32),
    /// Whether that is the listed size put in place of one the title does
    /// not list ([`settle_output`]): kept so at every apply.
    fell_back: bool,
}

static RUN_OUTPUT: std::sync::Mutex<RunOutput> = std::sync::Mutex::new(RunOutput {
    size: (0, 0),
    fell_back: false,
});

/// The run's output size in `block` (its width and height at `at`): read at
/// the first apply into `run`. A size the title does not list (16:10: asked
/// for, or saved from a run that had `larp-ultrawide`'s any-resolution
/// patches) without such patches in (`patched`, asked then: none asked
/// for, or they declined) would leave the title on one of its own modes
/// while the budget was sized for this one, so the listed size inside it
/// takes its place; the budget follows (`ON_OUTPUT`). That stays so at every
/// later apply, which would otherwise put the environment's size back
/// (`applying`) for the next frame reset to build its targets at.
///
/// # Safety
/// `block` must be a writable settings block of [`BLOCK_SIZE`] bytes.
unsafe fn settle_output(
    block: *mut u8,
    (width_at, height_at): (usize, usize),
    first: bool,
    run: &mut RunOutput,
    patched: impl FnOnce() -> bool,
) {
    // SAFETY: inside the block (the table), by the caller.
    unsafe {
        if first {
            run.size = (
                read(block, width_at, Kind::U32) as u32,
                read(block, height_at, Kind::U32) as u32,
            );
            let (w, h) = run.size;
            if w != 0 && h != 0 && !larp_game::settings::title_lists(w, h) && !patched() {
                let (lw, lh) = listed_within(w, h);
                println!(
                    "ui layout      output {w}x{h} is not one of the title's sizes and no any-resolution patches are in (see the uw: lines): {lw}x{lh}"
                );
                run.size = (lw, lh);
                run.fell_back = true;
            }
        }
        if run.fell_back {
            write(block, width_at, Kind::U32, f64::from(run.size.0));
            write(block, height_at, Kind::U32, f64::from(run.size.1));
        }
    }
}

/// Called once with the run's output size at the first settings apply,
/// before the title makes its back buffers ([`on_output`]).
static ON_OUTPUT: std::sync::OnceLock<Box<dyn Fn(u32, u32) + Send + Sync>> = std::sync::OnceLock::new();

/// `f` is called once with the run's output size, at the title's first
/// settings apply: the size whichever way it was chosen (the environment,
/// or the title's own saved one), for what must be sized from it
/// before the title makes its back buffers (`apps/larp` hooks'
/// `backbuffer_budget`).
pub fn on_output(f: impl Fn(u32, u32) + Send + Sync + 'static) {
    let _ = ON_OUTPUT.set(Box::new(f));
}

/// Whether `larp-ultrawide`'s any-resolution patches are in the title this
/// run (`apps/larp` mods, before the title starts, give the question;
/// [`ui_layout`] asks it once, at the first settings apply): only then does
/// the title take an output size it does not list.
static ANY_SIZE: std::sync::OnceLock<Box<dyn Fn() -> bool + Send + Sync>> =
    std::sync::OnceLock::new();

/// Gives [`ANY_SIZE`]'s question: `patched` answers whether the
/// any-resolution patches are in, and from then on that they stay as they
/// are (`larp_ultrawide::settle`).
pub fn any_size_patches(patched: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = ANY_SIZE.set(Box::new(patched));
}

fn any_size() -> bool {
    ANY_SIZE.get().is_some_and(|patched| patched())
}

/// The largest of the title's own sizes inside `w` x `h` (the smallest of
/// them when none fits).
fn listed_within(w: u32, h: u32) -> (u32, u32) {
    larp_game::settings::TITLE_SIZES
        .iter()
        .copied()
        .filter(|&(lw, lh)| lw <= w && lh <= h)
        .max_by_key(|&(lw, lh)| u64::from(lw) * u64::from(lh))
        .unwrap_or((1280, 720))
}

/// Retail b99f876b: the UI plane (the video settings' `uiOverlay` +0x638 and
/// `uiResolution` +0x63C, +0x640). With it on, the title makes a second set
/// of back buffers at that size, draws its interface into it and hands both
/// planes over (`larp_gpu` planes stretches each over the window). With an
/// output other than 4K it is on at 4K, as the back-buffer budget sized for
/// that output expects (`apps/larp` hooks' `backbuffer_budget`), also for a
/// size the title does not list (16:10): `larp-ultrawide` reads this layer's
/// detour of the settings apply as a fork that forces 3840x2160 here, and
/// maps its UI from that size; at 4K it is
/// off, as the stock budget expects (a flag the title saved from a run at
/// another size would otherwise stay on). The size is the run's, from its
/// first apply: the title makes its back buffers once.
///
/// # Safety
/// `block` must be the title's settings block, writable.
unsafe fn ui_layout(block: *mut u8, first: bool) {
    let Some((width_at, height_at)) = SETTINGS.iter().find_map(|d| match d.target {
        Target::OutputSize { width_at, height_at } => Some((width_at, height_at)),
        _ => None,
    }) else {
        return;
    };
    let mut guard = RUN_OUTPUT.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: inside the block (the table), by the caller.
    unsafe {
        settle_output(block, (width_at, height_at), first, &mut guard, any_size);
        let run = &guard.size;
        if first {
            println!(
                "ui layout      output {}x{}; the title's UI plane as it came: on {}, {}x{}",
                run.0,
                run.1,
                read(block, 0x638, Kind::Bool),
                read(block, 0x63C, Kind::U32),
                read(block, 0x640, Kind::U32)
            );
            if let Some(f) = ON_OUTPUT.get() {
                f(run.0, run.1);
            }
        }
        match *run {
            (0, _) | (_, 0) => {}
            (3840, 2160) => write(block, 0x638, Kind::Bool, 0.0),
            _ => {
                write(block, 0x638, Kind::Bool, 1.0);
                write(block, 0x63C, Kind::U32, 3840.0);
                write(block, 0x640, Kind::U32, 2160.0);
            }
        }
    }
}

/// At the entry of `frame_settings_mgr_update(manager)`, in a diagnostics
/// build: counted.
///
/// # Safety
/// `manager` must be the title's settings manager.
#[cfg(feature = "diagnostics")]
pub unsafe fn updating(manager: usize) {
    // SAFETY: the caller's.
    unsafe { count::entered(manager) };
}

/// At the entry of `frame_settings_mgr_needs_update(manager)`: a change
/// waiting to take effect in this run goes to the manager's set in a copy
/// of its current block, unless the manager holds a pending or a
/// restart-pending block of its own (then at a later frame).
///
/// The place is the title's: the manager's update is a node of a job
/// graph the title begins every frame, and this function is the node's
/// condition. With the settings file idle and nothing pending it answers
/// no and the update is not entered, which is every frame of the world;
/// the update itself is no place to hand a change over. The condition is
/// asked every frame, after the frame before's run of the graph was waited
/// for and before this one's update can be queued, so the set races with
/// no update, and its answer then has the pending flag the set raised:
/// the update commits the change in the same frame. A change of the
/// restart list needs no update (`larp_game::settings::When::Reset`).
///
/// # Safety
/// `manager` must be the title's settings manager, at the entry of its
/// update's condition.
/// Minimum seconds between HyperDRS-driven `small_cull_threshold` updates.
/// Slow 10s hysteresis avoids frequent full settings-block commits during gameplay.
const DYNAMIC_CULL_COOLDOWN: std::time::Duration = std::time::Duration::from_secs(10);

/// Last applied HyperDRS gear for dynamic `small_cull_threshold` (`0 = Cruise`).
static LAST_DYNAMIC_CULL_GEAR: std::sync::atomic::AtomicU8 =
    std::sync::atomic::AtomicU8::new(0);
/// Last applied `small_cull_threshold` value bits (`u64::MAX` = none yet), used
/// to suppress redundant `frame_settings_mgr_apply` commits when the clamped
/// value did not actually change.
static LAST_DYNAMIC_CULL_VALUE_BITS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(u64::MAX);
static LAST_DYNAMIC_CULL_AT: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// Enables dummy live-hook and title values for the standalone UI viewer so
/// every setting row displays its live status and sample title value.
pub fn enable_preview_dummy() {
    let mut guard = state();
    let Some(s) = guard.as_mut() else { return };
    s.live = true;
    for opt in &mut s.opts {
        if opt.title.is_none() {
            opt.title = opt.def.choices.first().map(|c| c.value).or(Some(1.0));
        }
    }
}

/// Opt-in (`LARP_DYNAMIC_CULL=1`): kept OFF by default so live
/// `frame_settings_mgr_apply` commits never disturb active shadow/lighting state.
fn parse_dynamic_cull_env(raw: Option<&str>, _pc_optimized: bool) -> bool {
    matches!(
        raw.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "on" | "true" | "yes")
    )
}

fn dynamic_cull_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        parse_dynamic_cull_env(
            std::env::var("LARP_DYNAMIC_CULL").ok().as_deref(),
            true,
        )
    })
}

/// Computes the effective `small_cull_threshold` for a given baseline value and
/// live [`larp_gpu::drs::HyperGear`]. Clamped strictly to RAGE 9's valid
/// `0.0..=4.0` range so out-of-range values never disturb shadow/lighting state.
fn compute_dynamic_small_cull(base: f64, gear: larp_gpu::drs::HyperGear) -> f64 {
    let clamped_base = base.clamp(0.0, 4.0);
    match gear {
        larp_gpu::drs::HyperGear::Cruise => clamped_base,
        larp_gpu::drs::HyperGear::Relief => (clamped_base + 1.0).min(4.0),
        larp_gpu::drs::HyperGear::Overdrive => (clamped_base + 1.5).min(4.0),
    }
}

fn dynamic_cull_pending_gear() -> Option<larp_gpu::drs::HyperGear> {
    if !dynamic_cull_enabled() || !crate::mouselook::in_world() {
        return None;
    }
    let gear = larp_gpu::drs::current_gear();
    if gear as u8 == LAST_DYNAMIC_CULL_GEAR.load(Ordering::Relaxed) {
        return None;
    }
    let guard = LAST_DYNAMIC_CULL_AT.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_some_and(|at| at.elapsed() < DYNAMIC_CULL_COOLDOWN) {
        return None;
    }
    Some(gear)
}

pub unsafe fn asking(manager: usize) {
    #[cfg(feature = "diagnostics")]
    count::asked();
    let dynamic_gear = dynamic_cull_pending_gear();
    if !QUEUED.load(Ordering::Acquire) && dynamic_gear.is_none() {
        return;
    }
    #[cfg(feature = "diagnostics")]
    count::waiting();
    let mut guard = state();
    let Some(s) = guard.as_mut() else { return };
    let Some(m) = s.manager else { return };
    // SAFETY: the manager's flag bytes (the caller; offsets of the table).
    let busy = unsafe {
        ((manager + m.pending_flag_at) as *const u8).read() != 0
            || ((manager + m.restart_flag_at) as *const u8).read() != 0
    };
    if busy {
        #[cfg(feature = "diagnostics")]
        count::held();
        return;
    }
    // Aligned as the title's own blocks; a copy the title only reads.
    let mut copy = vec![0u128; BLOCK_SIZE.div_ceil(16)];
    let block = copy.as_mut_ptr().cast::<u8>();
    // SAFETY: the manager's current block, BLOCK_SIZE bytes; written only
    // on this thread (by the apply).
    unsafe {
        std::ptr::copy_nonoverlapping((manager + m.current_at) as *const u8, block, BLOCK_SIZE)
    };
    let mut given = Vec::new();
    let mut live_frame_rate: Option<Option<u32>> = None;
    let mut recalc_draw_scale = false;
    for o in &mut s.opts {
        let Some(pick) = o.queued.take() else {
            continue;
        };
        o.running = pick;
        if o.def.target == Target::DrawScale {
            recalc_draw_scale = true;
            given.push(format!(
                "draw_scale={}",
                pick.map_or("default", |i| o.def.choices[i].text)
            ));
        } else if o.def.target.in_block()
            && let Some(v) = pick
                .or(o.soft_default)
                .map(|i| o.def.choices[i].value)
                .or(o.title)
        {
            // SAFETY: our copy, BLOCK_SIZE bytes.
            unsafe { put(block, o.def.target, v) };
            given.push(format!("{}={}", o.def.key, o.number(v)));
            if o.def.key == "frame_rate" {
                live_frame_rate = Some(Some(v.round() as u32));
            }
            if is_draw_scale_controlled(o.def.key) && pick.is_none() {
                recalc_draw_scale = true;
            }
        } else if o.def.key == "frame_rate" {
            live_frame_rate = Some(None);
        }
    }
    if recalc_draw_scale {
        let scale = draw_scale_value(&s.opts);
        // SAFETY: our copy, BLOCK_SIZE bytes.
        unsafe { apply_draw_scale(block, &s.opts, scale) };
    }
    if let Some(gear) = dynamic_gear {
        if let Some(o) = s.opts.iter().find(|o| o.def.key == "small_cull_threshold")
            && o.env.is_none()
            && o.running.is_none()
            && let Some(base) = o
                .soft_default
                .map(|i| o.def.choices[i].value)
                .or(o.title)
        {
            let target_val = compute_dynamic_small_cull(base, gear);
            let target_bits = target_val.to_bits();
            if LAST_DYNAMIC_CULL_VALUE_BITS.swap(target_bits, Ordering::Relaxed) != target_bits {
                // SAFETY: our copy, BLOCK_SIZE bytes.
                unsafe { put(block, o.def.target, target_val) };
                given.push(format!("small_cull_threshold(drs)={target_val:.1}"));
            }
        }
        LAST_DYNAMIC_CULL_GEAR.store(gear as u8, Ordering::Relaxed);
        *LAST_DYNAMIC_CULL_AT.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(std::time::Instant::now());
    }
    QUEUED.store(false, Ordering::Release);
    drop(guard);
    if given.is_empty() {
        return;
    }
    if let Some(fps) = live_frame_rate {
        larp_gpu::frame::apply_live_fps(fps);
    }
    // SAFETY: the manager's vtable and its set slot (the table); the set
    // reads the copy (frame_settings_copy into its pending block) and does
    // not keep it.
    let changed = unsafe {
        let vtable = *(manager as *const usize);
        let set: extern "system" fn(usize, usize) -> u8 =
            std::mem::transmute(*((vtable + m.set_slot) as *const usize));
        set(manager, block as usize)
    };
    #[cfg(feature = "diagnostics")]
    count::given(changed & 1 != 0);
    println!(
        "settings       given at once to the title's settings manager ({}): {}{}",
        thread(),
        given.join(", "),
        if changed & 1 != 0 {
            ""
        } else {
            "; it took no change"
        }
    );
    drop(copy);
}

/// The calling thread, for the log.
fn thread() -> String {
    // SAFETY: a plain query.
    let id = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    format!("thread {id}")
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_output_settles_once_and_a_fallback_holds_at_later_applies() {
        let (width_at, height_at) = SETTINGS
            .iter()
            .find_map(|d| match d.target {
                Target::OutputSize {
                    width_at,
                    height_at,
                } => Some((width_at, height_at)),
                _ => None,
            })
            .unwrap();
        let mut block = vec![0u8; BLOCK_SIZE];
        let b = block.as_mut_ptr();
        let size = |b: *mut u8| unsafe {
            (
                read(b, width_at, Kind::U32) as u32,
                read(b, height_at, Kind::U32) as u32,
            )
        };
        let put = |b: *mut u8, (w, h): (u32, u32)| unsafe {
            write(b, width_at, Kind::U32, f64::from(w));
            write(b, height_at, Kind::U32, f64::from(h));
        };

        // 16:10 asked for, the patches declined: 2560x1440, and still at a
        // later apply that puts the environment's 2560x1600 back.
        let mut run = RunOutput {
            size: (0, 0),
            fell_back: false,
        };
        put(b, (2560, 1600));
        unsafe { settle_output(b, (width_at, height_at), true, &mut run, || false) };
        assert_eq!(
            (run.size, run.fell_back, size(b)),
            ((2560, 1440), true, (2560, 1440))
        );
        put(b, (2560, 1600));
        unsafe {
            settle_output(b, (width_at, height_at), false, &mut run, || {
                panic!("asked once")
            })
        };
        assert_eq!((run.size, size(b)), ((2560, 1440), (2560, 1440)));

        // The patches in: 16:10 stays.
        let mut run = RunOutput {
            size: (0, 0),
            fell_back: false,
        };
        put(b, (2560, 1600));
        unsafe { settle_output(b, (width_at, height_at), true, &mut run, || true) };
        assert_eq!(
            (run.size, run.fell_back, size(b)),
            ((2560, 1600), false, (2560, 1600))
        );

        // A listed size: the patches are not asked about.
        let mut run = RunOutput {
            size: (0, 0),
            fell_back: false,
        };
        put(b, (1920, 1080));
        unsafe {
            settle_output(b, (width_at, height_at), true, &mut run, || {
                panic!("not asked")
            })
        };
        assert_eq!(
            (run.size, run.fell_back, size(b)),
            ((1920, 1080), false, (1920, 1080))
        );
    }

    #[test]
    fn an_unlisted_size_without_the_patches_falls_back_to_the_listed_one_inside() {
        assert_eq!(listed_within(2560, 1600), (2560, 1440));
        assert_eq!(listed_within(3840, 2400), (3840, 2160));
        assert_eq!(listed_within(1920, 1200), (1920, 1080));
        assert_eq!(listed_within(1680, 1050), (1664, 936));
        assert_eq!(listed_within(1280, 800), (1280, 720));
        assert_eq!(listed_within(800, 600), (1280, 720));
    }

    static MENU_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn ray_reconstruction_changes_live_and_saves_from_picture_menu() {
        let _guard = MENU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let def = SETTINGS.iter().find(|setting| setting.target == Target::RayReconstruction).unwrap();
        let path = std::env::temp_dir().join(format!("larp-rr-menu-{}.ini", std::process::id()));
        let contents = "[picture]\nray_reconstruction = off\n";
        let off = parse(def, "off").unwrap();
        let on = parse(def, "on").unwrap();
        *state() = Some(State {
            path: path.clone(),
            file: file::File::parse(contents),
            opts: vec![Opt {
                def,
                wanted: off,
                running: off,
                soft_default: None,
                queued: None,
                title: None,
                env: None,
            }],
            menu: menu::Menu::default(),
            manager: None,
            live: false,
            applied: false,
        });
        ours(def.target, Some(0.0));

        let press = |action| {
            assert!(input(action, true));
            input(0, false);
        };
        press(TOGGLE);
        press(CONFIRM);
        press(RIGHT);
        press(CONFIRM);
        assert!(larp_gpu::rr::asked());
        assert_eq!(state().as_ref().unwrap().opts[0].running, on);
        assert!(std::fs::read_to_string(&path).unwrap().contains("ray_reconstruction = on"));

        press(CONFIRM);
        press(LEFT);
        press(CONFIRM);
        assert!(!larp_gpu::rr::asked());
        assert_eq!(state().as_ref().unwrap().opts[0].running, off);
        assert!(std::fs::read_to_string(&path).unwrap().contains("ray_reconstruction = off"));

        press(TOGGLE);
        *state() = None;
        larp_gpu::rr::ask(None);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn resolution_loads_from_ini_and_saves_from_f10_for_next_start() {
        let _guard = MENU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let ini = "[picture]\nresolution = 2560x1440\n";
        let f = file::File::parse(ini);
        let (opts, _) = build_opts(&f, Path::new("settings.ini"), |_| None, false, false, false, false, false);
        let res = opt_by_key(&opts, "resolution");
        assert_eq!(res.written().map(size_of), Some((2560, 1440)));

        // LARP_RESOLUTION environment variable still overrides settings.ini.
        let (opts_env, _) = build_opts(
            &f,
            Path::new("settings.ini"),
            |def| (def.key == "resolution").then(|| ("1920x1080".to_owned(), size(1920, 1080))),
            false,
            false,
            false,
            false,
            false,
        );
        assert_eq!(opt_by_key(&opts_env, "resolution").written().map(size_of), Some((1920, 1080)));

        // Changing resolution in F10 saves to settings.ini without mutating running or queuing mid-run.
        let def = SETTINGS.iter().find(|s| s.key == "resolution").unwrap();
        let path = std::env::temp_dir().join(format!("larp-res-menu-{}.ini", std::process::id()));
        let start = parse(def, "1920x1080").unwrap();
        let next_pick = parse(def, "1600x900").unwrap();
        *state() = Some(State {
            path: path.clone(),
            file: file::File::parse("[picture]\nresolution = 1920x1080\n"),
            opts: vec![Opt {
                def,
                wanted: start,
                running: start,
                soft_default: None,
                queued: None,
                title: Some(size(1920, 1080)),
                env: None,
            }],
            menu: menu::Menu::default(),
            manager: None,
            live: true,
            applied: true,
        });
        assert_eq!(output_size(), Some((1920, 1080)));

        let press = |action| {
            assert!(input(action, true));
            input(0, false);
        };
        press(TOGGLE);
        press(CONFIRM);
        // Step forward from 1920x1080 -> 1680x1050 -> 1664x936 -> 1600x900.
        press(RIGHT);
        press(RIGHT);
        press(RIGHT);
        press(CONFIRM);

        {
            let guard = state();
            let s = guard.as_ref().unwrap();
            assert_eq!(s.opts[0].wanted, next_pick);
            // Mid-run output stays untouched (When::Start) to preserve backbuffer budget.
            assert_eq!(s.opts[0].running, start);
            assert_eq!(s.opts[0].queued, None);
        }
        assert!(std::fs::read_to_string(&path).unwrap().contains("resolution = 1600x900"));

        press(TOGGLE);
        *state() = None;
        std::fs::remove_file(path).unwrap();
    }

    fn opt_by_key<'a>(opts: &'a [Opt], key: &str) -> &'a Opt {
        opts.iter().find(|o| o.def.key == key).unwrap_or_else(|| panic!("missing setting {key}"))
    }

    #[test]
    fn soft_default_tables_match_exact_game_settings_choices() {
        for &(key, value) in PC_OPT_SOFT_DEFAULTS
            .iter()
            .chain(RT_LITE_SOFT_DEFAULTS.iter())
            .chain(TURBO_SOFT_DEFAULTS.iter())
            .chain(HANDHELD_SOFT_DEFAULTS.iter())
            .chain(ULTRA_LIGHT_SOFT_DEFAULTS.iter())
            .chain(XBOX_S_SOFT_DEFAULTS.iter())
            .chain(XBOX_X_SOFT_DEFAULTS.iter())
            .chain(SWEET_SPOT_SOFT_DEFAULTS.iter())
            .chain(PASCAL_4GB_SOFT_DEFAULTS.iter())
        {
            let def = SETTINGS
                .iter()
                .find(|s| s.key == key)
                .unwrap_or_else(|| panic!("unknown soft-default key `{key}`"));
            let parsed = parse(def, value);
            assert!(
                matches!(parsed, Some(Some(_))),
                "soft-default `{key} = {value}` is not a valid choice in larp_game::settings"
            );
        }
    }

    #[test]
    fn pc_opt_soft_defaults_apply_when_unset_and_preserve_visual_settings() {
        let f = file::File::parse(&file::default_text());
        // Simulates pc-optimized with LARP_TURBO=0 (Layer 1 only).
        let (mut opts, applied) =
            build_opts(&f, Path::new("settings.ini"), |_| None, true, true, false, false, false);
        assert_eq!(applied.pc_opt.len(), PC_OPT_SOFT_DEFAULTS.len());
        assert!(applied.rt_lite.is_empty());
        assert!(applied.turbo.is_empty());

        // Layer 1 keys all take their visual-safe soft defaults.
        assert_eq!(opt_by_key(&opts, "vrs_enabled").written(), Some(1.0));
        assert_eq!(opt_by_key(&opts, "volumetrics_raymarch_resolution_unclamped").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "shadow_particle_shadows").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "rt_lod_light_shadows").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "max_tex_upgrades_per_frame").written(), Some(8.0));
        assert_eq!(opt_by_key(&opts, "lens_flares_screen_res_div_exponent").written(), Some(2.0));

        // Non-Turbo pc-optimized NEVER touches RTGI, primary RT shadows, Turbo cuts, or artistic screen effects.
        for untouched in [
            "global_illumination_quality",
            "rt_directional_shadows",
            "rt_local_shadows",
            "rt_dynamic_shadows",
            "tree_tessellation_enabled",
            "shadow_grass_shadows",
            "draw_scale",
            "depth_of_field",
            "vignette",
            "heat_haze",
            "timecycle_quality",
        ] {
            assert_eq!(
                opt_by_key(&opts, untouched).written(),
                None,
                "standard pc-optimized (LARP_TURBO=0) must not touch `{untouched}`"
            );
        }

        // Verify exact writes into RAGE's 0x6F8 settings block.
        let mut block = vec![0u8; BLOCK_SIZE];
        let b = block.as_mut_ptr();
        unsafe {
            write(b, 0x619, Kind::Bool, 0.0); // vrs_enabled
            write(b, 0x5e8, Kind::Bool, 1.0); // volumetrics_raymarch_resolution_unclamped
            write(b, 0x5a9, Kind::Bool, 1.0); // shadow_particle_shadows
            write(b, 0x590, Kind::Bool, 1.0); // rt_lod_light_shadows
            write(b, 0x560, Kind::I32, 20.0); // max_tex_upgrades_per_frame
            write(b, 0x568, Kind::I32, 0.0); // lens_flares_screen_res_div_exponent
            write(b, 0x4a8, Kind::I32, 2.0); // global_illumination_quality (high)
            apply_opts_to_block(b, &mut opts, true, None);
            assert_eq!(read(b, 0x619, Kind::Bool), 1.0);
            assert_eq!(read(b, 0x5e8, Kind::Bool), 0.0);
            assert_eq!(read(b, 0x5a9, Kind::Bool), 0.0);
            assert_eq!(read(b, 0x590, Kind::Bool), 0.0);
            assert_eq!(read(b, 0x560, Kind::I32), 8.0);
            assert_eq!(read(b, 0x568, Kind::I32), 2.0);
            assert_eq!(read(b, 0x4a8, Kind::I32), 2.0); // untouched!
        }
    }

    #[test]
    fn explicit_ini_and_env_values_always_override_soft_defaults() {
        let ini = "\
[picture]
draw_scale = 100%

[untested]
vrs_enabled = off
max_tex_upgrades_per_frame = 20
global_illumination_quality = high
rt_dynamic_shadows = on
water_reflection_res_x = 1024
tree_tessellation_enabled = on
volumetrics_quality = high
";
        let f = file::File::parse(ini);
        let (opts, applied) = build_opts(
            &f,
            Path::new("settings.ini"),
            |def| {
                // Simulate explicit env overrides winning over Layer 2 and Layer 3 soft defaults.
                match def.key {
                    "reflection_quality" => Some(("ultra".to_owned(), 3.0)),
                    "particle_quality" => Some(("high".to_owned(), 2.0)),
                    _ => None,
                }
            },
            true,
            true,
            true,
            true,
            false,
        );

        // User settings.ini overrides Layer 1, Layer 2, and Layer 3 soft defaults.
        assert_eq!(opt_by_key(&opts, "vrs_enabled").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "max_tex_upgrades_per_frame").written(), Some(20.0));
        assert_eq!(opt_by_key(&opts, "global_illumination_quality").written(), Some(2.0));
        assert_eq!(opt_by_key(&opts, "rt_dynamic_shadows").written(), Some(1.0));
        assert_eq!(opt_by_key(&opts, "water_reflection_res_x").written(), Some(1024.0));
        assert_eq!(opt_by_key(&opts, "draw_scale").written(), Some(1.0));
        assert_eq!(opt_by_key(&opts, "tree_tessellation_enabled").written(), Some(1.0));
        assert_eq!(opt_by_key(&opts, "volumetrics_quality").written(), Some(2.0));
        // Env overrides soft defaults.
        assert_eq!(opt_by_key(&opts, "reflection_quality").written(), Some(3.0));
        assert_eq!(opt_by_key(&opts, "particle_quality").written(), Some(2.0));
        // Unset keys still get their soft defaults across all 3 layers.
        assert_eq!(opt_by_key(&opts, "shadow_particle_shadows").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "bvh_quality").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "ssro_sample_count").written(), Some(4.0));
        assert_eq!(opt_by_key(&opts, "water_reflection_res_y").written(), Some(128.0));
        assert_eq!(opt_by_key(&opts, "vehicle_hd_count").written(), Some(3.0));
        assert_eq!(opt_by_key(&opts, "shadow_grass_shadows").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "hair_simulation_quality").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "deepsurface_quality").written(), Some(1.0));
        assert_eq!(opt_by_key(&opts, "imposter_quality").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "decal_quality").written(), Some(0.0));

        assert!(!applied.pc_opt.contains(&"vrs_enabled"));
        assert!(!applied.pc_opt.contains(&"max_tex_upgrades_per_frame"));
        assert!(!applied.rt_lite.contains(&"global_illumination_quality"));
        assert!(!applied.rt_lite.contains(&"reflection_quality"));
        assert!(!applied.turbo.contains(&"draw_scale"));
        assert!(!applied.turbo.contains(&"tree_tessellation_enabled"));
        assert!(!applied.turbo.contains(&"volumetrics_quality"));
        assert!(!applied.turbo.contains(&"particle_quality"));
    }

    #[test]
    fn rage_tuning_env_flag_disables_layer_1_cleanly() {
        for off_val in ["0", "off", "OFF", "false", "False", "no", " 0 "] {
            assert!(!pc_opt_rage_tuning_enabled(Some(off_val)), "expected disabled for {off_val:?}");
        }
        for on_val in [None, Some(""), Some("1"), Some("on"), Some("true")] {
            assert!(pc_opt_rage_tuning_enabled(on_val), "expected enabled for {on_val:?}");
        }

        let f = file::File::parse("");
        // Layer 1 disabled by LARP_PC_OPT_RAGE_TUNING=0 (with RT Lite and Turbo off).
        let (opts, applied) =
            build_opts(&f, Path::new("settings.ini"), |_| None, true, false, false, false, false);
        assert!(applied.pc_opt.is_empty());
        assert!(applied.rt_lite.is_empty());
        assert!(applied.turbo.is_empty());
        for &(key, _) in PC_OPT_SOFT_DEFAULTS {
            assert_eq!(opt_by_key(&opts, key).written(), None, "{key} should be untouched");
        }

        // Non-pc-optimized profile (Series X/S, Turbo off) also leaves Layer 1 inactive.
        let (opts_xsx, applied_xsx) =
            build_opts(&f, Path::new("settings.ini"), |_| None, false, true, false, false, false);
        assert!(applied_xsx.pc_opt.is_empty());
        assert!(applied_xsx.turbo.is_empty());
        for &(key, _) in PC_OPT_SOFT_DEFAULTS {
            assert_eq!(opt_by_key(&opts_xsx, key).written(), None, "{key} should be untouched on Series X");
        }
    }

    #[test]
    fn rt_lite_keeps_rtgi_low_and_applies_all_secondary_rt_fallbacks() {
        let f = file::File::parse(&file::default_text());
        let (mut opts, applied) =
            build_opts(&f, Path::new("settings.ini"), |_| None, true, true, true, false, false);
        assert_eq!(applied.rt_lite.len(), RT_LITE_SOFT_DEFAULTS.len());
        assert!(applied.turbo.is_empty());

        // RTGI stays ON at low (value 0.0, never disabled!).
        assert_eq!(opt_by_key(&opts, "global_illumination_quality").written(), Some(0.0));
        // Secondary RT fallbacks & budgets.
        assert_eq!(opt_by_key(&opts, "bvh_quality").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "rt_directional_shadows").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "rt_local_shadows").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "rt_lod_light_shadows").written(), Some(0.0));
        // Preserved untouched to prevent flickering black flecks on buildings.
        assert_eq!(opt_by_key(&opts, "rt_dynamic_shadows").written(), None);
        assert_eq!(opt_by_key(&opts, "reflection_quality").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "ssro_sample_count").written(), Some(2.0));
        assert_eq!(opt_by_key(&opts, "water_reflection_res_x").written(), Some(512.0));
        assert_eq!(opt_by_key(&opts, "water_reflection_res_y").written(), Some(256.0));
        assert_eq!(opt_by_key(&opts, "vehicle_hd_count").written(), Some(3.0));
        // Layer 1 defaults still apply underneath RT Lite.
        assert_eq!(opt_by_key(&opts, "vrs_enabled").written(), Some(1.0));
        assert_eq!(opt_by_key(&opts, "max_tex_upgrades_per_frame").written(), Some(8.0));

        // Verify block writes for RT Lite fields.
        let mut block = vec![0u8; BLOCK_SIZE];
        let b = block.as_mut_ptr();
        unsafe {
            write(b, 0x4a8, Kind::I32, 2.0); // global_illumination_quality
            write(b, 0x4f8, Kind::I32, 2.0); // bvh_quality
            write(b, 0x588, Kind::I32, 2.0); // rt_directional_shadows
            write(b, 0x58c, Kind::I32, 2.0); // rt_local_shadows
            write(b, 0x590, Kind::Bool, 1.0); // rt_lod_light_shadows
            write(b, 0x591, Kind::Bool, 1.0); // rt_dynamic_shadows
            write(b, 0x4c4, Kind::I32, 2.0); // reflection_quality
            write(b, 0x5b8, Kind::I32, 8.0); // ssro_sample_count
            write(b, 0x5f0, Kind::I32, 1024.0); // water_reflection_res_x
            write(b, 0x5f4, Kind::I32, 512.0); // water_reflection_res_y
            write(b, 0x5dc, Kind::I32, 8.0); // vehicle_hd_count
            apply_opts_to_block(b, &mut opts, true, None);
            assert_eq!(read(b, 0x4a8, Kind::I32), 0.0);
            assert_eq!(read(b, 0x4f8, Kind::I32), 0.0);
            assert_eq!(read(b, 0x588, Kind::I32), 0.0);
            assert_eq!(read(b, 0x58c, Kind::I32), 0.0);
            assert_eq!(read(b, 0x590, Kind::Bool), 0.0);
            assert_eq!(read(b, 0x591, Kind::Bool), 1.0);
            assert_eq!(read(b, 0x4c4, Kind::I32), 0.0);
            assert_eq!(read(b, 0x5b8, Kind::I32), 2.0);
            assert_eq!(read(b, 0x5f0, Kind::I32), 512.0);
            assert_eq!(read(b, 0x5f4, Kind::I32), 256.0);
            assert_eq!(read(b, 0x5dc, Kind::I32), 3.0);
        }
    }

    #[test]
    fn turbo_applies_layers_1_2_3_preserves_rtgi_and_postfx_and_scales_draw_distance() {
        let f = file::File::parse(&file::default_text());
        // Simulates default pc-optimized run (Turbo ON -> Layers 1 + 2 + 3).
        let (mut opts, applied) =
            build_opts(&f, Path::new("settings.ini"), |_| None, true, true, true, true, false);
        assert_eq!(applied.pc_opt.len(), PC_OPT_SOFT_DEFAULTS.len());
        assert_eq!(applied.rt_lite.len(), RT_LITE_SOFT_DEFAULTS.len());
        assert_eq!(applied.turbo.len(), TURBO_SOFT_DEFAULTS.len());

        // Layer 3 Turbo soft defaults (enforcing THINGS_THAT_DONT_WORK safe floors:
        // draw_scale = 100%, deepsurface_quality = medium, ssro_sample_count = 4,
        // shadow_alpha_shadow_quality = medium).
        assert_eq!(opt_by_key(&opts, "tree_tessellation_enabled").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "shadow_grass_shadows").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "shadow_alpha_shadow_quality").written(), Some(1.0));
        assert_eq!(opt_by_key(&opts, "ssro_sample_count").written(), Some(4.0));
        assert_eq!(opt_by_key(&opts, "draw_scale").written(), Some(1.0));
        assert_eq!(opt_by_key(&opts, "draw_scale").text(None), "default (100%)");
        assert_eq!(opt_by_key(&opts, "volumetrics_quality").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "hair_simulation_quality").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "deepsurface_quality").written(), Some(1.0));
        assert_eq!(opt_by_key(&opts, "imposter_quality").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "decal_quality").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "particle_quality").written(), Some(0.0));

        // Layer 2 RT Lite stays active underneath (RTGI stays ON at low = 0.0!).
        assert_eq!(opt_by_key(&opts, "global_illumination_quality").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "bvh_quality").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "rt_dynamic_shadows").written(), None);

        // Layer 1 pc-optimized stays active underneath.
        assert_eq!(opt_by_key(&opts, "vrs_enabled").written(), Some(1.0));
        assert_eq!(opt_by_key(&opts, "max_tex_upgrades_per_frame").written(), Some(8.0));

        // Turbo NEVER disables post-FX art direction or denoisers.
        for untouched in ["depth_of_field", "vignette", "aim_vignette", "dark_edges", "heat_haze", "timecycle_quality"] {
            assert_eq!(
                opt_by_key(&opts, untouched).written(),
                None,
                "Turbo must never disable `{untouched}`"
            );
        }

        // Verify block writes including draw_scale = 85% scaling lod_scale & grass_lod.
        let mut block = vec![0u8; BLOCK_SIZE];
        let b = block.as_mut_ptr();
        unsafe {
            write(b, 0x5cc, Kind::Bool, 1.0); // tree_tessellation_enabled
            write(b, 0x5a4, Kind::I32, 2.0); // shadow_grass_shadows
            write(b, 0x4d8, Kind::I32, 2.0); // volumetrics_quality
            write(b, 0x520, Kind::I32, 2.0); // hair_simulation_quality
            write(b, 0x508, Kind::I32, 2.0); // deepsurface_quality
            write(b, 0x5d0, Kind::I32, 2.0); // imposter_quality
            write(b, 0x500, Kind::I32, 2.0); // decal_quality
            write(b, 0x4c0, Kind::I32, 2.0); // particle_quality
            write(b, 0x524, Kind::F32, 1.0); // lod_scale
            write(b, 0x518, Kind::F32, 1.0); // grass_lod
            write(b, 0x55c, Kind::F32, 0.0); // small_cull_threshold
            let scale = draw_scale_value(&opts);
            assert_eq!(scale, Some(1.0));
            apply_opts_to_block(b, &mut opts, true, scale);
            apply_draw_scale(b, &opts, scale);
            assert_eq!(read(b, 0x5cc, Kind::Bool), 0.0);
            assert_eq!(read(b, 0x5a4, Kind::I32), 0.0);
            assert_eq!(read(b, 0x4d8, Kind::I32), 0.0);
            assert_eq!(read(b, 0x520, Kind::I32), 0.0);
            assert_eq!(read(b, 0x508, Kind::I32), 1.0);
            assert_eq!(read(b, 0x5d0, Kind::I32), 0.0);
            assert_eq!(read(b, 0x500, Kind::I32), 0.0);
            assert_eq!(read(b, 0x4c0, Kind::I32), 0.0);
            assert!((read(b, 0x524, Kind::F32) - 0.75).abs() < 1e-4);
            assert!((read(b, 0x518, Kind::F32) - 0.50).abs() < 1e-4);
            assert!((read(b, 0x55c, Kind::F32) - 2.0).abs() < 1e-4);
        }

        // Verify explicit LARP_DRAW_SCALE=85% env override wins over Turbo's 100% soft default.
        let (opts_env, applied_env) = build_opts(
            &f,
            Path::new("settings.ini"),
            |def| {
                if def.key == "draw_scale" {
                    Some(("85%".to_owned(), 0.85))
                } else {
                    None
                }
            },
            true,
            true,
            true,
            true,
            false,
        );
        assert_eq!(draw_scale_value(&opts_env), Some(0.85));
        assert!(!applied_env.turbo.contains(&"draw_scale"));
    }

    #[test]
    fn handheld_layer_4_applies_all_1080p_uma_defaults_inherits_rtgi_low_and_yields_to_overrides() {
        let f = file::File::parse(&file::default_text());
        // Simulates default `--console handheld` run (Layers 1 + 2 + 3 + 4).
        let (mut opts, applied) =
            build_opts(&f, Path::new("settings.ini"), |_| None, true, true, true, true, true);
        assert_eq!(applied.pc_opt.len(), PC_OPT_SOFT_DEFAULTS.len());
        assert_eq!(applied.rt_lite.len(), RT_LITE_SOFT_DEFAULTS.len());
        assert_eq!(applied.turbo.len(), TURBO_SOFT_DEFAULTS.len());
        assert_eq!(applied.handheld.len(), HANDHELD_SOFT_DEFAULTS.len());

        // Every single Layer 4 Handheld soft-default key and resolved value.
        assert_eq!(opt_by_key(&opts, "resolution").written().map(size_of), Some((1280, 720)));
        assert_eq!(opt_by_key(&opts, "resolution").text(None), "default (1280x720)");
        assert_eq!(opt_by_key(&opts, "upscaler").written(), Some(3.0));
        assert_eq!(opt_by_key(&opts, "upscaler").text(None), "default (xess)");
        assert_eq!(opt_by_key(&opts, "upscaler_mode").written(), Some(0.5));
        assert_eq!(opt_by_key(&opts, "upscaler_mode").text(None), "default (performance)");
        assert_eq!(opt_by_key(&opts, "frame_generator").written(), Some(2.0));
        assert_eq!(opt_by_key(&opts, "frame_generator").text(None), "default (fsr)");
        assert_eq!(opt_by_key(&opts, "frame_generation").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "frame_generation").text(None), "default (off)");
        assert_eq!(opt_by_key(&opts, "texture_detail").written(), Some(2.0));
        assert_eq!(opt_by_key(&opts, "texture_detail").text(None), "default (2 levels down)");
        assert_eq!(opt_by_key(&opts, "draw_scale").written(), Some(0.50));
        assert_eq!(opt_by_key(&opts, "draw_scale").text(None), "default (50%)");
        assert_eq!(opt_by_key(&opts, "crowd_density").written(), Some(0.40));
        assert_eq!(opt_by_key(&opts, "traffic_density").written(), Some(0.40));
        assert_eq!(opt_by_key(&opts, "water_reflection_res_x").written(), Some(256.0));
        assert_eq!(opt_by_key(&opts, "water_reflection_res_y").written(), Some(128.0));
        assert_eq!(opt_by_key(&opts, "vehicle_hd_count").written(), Some(1.0));
        assert_eq!(opt_by_key(&opts, "ssro_sample_count").written(), Some(4.0));
        assert_eq!(opt_by_key(&opts, "shadow_long_shadows").written(), Some(0.0));

        // Inherits Layer 2 Hybrid RT Lite (`global_illumination_quality = low` = 0.0 stays ON!)
        // and Layer 3 Turbo (`tree_tessellation_enabled = off`, `volumetrics_quality = low`, ...).
        assert_eq!(opt_by_key(&opts, "global_illumination_quality").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "bvh_quality").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "tree_tessellation_enabled").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "volumetrics_quality").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "vrs_enabled").written(), Some(1.0));

        // Verify RAGE 0x6F8 settings block writes for Handheld Layer 4 overrides.
        let mut block = vec![0u8; BLOCK_SIZE];
        let b = block.as_mut_ptr();
        unsafe {
            write(b, 0x654, Kind::U32, 3840.0); // width
            write(b, 0x658, Kind::U32, 2160.0); // height
            write(b, 0x5f0, Kind::I32, 1024.0); // water_reflection_res_x
            write(b, 0x5f4, Kind::I32, 512.0); // water_reflection_res_y
            write(b, 0x5dc, Kind::I32, 8.0); // vehicle_hd_count
            write(b, 0x5b8, Kind::I32, 8.0); // ssro_sample_count
            write(b, 0x5a8, Kind::Bool, 1.0); // shadow_long_shadows
            write(b, 0x4a8, Kind::I32, 2.0); // global_illumination_quality
            write(b, 0x524, Kind::F32, 1.0); // lod_scale
            write(b, 0x518, Kind::F32, 1.0); // grass_lod
            let scale = draw_scale_value(&opts);
            assert_eq!(scale, Some(0.50));
            apply_opts_to_block(b, &mut opts, true, scale);
            apply_draw_scale(b, &opts, scale);
            assert_eq!(read(b, 0x654, Kind::U32), 1280.0);
            assert_eq!(read(b, 0x658, Kind::U32), 720.0);
            assert_eq!(read(b, 0x5f0, Kind::I32), 256.0);
            assert_eq!(read(b, 0x5f4, Kind::I32), 128.0);
            assert_eq!(read(b, 0x5dc, Kind::I32), 1.0);
            assert_eq!(read(b, 0x5b8, Kind::I32), 4.0);
            assert_eq!(read(b, 0x5a8, Kind::Bool), 0.0);
            assert_eq!(read(b, 0x4a8, Kind::I32), 0.0);
            assert!((read(b, 0x524, Kind::F32) - 0.50).abs() < 1e-4);
            assert!((read(b, 0x518, Kind::F32) - 0.25).abs() < 1e-4);
            assert!((read(b, 0x55c, Kind::F32) - 4.0).abs() < 1e-4);
        }

        // Explicit user `settings.ini` and `LARP_*` env overrides strictly win over Layer 4 Handheld.
        let custom_ini = "\
[picture]
resolution = 1600x900
upscaler = fsr
upscaler_mode = balanced
frame_generator = fsr
frame_generation = off
texture_detail = 1 level down
draw_scale = 80%
crowd_density = 75%

[untested]
water_reflection_res_x = 1024
vehicle_hd_count = 4
shadow_long_shadows = on
";
        let custom_file = file::File::parse(custom_ini);
        let (opts_overridden, applied_overridden) = build_opts(
            &custom_file,
            Path::new("settings.ini"),
            |def| match def.key {
                "upscaler" => Some(("dlss".to_owned(), 1.0)),
                "traffic_density" => Some(("100%".to_owned(), 1.0)),
                _ => None,
            },
            true,
            true,
            true,
            true,
            true,
        );
        // Env wins over both settings.ini and Layer 4 Handheld.
        assert_eq!(opt_by_key(&opts_overridden, "upscaler").written(), Some(1.0));
        assert_eq!(opt_by_key(&opts_overridden, "traffic_density").written(), Some(1.0));
        // settings.ini wins over Layer 4 Handheld.
        assert_eq!(opt_by_key(&opts_overridden, "resolution").written().map(size_of), Some((1600, 900)));
        assert_eq!(opt_by_key(&opts_overridden, "upscaler_mode").written(), Some(0.58));
        assert_eq!(opt_by_key(&opts_overridden, "frame_generator").written(), Some(2.0));
        assert_eq!(opt_by_key(&opts_overridden, "frame_generation").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts_overridden, "texture_detail").written(), Some(1.0));
        assert_eq!(opt_by_key(&opts_overridden, "draw_scale").written(), Some(0.80));
        assert_eq!(opt_by_key(&opts_overridden, "crowd_density").written(), Some(0.75));
        assert_eq!(opt_by_key(&opts_overridden, "water_reflection_res_x").written(), Some(1024.0));
        assert_eq!(opt_by_key(&opts_overridden, "vehicle_hd_count").written(), Some(4.0));
        assert_eq!(opt_by_key(&opts_overridden, "shadow_long_shadows").written(), Some(1.0));
        // Un-overridden Layer 4 keys still apply.
        assert_eq!(opt_by_key(&opts_overridden, "water_reflection_res_y").written(), Some(128.0));
        assert_eq!(opt_by_key(&opts_overridden, "ssro_sample_count").written(), Some(4.0));
        assert_eq!(
            applied_overridden.handheld,
            vec![
                "small_cull_threshold",
                "lod_scale",
                "grass_lod",
                "directional_screen_space_shadow_quality",
                "world_height_shadow_quality",
                "water_reflection_ssr",
                "water_reflection_res_y",
            ]
        );
    }

    #[test]
    fn pascal_4gb_layer_5_applies_rage9_diet_and_yields_to_user_overrides() {
        let f = file::File::parse(&file::default_text());
        let (opts, applied) = build_opts_with_pascal(
            &f,
            Path::new("settings.ini"),
            |_| None,
            true,
            true,
            false,
            true,
            false,
            true,
        );
        assert_eq!(applied.pascal_4gb.len(), PASCAL_4GB_SOFT_DEFAULTS.len());
        assert_eq!(opt_by_key(&opts, "upscaler").written(), Some(2.0)); // fsr
        assert_eq!(opt_by_key(&opts, "upscaler_mode").written(), Some(0.5)); // performance (540p/600p)
        assert_eq!(opt_by_key(&opts, "frame_rate").written(), Some(30.0));
        assert_eq!(opt_by_key(&opts, "async_compute_enabled").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "vrs_enabled").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "draw_scale").written(), Some(0.3));
        assert_eq!(opt_by_key(&opts, "crowd_density").written(), Some(0.25));
        assert_eq!(opt_by_key(&opts, "traffic_density").written(), Some(0.25));
        assert_eq!(opt_by_key(&opts, "lod_scale").written(), Some(0.5));
        assert_eq!(opt_by_key(&opts, "motion_blur").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "depth_of_field").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "vignette").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "heat_haze").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "volumetrics_quality").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "rt_lod_light_shadows").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "rt_dynamic_shadows").written(), Some(0.0));

        // Explicit settings.ini (e.g. 40 FPS cap) strictly wins over Pascal 4GB Layer 5.
        let custom = file::File::parse("frame_rate = 40\ncrowd_density = 75%\n");
        let (opts_custom, applied_custom) = build_opts_with_pascal(
            &custom,
            Path::new("settings.ini"),
            |_| None,
            true,
            true,
            false,
            true,
            false,
            true,
        );
        assert_eq!(opt_by_key(&opts_custom, "frame_rate").written(), Some(40.0));
        assert_eq!(opt_by_key(&opts_custom, "crowd_density").written(), Some(0.75));
        assert!(!applied_custom.pascal_4gb.contains(&"frame_rate"));
        assert!(!applied_custom.pascal_4gb.contains(&"crowd_density"));
    }

    #[test]
    fn ultra_light_rtx_rage_diet_applies_and_keeps_hw_vrs_dlss_async_compute() {
        let f = file::File::parse(&file::default_text());
        let (opts, applied) = build_opts_full(
            &f,
            Path::new("settings.ini"),
            |_| None,
            true,
            true,
            false,
            true,
            false,
            true,
            false,
        );
        assert_eq!(applied.ultra_light.len(), ULTRA_LIGHT_SOFT_DEFAULTS.len());
        assert!(applied.pascal_4gb.is_empty());
        // Upscaler & frame_generator stay auto (None) so NVIDIA gets DLSS, AMD gets FSR, Intel gets XeSS.
        assert_eq!(opt_by_key(&opts, "upscaler").written(), None);
        assert_eq!(opt_by_key(&opts, "frame_generator").written(), None);
        assert_eq!(opt_by_key(&opts, "upscaler_mode").written(), Some(0.5)); // performance
        assert_eq!(opt_by_key(&opts, "vrs_enabled").written(), Some(1.0)); // Native RAGE VRS ON
        assert_eq!(opt_by_key(&opts, "async_compute_enabled").written(), Some(1.0)); // Async Compute ON
        assert_eq!(opt_by_key(&opts, "motion_blur").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "depth_of_field").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "rt_lod_light_shadows").written(), Some(0.0));
        assert_eq!(opt_by_key(&opts, "rt_dynamic_shadows").written(), Some(1.0));
        assert_eq!(opt_by_key(&opts, "global_illumination_quality").written(), Some(1.0)); // medium denoiser floor
        assert_eq!(opt_by_key(&opts, "ssro_sample_count").written(), Some(4.0)); // anti-jitter contact shadows
        assert_eq!(opt_by_key(&opts, "volumetrics_quality").written(), Some(0.0));
    }

    #[test]
    fn performance_profile_switches_between_low_xbox_s_and_xbox_x() {
        // Both `low` and legacy `low-end` resolve to Low (Xbox S).
        for low_ini in ["performance_profile = low\n", "performance_profile = low-end\n"] {
            let low = file::File::parse(low_ini);
            let (opts_low, _) = build_opts_full(&low, Path::new("settings.ini"), |_| None, true, true, true, true, false, true, false);
            assert_eq!(opt_by_key(&opts_low, "draw_scale").written(), Some(0.7));
            assert_eq!(opt_by_key(&opts_low, "small_cull_threshold").written(), Some(4.0));
            assert_eq!(opt_by_key(&opts_low, "crowd_density").written(), Some(0.5));
            assert_eq!(opt_by_key(&opts_low, "vrs_enabled").written(), Some(1.0));
            assert_eq!(opt_by_key(&opts_low, "global_illumination_quality").written(), Some(1.0));
            assert_eq!(opt_by_key(&opts_low, "bvh_quality").written(), Some(0.0));
            assert_eq!(opt_by_key(&opts_low, "rt_directional_shadows").written(), Some(0.0));
            assert_eq!(opt_by_key(&opts_low, "rt_local_shadows").written(), Some(0.0));
            assert_eq!(opt_by_key(&opts_low, "ssro_sample_count").written(), Some(4.0));
            assert_eq!(opt_by_key(&opts_low, "upscaler_sharpening").written(), Some(0.3));
            assert_eq!(opt_by_key(&opts_low, "local_shadow_quality").written(), Some(1.0));
            assert_eq!(opt_by_key(&opts_low, "water_simulation_quality").written(), Some(0.0));
            assert_eq!(opt_by_key(&opts_low, "damage_models_enabled").written(), Some(0.0));
            assert_eq!(opt_by_key(&opts_low, "decoration_resolution_shift").written(), Some(2.0));
            assert_eq!(opt_by_key(&opts_low, "vehicle_lod_bias").written(), Some(0.5));
            assert_eq!(opt_by_key(&opts_low, "rt_dynamic_shadows").written(), Some(1.0));
        }

        // `xbox-s` (and legacy `balanced`) use original Xbox Series S defaults (motion_blur=off only)
        // when `LARP_SWEET_SPOT` is off (default).
        for xs_ini in ["performance_profile = xbox-s\n", "performance_profile = balanced\n"] {
            let xs = file::File::parse(xs_ini);
            let (opts_xs, applied_xs) = build_opts_full(&xs, Path::new("settings.ini"), |_| None, true, true, true, true, false, true, false);
            assert!(applied_xs.pc_opt.is_empty());
            assert_eq!(applied_xs.ultra_light, vec!["motion_blur"]);
            assert_eq!(opt_by_key(&opts_xs, "motion_blur").written(), Some(0.0));
            assert_eq!(opt_by_key(&opts_xs, "draw_scale").written(), None);
            assert_eq!(opt_by_key(&opts_xs, "crowd_density").written(), None);
            assert_eq!(opt_by_key(&opts_xs, "global_illumination_quality").written(), None);
            assert_eq!(opt_by_key(&opts_xs, "bvh_quality").written(), None);
        }

        // `xbox-x` (and legacy `high`) use original Xbox Series X defaults (motion_blur=off only)
        // when `LARP_SWEET_SPOT` is off (default).
        for xx_ini in ["performance_profile = xbox-x\n", "performance_profile = high\n"] {
            let xx = file::File::parse(xx_ini);
            let (opts_xx, applied_xx) = build_opts_full(&xx, Path::new("settings.ini"), |_| None, true, true, true, true, false, true, false);
            assert!(applied_xx.pc_opt.is_empty());
            assert_eq!(applied_xx.ultra_light, vec!["motion_blur"]);
            assert_eq!(opt_by_key(&opts_xx, "motion_blur").written(), Some(0.0));
            assert_eq!(opt_by_key(&opts_xx, "draw_scale").written(), None);
            assert_eq!(opt_by_key(&opts_xx, "crowd_density").written(), None);
            assert_eq!(opt_by_key(&opts_xx, "global_illumination_quality").written(), None);
            assert_eq!(opt_by_key(&opts_xx, "bvh_quality").written(), None);
        }
    }

    #[test]
    fn live_profile_switch_queues_block_fields_and_respects_overrides() {
        let ini = file::File::parse("local_shadow_quality = ultra\n");
        let (opts, _) = build_opts(&ini, Path::new("settings.ini"), |_| None, true, false, false, false, false);
        let mut st = State {
            path: PathBuf::from("settings.ini"),
            file: ini,
            opts,
            menu: menu::Menu::default(),
            manager: None,
            live: true,
            applied: true,
        };
        QUEUED.store(false, Ordering::Release);

        // Switch live to Low (0): queues un-overridden profile fields, leaves explicit user override alone.
        let n_low = apply_profile_live(&mut st, 0);
        assert!(n_low > 0);
        assert!(QUEUED.load(Ordering::Acquire));
        assert!(opt_by_key(&st.opts, "local_shadow_quality").queued.is_none());
        let gi_low = opt_by_key(&st.opts, "global_illumination_quality");
        assert_eq!(gi_low.queued, Some(None));
        assert_eq!(gi_low.soft_default.map(|i| gi_low.def.choices[i].text), Some("medium"));

        // Switch live to Xbox Series S (1) or Xbox Series X (2): clears soft defaults to restore original console values.
        QUEUED.store(false, Ordering::Release);
        let n_xs = apply_profile_live(&mut st, 1);
        assert!(n_xs > 0);
        assert!(QUEUED.load(Ordering::Acquire));
        let gi_xs = opt_by_key(&st.opts, "global_illumination_quality");
        assert_eq!(gi_xs.queued, Some(None));
        assert_eq!(gi_xs.soft_default, None);

        QUEUED.store(false, Ordering::Release);
        let n_xx = apply_profile_live(&mut st, 2);
        assert!(n_xx > 0);
        assert!(QUEUED.load(Ordering::Acquire));
        let gi_xx = opt_by_key(&st.opts, "global_illumination_quality");
        assert_eq!(gi_xx.queued, Some(None));
        assert_eq!(gi_xx.soft_default, None);
        QUEUED.store(false, Ordering::Release);
    }

    #[test]
    fn hyper_drs_dynamic_small_cull_scales_and_clamps_safely() {
        use larp_gpu::drs::HyperGear;

        assert!(!parse_dynamic_cull_env(None, true));
        assert!(!parse_dynamic_cull_env(None, false));
        assert!(!parse_dynamic_cull_env(Some("0"), true));
        assert!(!parse_dynamic_cull_env(Some("off"), true));
        assert!(parse_dynamic_cull_env(Some("1"), false));

        assert_eq!(compute_dynamic_small_cull(2.0, HyperGear::Cruise), 2.0);
        assert_eq!(compute_dynamic_small_cull(2.0, HyperGear::Relief), 3.0);
        assert_eq!(compute_dynamic_small_cull(2.0, HyperGear::Overdrive), 3.5);
        // Caps stay strictly within RAGE 9's valid 0..=4 range even on high baselines.
        assert_eq!(compute_dynamic_small_cull(4.0, HyperGear::Relief), 4.0);
        assert_eq!(compute_dynamic_small_cull(4.5, HyperGear::Overdrive), 4.0);
    }
}
