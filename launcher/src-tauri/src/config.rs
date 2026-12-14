use std::{
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::settings::{self, DEFAULT, SETTINGS};

pub const GAME_EXE: &str = "game_scarlett_master.exe";
pub const THEME_TOKENS: &[&str] = &[
    "bg",
    "bg-elevated",
    "surface",
    "surface-hover",
    "border",
    "border-strong",
    "fg",
    "fg-muted",
    "fg-subtle",
    "accent",
    "accent-fg",
    "ok",
    "warn",
    "danger",
];

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Paths {
    pub game_dir: PathBuf,
    pub larp_exe: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub bindings: PathBuf,
    pub shader_replace: PathBuf,
    pub mods_dir: PathBuf,
}

fn deserialize_perf_overlay<'de, D>(deserializer: D) -> std::result::Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum PerfOverlayCompat {
        Bool(bool),
        Str(String),
    }

    Ok(match PerfOverlayCompat::deserialize(deserializer)? {
        PerfOverlayCompat::Bool(true) => "full".into(),
        PerfOverlayCompat::Bool(false) => "off".into(),
        PerfOverlayCompat::Str(s) => match s.to_ascii_lowercase().as_str() {
            "1" | "on" | "true" | "full" => "full".into(),
            "mini" | "small" | "simple" => "simple".into(),
            _ => "off".into(),
        },
    })
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LaunchOptions {
    pub console: String,
    pub resolution: String,
    pub skip_intro: bool,
    pub stream_budget: Option<u64>,
    pub card_budget: Option<u64>,
    pub kept_mips_mb: Option<u64>,
    pub ultimate_edition: bool,
    pub vice_city_pack: bool,
    pub dlss_preset: String,
    pub rr_preset: String,
    pub dlss_int8: String,
    pub antilag: String,
    pub rt: String,
    pub vrs: String,
    pub drs: String,
    pub hdr_paper_white: Option<u16>,
    pub rt_lite: bool,
    pub chrono_rt: bool,
    pub turbo: bool,
    pub handheld_mode: bool,
    pub pascal_mode: bool,
    pub mip_bias: Option<f32>,
    pub subrender_workers: u8,
    pub lazy_pipelines: bool,
    #[serde(deserialize_with = "deserialize_perf_overlay")]
    pub perf_overlay: String,
    pub hide_pipeline_banner: bool,
    pub auto_minimize: bool,
    pub game_language: String,
    pub ultrawide: bool,
    pub allow_tearing: bool,
    pub vsync: bool,
    pub async_compute: bool,
    pub weather_fix: bool,
    pub audio_lite: String,
    pub audio_buffer_ms: Option<u16>,
    pub cpu_cores: String,
    pub no_mods: bool,
    pub ds_triggers: bool,
    pub ds_trigger_strength: String,
    pub ds_lightbar: String,
    pub ds_haptics: bool,
    pub dstorage_cache_gb: Option<u64>,
    pub use_mfg_unlocker: bool,
    pub mfg_unlocker: PathBuf,
}

impl Default for LaunchOptions {
    fn default() -> Self {
        Self {
            console: "xbox-s".into(),
            resolution: DEFAULT.into(),
            skip_intro: true,
            stream_budget: None,
            card_budget: None,
            kept_mips_mb: None,
            ultimate_edition: false,
            vice_city_pack: false,
            dlss_preset: DEFAULT.into(),
            rr_preset: DEFAULT.into(),
            dlss_int8: "off".into(),
            antilag: "auto".into(),
            rt: "auto".into(),
            vrs: "auto".into(),
            drs: "auto".into(),
            hdr_paper_white: None,
            rt_lite: false,
            chrono_rt: false,
            turbo: false,
            handheld_mode: false,
            pascal_mode: false,
            mip_bias: None,
            subrender_workers: 0,
            lazy_pipelines: false,
            perf_overlay: "off".into(),
            hide_pipeline_banner: false,
            auto_minimize: false,
            game_language: "auto".into(),
            ultrawide: false,
            allow_tearing: true,
            vsync: false,
            async_compute: true,
            weather_fix: false,
            audio_lite: "auto".into(),
            audio_buffer_ms: None,
            cpu_cores: "fast".into(),
            no_mods: false,
            ds_triggers: true,
            ds_trigger_strength: "strong".into(),
            ds_lightbar: "dynamic".into(),
            ds_haptics: true,
            dstorage_cache_gb: None,
            use_mfg_unlocker: true,
            mfg_unlocker: PathBuf::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Theme {
    pub preset: String,
    pub colors: settings::Values,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            preset: "cekcok".into(),
            colors: Default::default(),
        }
    }
}

fn default_language() -> String {
    "en".into()
}

pub const SUPPORTED_LANGUAGES: &[&str] = &[
    "en", "zh-CN", "zh-TW", "es", "pt-BR", "fr", "de", "ru", "it", "pl", "tr", "ko",
];

pub const SUPPORTED_GAME_LANGUAGES: &[&str] = &[
    "auto", "en-US", "id-ID", "fr-FR", "de-DE", "it-IT", "es-ES", "es-MX", "pt-BR", "pt-PT",
    "ru-RU", "pl-PL", "ko-KR", "zh-CN", "zh-TW",
];

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Config {
    pub paths: Paths,
    pub launch: LaunchOptions,
    pub theme: Theme,
    #[serde(default = "default_language")]
    pub language: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            paths: Paths::default(),
            launch: LaunchOptions::default(),
            theme: Theme::default(),
            language: default_language(),
        }
    }
}

impl Config {
    pub fn initial(base: &Path) -> Self {
        let from_env = |key| {
            env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let cwd = env::current_dir().ok();
        let launcher = env::current_exe().ok();
        let beside = launcher.as_deref().and_then(Path::parent);
        let game_dir = from_env("LARP_GAME_DIR")
            .or_else(|| {
                [cwd.as_deref(), beside, beside.and_then(Path::parent)]
                    .into_iter()
                    .flatten()
                    .find(|dir| dir.join(GAME_EXE).is_file())
                    .map(Path::to_owned)
            })
            .unwrap_or_default();
        let larp_exe = [beside, cwd.as_deref(), Some(game_dir.as_path())]
            .into_iter()
            .flatten()
            .filter(|dir| !dir.as_os_str().is_empty())
            .flat_map(|dir| {
                [
                    dir.join("cekcokgg.exe"),
                    dir.join("bin").join("cekcokgg.exe"),
                    dir.join("vodka.exe"),
                    dir.join("bin").join("vodka.exe"),
                    dir.join("larp.exe"),
                    dir.join("bin").join("larp.exe"),
                ]
            })
            .find(|file| file.is_file())
            .unwrap_or_default();
        let bindings = from_env("LARP_MNK_BINDINGS").unwrap_or_else(|| {
            let file = game_dir.join("bindings.ini");
            if file.is_absolute() && file.is_file() {
                file
            } else {
                PathBuf::new()
            }
        });
        let data_dir = from_env("LARP_DATA_DIR").unwrap_or_else(|| {
            let packaged = game_dir.join("data");
            if packaged.is_absolute() && packaged.is_dir() {
                packaged
            } else {
                cekcokgg_storage("data").unwrap_or_else(|| base.join("data"))
            }
        });
        Self {
            paths: Paths {
                game_dir,
                larp_exe,
                data_dir,
                bindings,
                cache_dir: from_env("LARP_CACHE_DIR")
                    .or_else(|| cekcokgg_storage("cache"))
                    .unwrap_or_else(|| base.join("cache")),
                shader_replace: from_env("LARP_SHADER_REPLACE").unwrap_or_default(),
                mods_dir: from_env("LARP_MODS_DIR").unwrap_or_default(),
            },
            ..Self::default()
        }
    }

    pub fn load(base: &Path) -> Result<Self> {
        let path = base.join("launcher-config.json");
        match fs::read(&path) {
            Ok(bytes) => {
                let mut config: Self = serde_json::from_slice(&bytes)
                    .with_context(|| format!("Reading {}", path.display()))?;
                let beside = env::current_exe()
                    .ok()
                    .and_then(|exe| exe.parent().map(Path::to_owned));
                let mut dirty = migrate_core_exe(&mut config.paths, beside.as_deref());
                let clamped = normalize_subrender_workers(config.launch.subrender_workers);
                if clamped != config.launch.subrender_workers {
                    config.launch.subrender_workers = clamped;
                    dirty = true;
                }
                if !matches!(config.launch.rt.as_str(), "auto" | "hardware" | "off") {
                    config.launch.rt = "auto".into();
                    dirty = true;
                }
                if !SUPPORTED_LANGUAGES.contains(&config.language.as_str()) {
                    config.language = default_language();
                    dirty = true;
                }
                if !SUPPORTED_GAME_LANGUAGES.contains(&config.launch.game_language.as_str()) {
                    config.launch.game_language = "auto".into();
                    dirty = true;
                }
                if migrate_storage_dirs(&mut config.paths, base) {
                    dirty = true;
                }
                let normalized_console = match config.launch.console.as_str() {
                    "low-end" | "ultra-light" | "super-low" => Some("low"),
                    "handheld" => {
                        config.launch.handheld_mode = true;
                        Some("low")
                    }
                    "pascal-4gb" => {
                        config.launch.pascal_mode = true;
                        Some("low")
                    }
                    "balanced" | "pc-optimized" | "series-s" => Some("xbox-s"),
                    "high" | "series-x" => Some("xbox-x"),
                    _ => None,
                };
                if let Some(clean) = normalized_console {
                    config.launch.console = clean.into();
                    dirty = true;
                }
                if dirty {
                    let _ = config.save(base);
                }
                Ok(config)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::initial(base)),
            Err(error) => Err(error).with_context(|| format!("Opening {}", path.display())),
        }
    }

    pub fn save(&self, base: &Path) -> Result<()> {
        self.validate()?;
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        settings::atomic_write(&base.join("launcher-config.json"), &bytes)
    }

    pub fn validate(&self) -> Result<()> {
        let options = &self.launch;
        ensure!(
            matches!(
                options.console.as_str(),
                "low"
                    | "xbox-s"
                    | "xbox-x"
                    | "balanced"
                    | "high"
                    | "pascal-4gb"
                    | "handheld"
                    | "series-s"
            ),
            "Choose a console"
        );
        ensure!(
            options.resolution == DEFAULT
                || SETTINGS.iter().any(|def| {
                    def.key == "resolution"
                        && def
                            .choices
                            .iter()
                            .any(|choice| choice.text == options.resolution)
                }),
            "Choose a supported resolution"
        );
        ensure!(
            matches!(
                options.dlss_preset.as_str(),
                "default" | "O" | "N" | "M" | "L" | "K" | "J" | "E" | "D" | "C" | "B" | "A"
            ),
            "Choose a supported DLSS preset"
        );
        ensure!(
            matches!(
                options.rr_preset.as_str(),
                "default" | "M" | "L" | "K" | "J" | "G" | "F" | "E" | "D" | "C" | "B" | "A"
            ),
            "Choose a supported Ray Reconstruction preset"
        );
        ensure!(
            matches!(
                options.dlss_int8.as_str(),
                "off"
                    | "auto-precision"
                    | "auto-performance"
                    | "m-int8"
                    | "m-perf"
                    | "l-int8"
                    | "l-perf"
            ),
            "Choose a supported DLSS INT8 mode"
        );
        ensure!(
            matches!(options.antilag.as_str(), "auto" | "on" | "off"),
            "Choose a supported Anti-Lag 2 mode"
        );
        ensure!(
            matches!(options.rt.as_str(), "auto" | "hardware" | "off"),
            "Choose a ray tracing mode"
        );
        ensure!(
            matches!(
                options.vrs.as_str(),
                "auto" | "foveated-aggressive" | "foveated" | "on" | "off"
            ),
            "Choose a supported VRS mode"
        );
        ensure!(
            matches!(options.drs.as_str(), "auto" | "off" | "30" | "40" | "60"),
            "Choose a supported Dynamic Resolution mode"
        );
        ensure!(
            options
                .hdr_paper_white
                .is_none_or(|nits| (80..=500).contains(&nits)),
            "HDR paper white must be between 80 and 500 nits"
        );
        ensure!(
            matches!(options.perf_overlay.as_str(), "off" | "simple" | "full"),
            "Choose a supported performance overlay mode"
        );
        ensure!(
            matches!(options.audio_lite.as_str(), "auto" | "on" | "off"),
            "Choose a supported Audio Lite mode"
        );
        ensure!(
            options.audio_buffer_ms.is_none_or(|ms| ms <= 500),
            "Audio buffer must be between 0 and 500 ms"
        );
        ensure!(
            matches!(options.cpu_cores.as_str(), "fast" | "title" | "free"),
            "Choose a supported CPU core affinity mode"
        );
        ensure!(
            matches!(
                options.ds_trigger_strength.as_str(),
                "strong" | "medium" | "weak" | "off"
            ),
            "Choose a supported DualSense trigger strength"
        );
        ensure!(
            matches!(
                options.ds_lightbar.as_str(),
                "dynamic" | "off" | "blue" | "red" | "amber" | "magenta" | "white"
            ),
            "Choose a supported DualSense light bar mode"
        );
        ensure!(
            options.kept_mips_mb.is_none_or(|mb| mb >= 1),
            "Texture retention cache budget must be at least 1 MiB"
        );
        ensure!(
            SUPPORTED_LANGUAGES.contains(&self.language.as_str()),
            "Choose a supported launcher language"
        );
        ensure!(
            SUPPORTED_GAME_LANGUAGES.contains(&options.game_language.as_str()),
            "Choose a supported game language"
        );
        ensure!(
            options.mip_bias.is_none_or(f32::is_finite),
            "Mip bias must be a finite number"
        );
        ensure!(
            options.subrender_workers == 0 || (5..=8).contains(&options.subrender_workers),
            "Subrender workers must be Auto (0) or between 5 and 8"
        );
        for (label, value) in [
            ("Stream budget", options.stream_budget),
            ("Card budget", options.card_budget),
        ] {
            ensure!(
                value.is_none_or(|amount| (1..=(u64::MAX >> 20)).contains(&amount)),
                "{label} must be a positive number of MB"
            );
        }
        ensure!(
            options
                .dstorage_cache_gb
                .is_none_or(|amount| amount <= (u64::MAX >> 30)),
            "DirectStorage cache cap is too large"
        );
        ensure!(
            matches!(
                self.theme.preset.as_str(),
                "cekcok" | "vice" | "ember" | "obsidian" | "paper" | "zinc" | "chalk"
            ),
            "Unknown theme"
        );
        for (key, value) in &self.theme.colors {
            let digits = value.strip_prefix('#').unwrap_or("");
            ensure!(
                THEME_TOKENS.contains(&key.as_str())
                    && digits.len() == 6
                    && digits.bytes().all(|digit| digit.is_ascii_hexdigit()),
                "Invalid theme color {key}"
            );
        }
        Ok(())
    }
}

fn normalize_subrender_workers(workers: u8) -> u8 {
    if workers == 0 {
        0
    } else {
        workers.clamp(5, 8)
    }
}

pub fn absolute(path: &Path) -> Result<PathBuf> {
    ensure!(path.is_absolute(), "Choose an absolute path");
    // Keep the user-facing Windows path syntax for arguments and environment variables.
    Ok(path.to_owned())
}

fn is_in_source_tree(path: &Path) -> bool {
    path.ancestors().any(|dir| dir.join(".larp-root").is_file())
}

pub fn writable_dir(path: &Path) -> Result<PathBuf> {
    let path = absolute(path)?;
    let parent = path
        .ancestors()
        .find(|dir| dir.exists())
        .context("This drive does not exist")?;
    let resolved = parent.canonicalize()?;
    ensure!(resolved.is_dir(), "{} is a file", parent.display());
    ensure!(
        !is_in_source_tree(&resolved),
        "Choose a folder outside the LARP source tree"
    );
    Ok(path)
}

/// `%LOCALAPPDATA%\cekcokgg\<leaf>`: the same storage the core
/// (`larp-core::config`) defaults to, so saves live in one place.
fn cekcokgg_storage(leaf: &str) -> Option<PathBuf> {
    env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(|local| PathBuf::from(local).join("cekcokgg").join(leaf))
}

/// Moves a stored data/cache folder that still points at the launcher's old
/// default (`<launcher base>\data|cache`) or LarpCity's `%LOCALAPPDATA%\larp`
/// over to `%LOCALAPPDATA%\cekcokgg`. Custom folders are left alone.
fn migrate_storage_dirs(paths: &mut Paths, base: &Path) -> bool {
    let legacy_root = env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("larp"));
    let mut changed = false;
    for (dir, leaf) in [(&mut paths.data_dir, "data"), (&mut paths.cache_dir, "cache")] {
        let is_legacy = dir.as_os_str().is_empty()
            || dir.as_path() == base.join(leaf)
            || legacy_root.as_ref().is_some_and(|r| dir.as_path() == r.join(leaf));
        if is_legacy && let Some(new) = cekcokgg_storage(leaf) && *dir != new {
            *dir = new;
            changed = true;
        }
    }
    changed
}

pub fn data_dir(path: &Path) -> Result<PathBuf> {
    let dir = writable_dir(path)?;
    writable_dir(&dir.join("7952987A"))?;
    Ok(dir)
}

pub fn is_launcher_exe(path: &Path) -> bool {
    let by_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| {
            n.eq_ignore_ascii_case("cekcokgg-launcher.exe")
                || n.eq_ignore_ascii_case("vodka-launcher.exe")
                || n.eq_ignore_ascii_case("larp-launcher.exe")
        });
    if by_name {
        return true;
    }
    if let (Ok(given), Ok(current)) = (path.canonicalize(), std::env::current_exe().and_then(|p| p.canonicalize())) {
        return given == current;
    }
    false
}

pub fn validate_path(key: &str, path: &Path) -> Result<()> {
    match key {
        "gameDir" => {
            ensure!(
                absolute(path)?.join(GAME_EXE).is_file(),
                "Select the folder containing {GAME_EXE}"
            );
        }
        "larpExe" => {
            ensure!(
                absolute(path)?.is_file()
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
                "Select the cekcokGG executable (cekcokgg.exe)"
            );
            ensure!(
                !is_launcher_exe(path),
                "That is the launcher itself (cekcokgg-launcher.exe). Select cekcokgg.exe instead."
            );
        }
        "dataDir" => {
            data_dir(path)?;
        }
        "cacheDir" => {
            writable_dir(path)?;
        }
        "shaderReplace" => {
            ensure!(
                path.as_os_str().is_empty() || absolute(path)?.is_dir(),
                "Select a shader replacement folder"
            );
        }
        "modsDir" => {
            ensure!(
                path.as_os_str().is_empty() || absolute(path)?.is_dir(),
                "Select a mods folder"
            );
        }
        "bindings" | "mfgUnlocker" => {
            let ext = if key == "bindings" { "ini" } else { "dll" };
            ensure!(
                path.as_os_str().is_empty()
                    || (absolute(path)?.is_file()
                        && path
                            .extension()
                            .is_some_and(|given| given.eq_ignore_ascii_case(ext))),
                "Select an existing .{ext} file"
            );
        }
        _ => anyhow::bail!("Unknown path field"),
    }
    Ok(())
}

pub fn migrate_core_exe(paths: &mut Paths, beside: Option<&Path>) -> bool {
    let is_legacy_name = paths
        .larp_exe
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("larp.exe") || n.eq_ignore_ascii_case("vodka.exe"));
    if is_legacy_name
        && let Some(parent) = paths.larp_exe.parent()
    {
        let sibling = parent.join("cekcokgg.exe");
        if sibling.is_file() {
            paths.larp_exe = sibling;
            return true;
        }
    }
    if (paths.larp_exe.as_os_str().is_empty() || !paths.larp_exe.is_file())
        && let Some(dir) = beside
    {
        let beside_core = dir.join("cekcokgg.exe");
        if beside_core.is_file() {
            paths.larp_exe = beside_core;
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dlss_int8_defaults_to_off_and_validates_modes() {
        let mut config: Config =
            serde_json::from_str(r#"{"launch": {"dlssPreset": "K"}}"#).unwrap();
        assert_eq!(config.launch.dlss_int8, "off");
        for mode in [
            "off",
            "auto-precision",
            "auto-performance",
            "m-int8",
            "m-perf",
            "l-int8",
            "l-perf",
        ] {
            config.launch.dlss_int8 = mode.into();
            config.validate().unwrap();
        }
        config.launch.dlss_int8 = "unsupported".into();
        assert_eq!(
            config.validate().unwrap_err().to_string(),
            "Choose a supported DLSS INT8 mode"
        );
    }

    #[test]
    fn preserves_valid_rt_modes_and_migrates_invalid_to_auto() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("launcher-config.json"),
            r#"{"launch": {"rt": "off"}}"#,
        )
        .unwrap();
        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded.launch.rt, "off");

        fs::write(
            dir.path().join("launcher-config.json"),
            r#"{"launch": {"rt": "bogus"}}"#,
        )
        .unwrap();
        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded.launch.rt, "auto");
    }

    #[test]
    fn perf_overlay_deserializes_legacy_bool_and_modes() {
        let on: Config = serde_json::from_str(r#"{"launch": {"perfOverlay": true}}"#).unwrap();
        assert_eq!(on.launch.perf_overlay, "full");
        let off: Config = serde_json::from_str(r#"{"launch": {"perfOverlay": false}}"#).unwrap();
        assert_eq!(off.launch.perf_overlay, "off");
        let simple: Config =
            serde_json::from_str(r#"{"launch": {"perfOverlay": "simple"}}"#).unwrap();
        assert_eq!(simple.launch.perf_overlay, "simple");
        simple.validate().unwrap();
    }

    #[test]
    fn migrates_legacy_core_exes_to_cekcokgg_exe() {
        let dir = tempfile::tempdir().unwrap();
        let legacy_larp = dir.path().join("larp.exe");
        let legacy_vodka = dir.path().join("vodka.exe");
        let cekcok = dir.path().join("cekcokgg.exe");
        fs::write(&legacy_larp, b"old-larp").unwrap();
        fs::write(&legacy_vodka, b"old-vodka").unwrap();
        fs::write(&cekcok, b"new").unwrap();

        for legacy in [legacy_larp, legacy_vodka] {
            let mut paths = Paths {
                larp_exe: legacy,
                ..Paths::default()
            };
            assert!(migrate_core_exe(&mut paths, None));
            assert_eq!(paths.larp_exe, cekcok);
        }
    }

    #[test]
    fn config_round_trips_paths_launch_and_palette() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::initial(dir.path());
        config.launch.resolution = "2560x1440".into();
        config.launch.card_budget = Some(6144);
        config.theme.preset = "paper".into();
        config
            .theme
            .colors
            .insert("accent".into(), "#333333".into());
        config.save(dir.path()).unwrap();
        assert_eq!(Config::load(dir.path()).unwrap(), config);
        config
            .theme
            .colors
            .insert("accent".into(), "#xyzxyz".into());
        assert!(config.save(dir.path()).is_err());
        assert_eq!(
            Config::load(dir.path()).unwrap().theme.colors["accent"],
            "#333333"
        );
    }

    #[test]
    fn defaults_and_validates_pc_optimized_and_auto_workers() {
        let mut config = Config::default();
        assert_eq!(config.launch.console, "xbox-s");
        assert_eq!(config.launch.subrender_workers, 0);
        assert!(!config.launch.chrono_rt);
        config.validate().unwrap();

        for profile in [
            "low",
            "xbox-s",
            "xbox-x",
            "balanced",
            "high",
            "pascal-4gb",
            "handheld",
            "series-s",
        ] {
            config.launch.console = profile.into();
            config.validate().unwrap();
        }
        config.launch.console = "invalid".into();
        assert_eq!(
            config.validate().unwrap_err().to_string(),
            "Choose a console"
        );
        config.launch.console = "xbox-s".into();

        for workers in [0, 5, 6, 7, 8] {
            config.launch.subrender_workers = workers;
            config.validate().unwrap();
        }
        for bad in [1, 4, 9] {
            config.launch.subrender_workers = bad;
            assert!(config.validate().is_err());
        }
    }

    #[test]
    fn load_preserves_auto_workers_and_clamps_nonzero_range() {
        let dir = tempfile::tempdir().unwrap();

        fs::write(
            dir.path().join("launcher-config.json"),
            r#"{"launch": {"console": "pc-optimized", "subrenderWorkers": 0}}"#,
        )
        .unwrap();
        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded.launch.console, "xbox-s");
        assert_eq!(loaded.launch.subrender_workers, 0);

        fs::write(
            dir.path().join("launcher-config.json"),
            r#"{"launch": {"subrenderWorkers": 3}}"#,
        )
        .unwrap();
        assert_eq!(Config::load(dir.path()).unwrap().launch.subrender_workers, 5);

        fs::write(
            dir.path().join("launcher-config.json"),
            r#"{"launch": {"subrenderWorkers": 16}}"#,
        )
        .unwrap();
        assert_eq!(Config::load(dir.path()).unwrap().launch.subrender_workers, 8);
    }

    #[test]
    fn vrs_and_rt_lite_default_and_validate() {
        let mut config: Config = serde_json::from_str(r#"{"launch": {}}"#).unwrap();
        assert_eq!(config.launch.vrs, "auto");
        assert!(!config.launch.rt_lite);
        assert!(!config.launch.turbo);
        config.validate().unwrap();

        for mode in ["auto", "foveated-aggressive", "foveated", "on", "off"] {
            config.launch.vrs = mode.into();
            config.launch.rt_lite = true;
            config.launch.turbo = true;
            config.validate().unwrap();
        }
        config.launch.vrs = "ultra".into();
        assert_eq!(
            config.validate().unwrap_err().to_string(),
            "Choose a supported VRS mode"
        );
    }

    #[test]
    fn turbo_and_aggressive_vrs_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::initial(dir.path());
        assert_eq!(config.theme.preset, "cekcok");
        assert!(!config.launch.turbo);
        config.launch.turbo = true;
        config.launch.vrs = "foveated-aggressive".into();
        config.save(dir.path()).unwrap();
        let loaded = Config::load(dir.path()).unwrap();
        assert!(loaded.launch.turbo);
        assert_eq!(loaded.launch.vrs, "foveated-aggressive");
        assert_eq!(loaded.theme.preset, "cekcok");

        for preset in ["cekcok", "vice", "ember", "obsidian", "paper", "zinc", "chalk"] {
            let mut themed = loaded.clone();
            themed.theme.preset = preset.into();
            themed.validate().unwrap();
        }
    }

    #[test]
    fn handheld_profile_and_chrono_rt_default_and_round_trip() {
        let parsed: Config = serde_json::from_str(r#"{"launch": {}}"#).unwrap();
        assert!(!parsed.launch.chrono_rt);

        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::initial(dir.path());
        config.launch.console = "handheld".into();
        config.launch.chrono_rt = true;
        config.save(dir.path()).unwrap();

        let raw = fs::read_to_string(dir.path().join("launcher-config.json")).unwrap();
        assert!(raw.contains(r#""chronoRt": true"#), "{raw}");
        assert!(raw.contains(r#""console": "handheld""#), "{raw}");

        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded.launch.console, "low");
        assert!(loaded.launch.handheld_mode);
        assert!(loaded.launch.chrono_rt);
    }
}
