//! RAGE 9 Engine Settings & Culling Surgery.
//!
//! Generates aggressively stripped RAGE 9 engine override parameters (ped/traffic
//! density, LOD bias, draw scale, small-feature pixel culling threshold, imposter
//! transition distances, shadow resolution caps, anisotropy cap, and RTGI clamp)
//! tailored per [`GpuTier`].

use crate::tiers::GpuTier;

/// Stripped RAGE 9 engine settings and culling overrides for a [`GpuTier`].
#[derive(Debug, Clone, PartialEq)]
pub struct RageSurgeryConfig {
    pub tier: GpuTier,
    /// Pedestrian population density multiplier (`0.0..=1.0`).
    pub ped_density: f32,
    /// Vehicle traffic density multiplier (`0.0..=1.0`).
    pub traffic_density: f32,
    /// Maximum unique vehicle archetypes resident simultaneously (saves VRAM).
    pub vehicle_variety_cap: u32,
    /// Positive LOD bias pushes meshes/textures to coarser LODs earlier.
    pub lod_bias: f32,
    /// Global world draw distance scale (`0.25..=1.0`).
    pub draw_distance_scale: f32,
    /// Minimum projected screen-space size (in pixels) before an object is culled.
    pub small_feature_cull_px: f32,
    /// Distance (meters) at which trees, props, and distant peds switch to imposters.
    pub imposter_distance_m: f32,
    /// Maximum shadow map resolution per cascade (pixels, power-of-two or multiple of 256).
    pub shadow_resolution_cap: u32,
    /// Active directional shadow cascade count (`1..=4`).
    pub shadow_cascade_count: u8,
    /// Maximum anisotropic texture filtering level (`1..=16`).
    pub anisotropy_cap: u8,
    /// Maximum ChronoRTGI trace distance in meters (`0.0` = Zero-DXR).
    pub rtgi_max_distance_m: f32,
    /// Disable dynamic cloth/cape/flag physics simulation.
    pub disable_cloth_sim: bool,
    /// Disable persistent dynamic decals (bullet holes, tire marks beyond near radius).
    pub disable_dynamic_decals: bool,
    /// Hard cap on simultaneous active local lights in the clustered light grid.
    pub max_active_lights: u32,
}

impl RageSurgeryConfig {
    /// Builds the super-lightweight RAGE 9 engine surgery config for `tier`.
    pub const fn for_tier(tier: GpuTier) -> Self {
        match tier {
            GpuTier::Pascal4Gb => Self {
                tier,
                ped_density: 0.25,
                traffic_density: 0.25,
                vehicle_variety_cap: 8,
                lod_bias: 1.5,
                draw_distance_scale: 0.45,
                small_feature_cull_px: 8.0,
                imposter_distance_m: 45.0,
                shadow_resolution_cap: 512,
                shadow_cascade_count: 2,
                anisotropy_cap: 4,
                rtgi_max_distance_m: 0.0,
                disable_cloth_sim: true,
                disable_dynamic_decals: true,
                max_active_lights: 16,
            },
            GpuTier::Rtx20Lite => Self {
                tier,
                ped_density: 0.45,
                traffic_density: 0.45,
                vehicle_variety_cap: 14,
                lod_bias: 1.0,
                draw_distance_scale: 0.60,
                small_feature_cull_px: 6.0,
                imposter_distance_m: 65.0,
                shadow_resolution_cap: 1024,
                shadow_cascade_count: 3,
                anisotropy_cap: 8,
                rtgi_max_distance_m: 90.0,
                disable_cloth_sim: true,
                disable_dynamic_decals: false,
                max_active_lights: 32,
            },
            GpuTier::Rtx30Lite => Self {
                tier,
                ped_density: 0.60,
                traffic_density: 0.60,
                vehicle_variety_cap: 20,
                lod_bias: 0.6,
                draw_distance_scale: 0.75,
                small_feature_cull_px: 4.5,
                imposter_distance_m: 85.0,
                shadow_resolution_cap: 1024,
                shadow_cascade_count: 3,
                anisotropy_cap: 8,
                rtgi_max_distance_m: 90.0,
                disable_cloth_sim: false,
                disable_dynamic_decals: false,
                max_active_lights: 48,
            },
            GpuTier::Rtx40Lite => Self {
                tier,
                ped_density: 0.75,
                traffic_density: 0.75,
                vehicle_variety_cap: 28,
                lod_bias: 0.3,
                draw_distance_scale: 0.85,
                small_feature_cull_px: 3.0,
                imposter_distance_m: 110.0,
                shadow_resolution_cap: 1536,
                shadow_cascade_count: 4,
                anisotropy_cap: 16,
                rtgi_max_distance_m: 90.0,
                disable_cloth_sim: false,
                disable_dynamic_decals: false,
                max_active_lights: 64,
            },
        }
    }

    /// Validates all fields are within safe RAGE 9 engine bounds.
    pub fn validate(&self) -> Result<(), &'static str> {
        if !(0.0..=1.0).contains(&self.ped_density) {
            return Err("ped_density must be in 0.0..=1.0");
        }
        if !(0.0..=1.0).contains(&self.traffic_density) {
            return Err("traffic_density must be in 0.0..=1.0");
        }
        if self.vehicle_variety_cap == 0 {
            return Err("vehicle_variety_cap must be >= 1");
        }
        if !(0.0..=4.0).contains(&self.lod_bias) {
            return Err("lod_bias must be in 0.0..=4.0");
        }
        if !(0.20..=1.0).contains(&self.draw_distance_scale) {
            return Err("draw_distance_scale must be in 0.20..=1.0");
        }
        if !(1.0..=32.0).contains(&self.small_feature_cull_px) {
            return Err("small_feature_cull_px must be in 1.0..=32.0");
        }
        if self.imposter_distance_m < 15.0 {
            return Err("imposter_distance_m must be >= 15.0");
        }
        if self.shadow_resolution_cap < 256 || self.shadow_resolution_cap > 4096 {
            return Err("shadow_resolution_cap must be in 256..=4096");
        }
        if !(1..=4).contains(&self.shadow_cascade_count) {
            return Err("shadow_cascade_count must be in 1..=4");
        }
        if !matches!(self.anisotropy_cap, 1 | 2 | 4 | 8 | 16) {
            return Err("anisotropy_cap must be a power of two in 1..=16");
        }
        if self.rtgi_max_distance_m < 0.0 || self.rtgi_max_distance_m > 250.0 {
            return Err("rtgi_max_distance_m must be in 0.0..=250.0");
        }
        if self.max_active_lights == 0 {
            return Err("max_active_lights must be >= 1");
        }
        Ok(())
    }

    /// Exports RAGE 9 engine cvar / settings key-value overrides ready for `larp-game`.
    pub fn to_rage_cvar_overrides(&self) -> Vec<(&'static str, String)> {
        vec![
            ("rage.diet.tier", self.tier.as_str().to_string()),
            ("rage.pop.pedDensity", format!("{:.2}", self.ped_density)),
            (
                "rage.pop.trafficDensity",
                format!("{:.2}", self.traffic_density),
            ),
            (
                "rage.pop.vehicleVarietyCap",
                self.vehicle_variety_cap.to_string(),
            ),
            ("rage.lod.bias", format!("{:.2}", self.lod_bias)),
            (
                "rage.cull.drawDistanceScale",
                format!("{:.2}", self.draw_distance_scale),
            ),
            (
                "rage.cull.smallFeaturePx",
                format!("{:.1}", self.small_feature_cull_px),
            ),
            (
                "rage.cull.imposterDistanceM",
                format!("{:.1}", self.imposter_distance_m),
            ),
            (
                "rage.shadow.maxResolution",
                self.shadow_resolution_cap.to_string(),
            ),
            (
                "rage.shadow.cascadeCount",
                self.shadow_cascade_count.to_string(),
            ),
            ("rage.tex.maxAnisotropy", self.anisotropy_cap.to_string()),
            (
                "rage.rtgi.maxDistanceM",
                format!("{:.1}", self.rtgi_max_distance_m),
            ),
            (
                "rage.phys.clothSim",
                if self.disable_cloth_sim { "0" } else { "1" }.to_string(),
            ),
            (
                "rage.fx.dynamicDecals",
                if self.disable_dynamic_decals {
                    "0"
                } else {
                    "1"
                }
                .to_string(),
            ),
            ("rage.light.maxActive", self.max_active_lights.to_string()),
            // Always strip heavy RAGE 9 features in diet mode.
            ("rage.volumetric.fog3d", "0".to_string()),
            ("rage.volumetric.clouds", "0".to_string()),
            ("rage.hair.strands", "0".to_string()),
            ("rage.surface.deepPom", "0".to_string()),
            ("rage.tessellation.terrain", "0".to_string()),
            ("rage.tessellation.trees", "0".to_string()),
            ("rage.grass.shadows", "0".to_string()),
            ("rage.water.caustics", "0".to_string()),
            ("rage.rt.shadows", "0".to_string()),
            ("rage.rt.reflections", "0".to_string()),
            ("rage.post.motionBlur", "0".to_string()),
            ("rage.post.depthOfField", "0".to_string()),
            ("rage.post.lensFlare", "0".to_string()),
            ("rage.post.chromaticAberration", "0".to_string()),
            ("rage.post.filmGrain", "0".to_string()),
        ]
    }
}
