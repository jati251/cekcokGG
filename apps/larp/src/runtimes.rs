//! Pre-flight runtime checker and auto-downloader for `cekcokgg.exe`.
//!
//! Ensures required Windows x64 runtime DLLs (Direct3D 12 Agility SDK, SDL3,
//! DLSS, Streamline, MFG-Unlocker, FSR, XeSS) are present beside `cekcokgg.exe`
//! (or at their configured `LARP_*` paths) before D3D12, upscaler, or frame
//! generation initialization runs.
//!
//! Embeds `scripts/get-runtimes.ps1` directly into the executable so standalone
//! CLI runs and Americas Launcher (`sources\custom\target\release\cekcokgg.exe`)
//! stay 100% self-contained even without a `scripts/` directory alongside.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Official SHA-256-verifying runtime downloader script embedded at compile time.
const GET_RUNTIMES_SCRIPT: &str = include_str!("../../../scripts/get-runtimes.ps1");

/// Runtime components supported by `scripts/get-runtimes.ps1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Component {
    D3D12,
    Sdl3,
    Dlss,
    DlssRr,
    DlssInt8,
    Streamline,
    Mfg,
    Fsr,
    XeSs,
}

impl Component {
    /// Canonical order used when listing or downloading missing components.
    const ALL: [Self; 9] = [
        Self::D3D12,
        Self::Sdl3,
        Self::Dlss,
        Self::DlssRr,
        Self::DlssInt8,
        Self::Streamline,
        Self::Mfg,
        Self::Fsr,
        Self::XeSs,
    ];

    /// Exact `-Components` name accepted by `scripts/get-runtimes.ps1`.
    pub const fn ps_name(self) -> &'static str {
        match self {
            Self::D3D12 => "D3D12",
            Self::Sdl3 => "SDL3",
            Self::Dlss => "DLSS",
            Self::DlssRr => "DLSSRR",
            Self::DlssInt8 => "DLSSINT8",
            Self::Streamline => "Streamline",
            Self::Mfg => "MFG",
            Self::Fsr => "FSR",
            Self::XeSs => "XeSS",
        }
    }

    /// Subfolder relative to `cekcokgg.exe` where `get-runtimes.ps1` installs this component.
    const fn folder(self) -> &'static str {
        match self {
            Self::D3D12 => "D3D12",
            Self::Sdl3 => "",
            Self::Dlss | Self::DlssRr => "dlss",
            Self::DlssInt8 => "dlss-int8",
            Self::Streamline => "streamline",
            Self::Mfg => "mfg",
            Self::Fsr => "fsr",
            Self::XeSs => "xess",
        }
    }

    /// Required DLL files relative to the component's folder.
    const fn required_dlls(self) -> &'static [&'static str] {
        match self {
            Self::D3D12 => &["D3D12Core.dll"],
            Self::Sdl3 => &["SDL3.dll"],
            Self::Dlss => &["nvngx_dlss.dll"],
            Self::DlssRr => &["nvngx_dlssd.dll"],
            Self::DlssInt8 => &["dlssg_sm86.dll", "dlssg_sm86/backend/sm86_backend.dll"],
            Self::Streamline => &[
                "sl.interposer.dll",
                "sl.common.dll",
                "sl.dlss_g.dll",
                "sl.reflex.dll",
                "sl.pcl.dll",
                "nvngx_dlssg.dll",
            ],
            Self::Mfg => &["MFGUnlocker.dll"],
            Self::Fsr => &[
                "amd_fidelityfx_loader_dx12.dll",
                "amd_fidelityfx_upscaler_dx12.dll",
                "amd_fidelityfx_framegeneration_dx12.dll",
            ],
            Self::XeSs => &["libxess.dll", "libxess_fg.dll", "libxell.dll"],
        }
    }
}

/// Relevant environment variables read during pre-flight runtime detection.
#[derive(Clone, Debug, Default)]
pub struct EnvSnapshot {
    pub no_auto_runtimes: Option<String>,
    pub upscaler: Option<String>,
    pub frame_generation: Option<String>,
    pub frame_generator: Option<String>,
    pub xess_fg: Option<String>,
    pub ray_reconstruction: Option<String>,
    pub dlss_int8: Option<String>,
    pub sdl_path: Option<String>,
    pub dlss_path: Option<String>,
    pub dlss_int8_dir: Option<String>,
    pub streamline_dir: Option<String>,
    pub mfg_unlocker: Option<String>,
    pub fsr_path: Option<String>,
    pub xess_path: Option<String>,
    /// `--console handheld` (or `LARP_HANDHELD=1`): Intel Arc / MSI Claw defaults
    /// to the XeSS upscaler and XeSS frame generation stack instead of NVIDIA's.
    pub handheld: bool,
    /// `--console pascal-4gb` (or `LARP_PASCAL_MODE=1`): Pascal 4 GB GPUs
    /// (GTX 1050 Ti) lack Tensor Cores / OFA and default to FSR 3.1 compute.
    pub pascal_4gb: bool,
}

impl EnvSnapshot {
    fn from_process() -> Self {
        let get = |key: &str| {
            std::env::var(key)
                .ok()
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        Self {
            no_auto_runtimes: get("LARP_NO_AUTO_RUNTIMES"),
            upscaler: get("LARP_UPSCALER"),
            frame_generation: get("LARP_FRAME_GENERATION"),
            frame_generator: get("LARP_FRAME_GENERATOR"),
            xess_fg: get("LARP_XESS_FG"),
            ray_reconstruction: get("LARP_RR"),
            dlss_int8: get("LARP_DLSS_INT8"),
            sdl_path: get("LARP_SDL_PATH"),
            dlss_path: get("LARP_DLSS_PATH"),
            dlss_int8_dir: get("LARP_DLSS_INT8_DIR"),
            streamline_dir: get("LARP_STREAMLINE_DIR"),
            mfg_unlocker: get("LARP_MFG_UNLOCKER"),
            fsr_path: get("LARP_FSR_PATH"),
            xess_path: get("LARP_XESS_PATH"),
            handheld: larp_gpu::console::is_handheld(),
            pascal_4gb: larp_gpu::console::is_pascal_4gb(),
        }
    }
}

/// Relevant settings parsed from `settings.ini`.
#[derive(Clone, Debug, Default)]
pub struct SettingsSnapshot {
    pub upscaler: Option<String>,
    pub frame_generation: Option<String>,
    pub frame_generator: Option<String>,
    pub ray_reconstruction: Option<String>,
}

impl SettingsSnapshot {
    pub fn from_ini(text: &str) -> Self {
        let mut entries: HashMap<String, String> = HashMap::new();
        for raw in text.trim_start_matches('\u{feff}').lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with([';', '#', '[']) {
                continue;
            }
            let Some((key, rest)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            let value = rest
                .split([';', '#'])
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned();
            if value.is_empty() || value.eq_ignore_ascii_case("default") {
                entries.remove(&key);
            } else {
                entries.insert(key, value);
            }
        }
        Self {
            upscaler: entries.remove("upscaler"),
            frame_generation: entries.remove("frame_generation"),
            frame_generator: entries.remove("frame_generator"),
            ray_reconstruction: entries.remove("ray_reconstruction"),
        }
    }

    fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_ini(&text),
            Err(_) => Self::default(),
        }
    }
}

fn is_truthy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "on" | "yes"
    )
}

fn is_disabled(env: &EnvSnapshot) -> bool {
    env.no_auto_runtimes
        .as_deref()
        .is_some_and(is_truthy)
}

fn effective<'a>(env_val: Option<&'a str>, setting_val: Option<&'a str>) -> Option<&'a str> {
    env_val
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .or_else(|| setting_val.map(str::trim).filter(|v| !v.is_empty()))
        .filter(|v| !v.eq_ignore_ascii_case("default"))
}

fn frame_generation_active(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        !matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "" | "0" | "off" | "default" | "false" | "no"
        )
    })
}

fn xess_fg_env_active(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        v.trim()
            .trim_end_matches(['x', 'X'])
            .parse::<u32>()
            .is_ok_and(|n| (2..=4).contains(&n))
    })
}

/// Determines which runtime components are required for the active settings and environment.
pub fn required_components(settings: &SettingsSnapshot, env: &EnvSnapshot) -> Vec<Component> {
    let mut need = [false; Component::ALL.len()];
    let mut mark = |c: Component| {
        if let Some(idx) = Component::ALL.iter().position(|&item| item == c) {
            need[idx] = true;
        }
    };

    // Always required for D3D12 Agility SDK (ID3D12Device15) and SDL3 gamepad/windowing.
    mark(Component::D3D12);
    mark(Component::Sdl3);

    // Upscaler & frame-generator snapshots (default: XeSS under Handheld or
    // when XeSS is explicitly selected, else DLSS where available).
    let upscaler = effective(env.upscaler.as_deref(), settings.upscaler.as_deref())
        .map(str::to_ascii_lowercase);
    let fg_backend = effective(
        env.frame_generator.as_deref(),
        settings.frame_generator.as_deref(),
    )
    .map(str::to_ascii_lowercase);
    let xess_fg_on = xess_fg_env_active(env.xess_fg.as_deref());
    let upscaler_off = matches!(upscaler.as_deref(), Some("off" | "0"));
    let explicit_dlss = matches!(upscaler.as_deref(), Some("dlss" | "1"));
    let prefer_fsr = env.pascal_4gb
        || matches!(upscaler.as_deref(), Some("fsr" | "2"))
        || matches!(fg_backend.as_deref(), Some("fsr" | "2"));
    let prefer_xess = env.handheld
        || matches!(upscaler.as_deref(), Some("xess" | "3"))
        || matches!(fg_backend.as_deref(), Some("xess" | "3"))
        || xess_fg_on;

    match upscaler.as_deref() {
        Some("off" | "0") => {}
        Some("fsr" | "2") => mark(Component::Fsr),
        Some("xess" | "3") => mark(Component::XeSs),
        Some("dlss" | "1") => mark(Component::Dlss),
        None if env.pascal_4gb => mark(Component::Fsr),
        None if prefer_xess => mark(Component::XeSs),
        None | Some(_) => mark(Component::Dlss),
    }

    // Ray Reconstruction (nvngx_dlssd.dll).
    if effective(
        env.ray_reconstruction.as_deref(),
        settings.ray_reconstruction.as_deref(),
    )
    .is_some_and(is_truthy)
    {
        mark(Component::Dlss);
        mark(Component::DlssRr);
    }

    // DLSS INT8 Accelerator.
    if env
        .dlss_int8
        .as_deref()
        .is_some_and(|v| !v.is_empty() && !v.eq_ignore_ascii_case("off"))
    {
        mark(Component::Dlss);
        mark(Component::DlssInt8);
    }

    // Frame Generation & Frame Generator selection.
    if xess_fg_on {
        mark(Component::XeSs);
    }
    let fg_active = frame_generation_active(effective(
        env.frame_generation.as_deref(),
        settings.frame_generation.as_deref(),
    ));
    match fg_backend.as_deref() {
        Some("dlss" | "1") => {
            mark(Component::Dlss);
            mark(Component::Streamline);
            mark(Component::Mfg);
        }
        Some("fsr" | "2") => mark(Component::Fsr),
        Some("xess" | "3") => mark(Component::XeSs),
        // Pascal 4GB defaults to FSR 3.1 compute (never NVIDIA Streamline / MFG).
        None if prefer_fsr && env.pascal_4gb && !upscaler_off && !explicit_dlss => mark(Component::Fsr),
        // Handheld / XeSS stacks generate frames with XeSS-FG + XeLL by
        // default, never NVIDIA Streamline / MFG-Unlocker.
        None if prefer_xess && !upscaler_off && !explicit_dlss => mark(Component::XeSs),
        _ if fg_active && !xess_fg_on => {
            mark(Component::Dlss);
            mark(Component::Streamline);
            mark(Component::Mfg);
        }
        _ => {}
    }

    // Explicit Streamline / MFG-Unlocker paths configured in the environment.
    if env.streamline_dir.as_deref().is_some_and(|v| !v.is_empty()) {
        mark(Component::Dlss);
        mark(Component::Streamline);
    }
    if env.mfg_unlocker.as_deref().is_some_and(|v| !v.is_empty()) {
        mark(Component::Dlss);
        mark(Component::Streamline);
        mark(Component::Mfg);
    }

    Component::ALL
        .into_iter()
        .enumerate()
        .filter_map(|(i, c)| need[i].then_some(c))
        .collect()
}

fn dir_has_all(dir: &Path, files: &[&str]) -> bool {
    files.iter().all(|file| dir.join(file).is_file())
}

fn component_dir(exe_dir: &Path, component: Component) -> PathBuf {
    let folder = component.folder();
    if folder.is_empty() {
        exe_dir.to_owned()
    } else {
        exe_dir.join(folder)
    }
}

fn is_component_present(component: Component, exe_dir: &Path, env: &EnvSnapshot) -> bool {
    let dlls = component.required_dlls();
    let configured_present = match component {
        Component::D3D12 => false,
        Component::Sdl3 => env
            .sdl_path
            .as_deref()
            .is_some_and(|dir| dir_has_all(Path::new(dir), dlls)),
        Component::Dlss | Component::DlssRr => env
            .dlss_path
            .as_deref()
            .is_some_and(|dir| dir_has_all(Path::new(dir), dlls)),
        Component::DlssInt8 => env
            .dlss_int8_dir
            .as_deref()
            .is_some_and(|dir| dir_has_all(Path::new(dir), dlls)),
        Component::Streamline => env
            .streamline_dir
            .as_deref()
            .is_some_and(|dir| dir_has_all(Path::new(dir), dlls)),
        Component::Mfg => env.mfg_unlocker.as_deref().is_some_and(|path| {
            let p = Path::new(path);
            p.is_file() || p.join("MFGUnlocker.dll").is_file()
        }),
        Component::Fsr => env
            .fsr_path
            .as_deref()
            .is_some_and(|dir| dir_has_all(Path::new(dir), dlls)),
        Component::XeSs => env
            .xess_path
            .as_deref()
            .is_some_and(|dir| dir_has_all(Path::new(dir), dlls)),
    };
    configured_present || dir_has_all(&component_dir(exe_dir, component), dlls)
}

/// Returns the missing required components for `exe_dir` given active `settings` and `env`.
///
/// Returns an empty list immediately when `LARP_NO_AUTO_RUNTIMES` is enabled or when all
/// required DLLs are already present.
pub fn missing_components(
    exe_dir: &Path,
    settings: &SettingsSnapshot,
    env: &EnvSnapshot,
) -> Vec<Component> {
    if is_disabled(env) {
        return Vec::new();
    }
    required_components(settings, env)
        .into_iter()
        .filter(|&component| !is_component_present(component, exe_dir, env))
        .collect()
}

fn ps_single_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

struct TempScriptGuard(PathBuf);

impl Drop for TempScriptGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn run_get_runtimes(exe_dir: &Path, missing: &[Component]) -> std::io::Result<bool> {
    let temp_script = std::env::temp_dir().join(format!(
        "cekcokgg-get-runtimes-{}.ps1",
        std::process::id()
    ));
    std::fs::write(&temp_script, GET_RUNTIMES_SCRIPT)?;
    let _cleanup = TempScriptGuard(temp_script.clone());

    let components_ps = missing
        .iter()
        .map(|c| ps_single_quote(c.ps_name()))
        .collect::<Vec<_>>()
        .join(",");
    let ps_command = format!(
        "$ErrorActionPreference = 'Stop'; & {} -Components @({components_ps}) -Destination {}",
        ps_single_quote(&temp_script.to_string_lossy()),
        ps_single_quote(&exe_dir.to_string_lossy()),
    );

    let status = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &ps_command,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()?;

    Ok(status.success())
}

fn set_env_if_unset(key: &str, value: &Path) {
    if std::env::var_os(key).is_some_and(|v| !v.is_empty()) {
        return;
    }
    // SAFETY: Called on the main thread during startup before title threads or
    // D3D12/DLSS/Streamline/FSR/XeSS subsystems read these variables.
    unsafe {
        std::env::set_var(key, value);
    }
    tracing::info!(
        var = key,
        path = %value.display(),
        "runtimes: configured environment variable for local runtime"
    );
}

/// Computes the `(env_var, path)` pairs to wire up for runtime components
/// already present beside `cekcokgg.exe` whose env vars are currently unset.
fn present_env_bindings(
    exe_dir: &Path,
    env: &EnvSnapshot,
    settings: &SettingsSnapshot,
) -> Vec<(&'static str, PathBuf)> {
    let mut bindings = Vec::new();
    let mut seen_dlss = false;
    for component in Component::ALL {
        let dir = component_dir(exe_dir, component);
        if !dir_has_all(&dir, component.required_dlls()) {
            continue;
        }
        match component {
            Component::Dlss | Component::DlssRr => {
                if !seen_dlss && env.dlss_path.is_none() {
                    seen_dlss = true;
                    bindings.push(("LARP_DLSS_PATH", dir));
                }
            }
            Component::DlssInt8 => {
                if env.dlss_int8_dir.is_none() {
                    bindings.push(("LARP_DLSS_INT8_DIR", dir));
                }
            }
            Component::Streamline => {
                if env.streamline_dir.is_none() {
                    bindings.push(("LARP_STREAMLINE_DIR", dir));
                }
            }
            Component::Mfg => {
                // Never auto-inject NVIDIA MFG-Unlocker in Handheld or Pascal 4GB mode,
                // or when frame generation is explicitly disabled / set to FSR or XeSS.
                let fg_explicitly_off = env
                    .frame_generation
                    .as_deref()
                    .or(settings.frame_generation.as_deref())
                    .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no" | "disabled"));
                let fg_non_dlss = env
                    .frame_generator
                    .as_deref()
                    .or(settings.frame_generator.as_deref())
                    .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "fsr" | "xess" | "2" | "3"));
                if !env.handheld
                    && !env.pascal_4gb
                    && !fg_explicitly_off
                    && !fg_non_dlss
                    && env.mfg_unlocker.is_none()
                {
                    bindings.push(("LARP_MFG_UNLOCKER", dir.join("MFGUnlocker.dll")));
                }
            }
            Component::Fsr => {
                if env.fsr_path.is_none() {
                    bindings.push(("LARP_FSR_PATH", dir));
                }
            }
            Component::XeSs => {
                if env.xess_path.is_none() {
                    bindings.push(("LARP_XESS_PATH", dir));
                }
            }
            Component::D3D12 | Component::Sdl3 => {}
        }
    }
    bindings
}

fn populate_present_env(exe_dir: &Path, env: &EnvSnapshot, settings: &SettingsSnapshot) {
    for (key, path) in present_env_bindings(exe_dir, env, settings) {
        set_env_if_unset(key, &path);
    }
}

/// Checks for missing required runtime DLLs beside `cekcokgg.exe` and downloads them
/// via the embedded SHA-256-verified `get-runtimes.ps1` script before D3D12/upscaler/FG init.
///
/// Fast path: wires up `LARP_*` env vars for any locally present runtimes (DLSS,
/// Streamline, MFG-Unlocker, FSR, XeSS) and returns immediately with zero downloads
/// when all required DLLs exist or when `LARP_NO_AUTO_RUNTIMES=1|true|on` is set.
/// Never fails hard if offline: logs a clear warning and allows the launch to continue.
pub fn ensure_before_run(settings_file: &Path) {
    let env = EnvSnapshot::from_process();
    let Ok(exe_path) = std::env::current_exe() else {
        tracing::warn!("runtimes: could not locate current executable; skipping pre-flight check");
        return;
    };
    let Some(exe_dir) = exe_path.parent() else {
        return;
    };

    let settings = SettingsSnapshot::load(settings_file);

    // Always wire up locally present runtimes beside cekcokgg.exe (e.g. when
    // launched from Americas Launcher's `custom` slot or standalone CLI where
    // LARP_MFG_UNLOCKER / LARP_FSR_PATH / LARP_XESS_PATH are not pre-populated).
    populate_present_env(exe_dir, &env, &settings);

    if is_disabled(&env) {
        tracing::debug!("runtimes: pre-flight auto-download disabled by LARP_NO_AUTO_RUNTIMES");
        return;
    }

    let missing = missing_components(exe_dir, &settings, &env);
    if missing.is_empty() {
        return;
    }

    let names: Vec<&'static str> = missing.iter().map(|c| c.ps_name()).collect();
    let joined = names.join(", ");
    tracing::info!(
        missing = %joined,
        destination = %exe_dir.display(),
        "runtimes: missing required runtime(s), downloading automatically before launch"
    );
    println!(
        "runtimes       missing [{joined}]; downloading verified runtimes to {}...",
        exe_dir.display()
    );

    match run_get_runtimes(exe_dir, &missing) {
        Ok(true) => {
            populate_present_env(exe_dir, &env, &settings);
            tracing::info!(
                installed = %joined,
                destination = %exe_dir.display(),
                "runtimes: pre-flight download and verification succeeded"
            );
            println!("runtimes       verified and ready [{joined}]");
        }
        Ok(false) => {
            populate_present_env(exe_dir, &env, &settings);
            tracing::warn!(
                missing = %joined,
                destination = %exe_dir.display(),
                "runtimes: automatic download exited with an error (offline or network blocked?); continuing launch"
            );
            println!(
                "runtimes       warning: automatic download of [{joined}] failed (offline?); continuing launch"
            );
        }
        Err(error) => {
            tracing::warn!(
                missing = %joined,
                %error,
                "runtimes: could not run PowerShell runtime downloader; continuing launch"
            );
            println!(
                "runtimes       warning: could not launch runtime downloader ({error}); continuing launch"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "cekcokgg-runtimes-test-{label}-{}-{id}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }

        fn install(&self, component: Component) {
            let dir = component_dir(self.path(), component);
            for dll in component.required_dlls() {
                let target = dir.join(dll);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).unwrap();
                }
                std::fs::write(&target, b"dll").unwrap();
            }
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn all_present_returns_empty_fast_path() {
        let dir = TestDir::new("all-present");
        for component in [Component::D3D12, Component::Sdl3, Component::Dlss] {
            dir.install(component);
        }
        let missing = missing_components(
            dir.path(),
            &SettingsSnapshot::default(),
            &EnvSnapshot::default(),
        );
        assert!(missing.is_empty(), "expected empty, got {missing:?}");
    }

    #[test]
    fn default_settings_detects_missing_d3d12_sdl3_and_dlss() {
        let dir = TestDir::new("default-missing");
        let missing = missing_components(
            dir.path(),
            &SettingsSnapshot::default(),
            &EnvSnapshot::default(),
        );
        assert_eq!(
            missing,
            vec![Component::D3D12, Component::Sdl3, Component::Dlss]
        );
    }

    #[test]
    fn dlss_frame_generation_requires_streamline_and_mfg() {
        let dir = TestDir::new("dlss-fg");
        let settings = SettingsSnapshot::from_ini(
            "[picture]\nupscaler = dlss\nframe_generation = 2x\nframe_generator = dlss\n",
        );
        let missing = missing_components(dir.path(), &settings, &EnvSnapshot::default());
        assert_eq!(
            missing,
            vec![
                Component::D3D12,
                Component::Sdl3,
                Component::Dlss,
                Component::Streamline,
                Component::Mfg,
            ]
        );
    }

    #[test]
    fn fsr_and_xess_settings_detect_exact_missing_components() {
        let dir = TestDir::new("fsr-xess");
        dir.install(Component::D3D12);
        dir.install(Component::Sdl3);

        let fsr_settings = SettingsSnapshot::from_ini(
            "upscaler = fsr\nframe_generation = 2x\nframe_generator = fsr\n",
        );
        assert_eq!(
            missing_components(dir.path(), &fsr_settings, &EnvSnapshot::default()),
            vec![Component::Fsr]
        );

        let xess_settings = SettingsSnapshot::from_ini(
            "upscaler = xess\nframe_generation = 2x\nframe_generator = xess\n",
        );
        assert_eq!(
            missing_components(dir.path(), &xess_settings, &EnvSnapshot::default()),
            vec![Component::XeSs]
        );
    }

    #[test]
    fn configured_env_paths_satisfy_presence_check() {
        let exe_dir = TestDir::new("env-exe");
        let custom = TestDir::new("env-custom");
        exe_dir.install(Component::D3D12);
        custom.install(Component::Sdl3);
        custom.install(Component::Dlss);
        custom.install(Component::Streamline);
        custom.install(Component::Mfg);

        let env = EnvSnapshot {
            frame_generation: Some("2x".into()),
            sdl_path: Some(custom.path().to_string_lossy().into_owned()),
            dlss_path: Some(custom.path().join("dlss").to_string_lossy().into_owned()),
            streamline_dir: Some(
                custom
                    .path()
                    .join("streamline")
                    .to_string_lossy()
                    .into_owned(),
            ),
            mfg_unlocker: Some(
                custom
                    .path()
                    .join("mfg")
                    .join("MFGUnlocker.dll")
                    .to_string_lossy()
                    .into_owned(),
            ),
            ..EnvSnapshot::default()
        };
        let missing = missing_components(exe_dir.path(), &SettingsSnapshot::default(), &env);
        assert!(missing.is_empty(), "expected empty, got {missing:?}");
    }

    #[test]
    fn handheld_defaults_to_xess_stack_instead_of_nvidia_dlss_streamline_mfg() {
        let dir = TestDir::new("handheld-xess");
        let env = EnvSnapshot {
            handheld: true,
            ..EnvSnapshot::default()
        };
        // No settings: D3D12 + SDL3 + XeSS (libxess, libxess_fg, libxell), no DLSS.
        assert_eq!(
            missing_components(dir.path(), &SettingsSnapshot::default(), &env),
            vec![Component::D3D12, Component::Sdl3, Component::XeSs]
        );
        assert_eq!(
            Component::XeSs.required_dlls(),
            &["libxess.dll", "libxess_fg.dll", "libxell.dll"]
        );

        // Frame generation without a named generator is XeSS-FG, not Streamline + MFG.
        let fg = SettingsSnapshot::from_ini("frame_generation = 3x\n");
        assert_eq!(
            required_components(&fg, &env),
            vec![Component::D3D12, Component::Sdl3, Component::XeSs]
        );
        let env_fg = EnvSnapshot {
            handheld: true,
            frame_generation: Some("2x".into()),
            ..EnvSnapshot::default()
        };
        assert_eq!(
            required_components(&SettingsSnapshot::default(), &env_fg),
            vec![Component::D3D12, Component::Sdl3, Component::XeSs]
        );

        // Everything present: nothing to download.
        for component in [Component::D3D12, Component::Sdl3, Component::XeSs] {
            dir.install(component);
        }
        assert!(missing_components(dir.path(), &SettingsSnapshot::default(), &env).is_empty());
    }

    #[test]
    fn handheld_respects_an_explicit_dlss_or_upscaler_off_choice() {
        let env = EnvSnapshot {
            handheld: true,
            ..EnvSnapshot::default()
        };
        // Explicit DLSS keeps the NVIDIA stack (no XeSS).
        let dlss = SettingsSnapshot::from_ini("upscaler = dlss\n");
        assert_eq!(
            required_components(&dlss, &env),
            vec![Component::D3D12, Component::Sdl3, Component::Dlss]
        );
        let dlss_fg = SettingsSnapshot::from_ini(
            "upscaler = dlss\nframe_generation = 2x\nframe_generator = dlss\n",
        );
        assert_eq!(
            required_components(&dlss_fg, &env),
            vec![
                Component::D3D12,
                Component::Sdl3,
                Component::Dlss,
                Component::Streamline,
                Component::Mfg,
            ]
        );
        // An explicit upscaler = off in settings.ini downloads no upscaler runtime.
        let off = SettingsSnapshot::from_ini("upscaler = off\n");
        assert_eq!(
            required_components(&off, &env),
            vec![Component::D3D12, Component::Sdl3]
        );
        // The LARP_UPSCALER environment variable wins over settings.ini.
        let env_dlss = EnvSnapshot {
            handheld: true,
            upscaler: Some("dlss".into()),
            ..EnvSnapshot::default()
        };
        let xess_ini = SettingsSnapshot::from_ini("upscaler = xess\n");
        assert_eq!(
            required_components(&xess_ini, &env_dlss),
            vec![Component::D3D12, Component::Sdl3, Component::Dlss]
        );

        // Even outside handheld, selecting XeSS upscaler or XeSS frame generator
        // avoids pulling NVIDIA DLSS/Streamline/MFG runtimes.
        let desktop_xess_fg = SettingsSnapshot::from_ini("upscaler = xess\nframe_generation = 2x\n");
        assert_eq!(
            required_components(&desktop_xess_fg, &EnvSnapshot::default()),
            vec![Component::D3D12, Component::Sdl3, Component::XeSs]
        );
        let desktop_xess_gen = SettingsSnapshot::from_ini("frame_generator = xess\n");
        assert_eq!(
            required_components(&desktop_xess_gen, &EnvSnapshot::default()),
            vec![Component::D3D12, Component::Sdl3, Component::XeSs]
        );
    }

    #[test]
    fn no_auto_runtimes_env_disables_detection() {
        let dir = TestDir::new("disabled");
        for value in ["1", "true", "ON", "yes"] {
            let env = EnvSnapshot {
                no_auto_runtimes: Some(value.into()),
                ..EnvSnapshot::default()
            };
            assert!(
                missing_components(dir.path(), &SettingsSnapshot::default(), &env).is_empty(),
                "LARP_NO_AUTO_RUNTIMES={value} should disable pre-flight downloads"
            );
        }
    }

    #[test]
    fn embedded_script_declares_all_component_names() {
        for component in Component::ALL {
            let needle = format!("'{}'", component.ps_name());
            assert!(
                GET_RUNTIMES_SCRIPT.contains(&needle),
                "embedded get-runtimes.ps1 missing ValidateSet entry {needle}"
            );
        }
    }

    #[test]
    fn present_local_runtimes_wire_env_on_fast_path() {
        let dir = TestDir::new("present-env");
        for component in [
            Component::Dlss,
            Component::Streamline,
            Component::Mfg,
            Component::Fsr,
            Component::XeSs,
        ] {
            dir.install(component);
        }

        let empty_settings = SettingsSnapshot::default();
        // Desktop: wires DLSS, Streamline, MFG-Unlocker, FSR, and XeSS.
        let bindings = present_env_bindings(dir.path(), &EnvSnapshot::default(), &empty_settings);
        assert!(bindings.contains(&("LARP_DLSS_PATH", dir.path().join("dlss"))));
        assert!(bindings.contains(&("LARP_STREAMLINE_DIR", dir.path().join("streamline"))));
        assert!(bindings.contains(&(
            "LARP_MFG_UNLOCKER",
            dir.path().join("mfg").join("MFGUnlocker.dll")
        )));
        assert!(bindings.contains(&("LARP_FSR_PATH", dir.path().join("fsr"))));
        assert!(bindings.contains(&("LARP_XESS_PATH", dir.path().join("xess"))));

        // When frame_generation = off in settings.ini, MFG-Unlocker is not injected.
        let fg_off = SettingsSnapshot::from_ini("frame_generation = off\n");
        let fg_off_bindings = present_env_bindings(dir.path(), &EnvSnapshot::default(), &fg_off);
        assert!(!fg_off_bindings.iter().any(|(k, _)| *k == "LARP_MFG_UNLOCKER"));

        // Handheld mode never auto-injects MFG-Unlocker, while still wiring XeSS/FSR.
        let handheld = EnvSnapshot {
            handheld: true,
            ..EnvSnapshot::default()
        };
        let hh_bindings = present_env_bindings(dir.path(), &handheld, &empty_settings);
        assert!(!hh_bindings.iter().any(|(k, _)| *k == "LARP_MFG_UNLOCKER"));
        assert!(hh_bindings.contains(&("LARP_XESS_PATH", dir.path().join("xess"))));
        assert!(hh_bindings.contains(&("LARP_FSR_PATH", dir.path().join("fsr"))));

        // Explicit env opt-out (e.g. LARP_MFG_UNLOCKER=off) is respected.
        let opt_out = EnvSnapshot {
            mfg_unlocker: Some("off".into()),
            ..EnvSnapshot::default()
        };
        let opt_out_bindings = present_env_bindings(dir.path(), &opt_out, &empty_settings);
        assert!(!opt_out_bindings.iter().any(|(k, _)| *k == "LARP_MFG_UNLOCKER"));
    }
}
