#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bindings;
mod config;
mod hardware;
mod pcsetup;
mod process;
mod runtimes;
mod settings;
mod updater;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, ensure};
use config::{Config, LaunchOptions, validate_path};
use serde::Serialize;
use settings::Values;
use tauri::{AppHandle, Manager, State, WindowEvent, async_runtime};

#[derive(Clone)]
struct Launcher {
    base: PathBuf,
    operations: Arc<Mutex<()>>,
    settings_io: Arc<Mutex<()>>,
    runner: process::Runner,
}

type Reply<T> = std::result::Result<T, String>;

fn reply<T>(result: Result<T>) -> Reply<T> {
    result.map_err(|error| format!("{error:#}"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Bootstrap {
    app_version: String,
    config: Config,
    config_path: PathBuf,
    default_launch: LaunchOptions,
    definitions: Vec<settings::Definition>,
    notice: Option<String>,
}

#[tauri::command]
fn bootstrap(state: State<'_, Launcher>) -> Bootstrap {
    let (config, notice) = match Config::load(&state.base) {
        Ok(config) => (config, None),
        Err(error) => (Config::initial(&state.base), Some(format!("{error:#}"))),
    };
    Bootstrap {
        app_version: updater::CURRENT_VERSION.to_owned(),
        config,
        config_path: state.base.join("launcher-config.json"),
        default_launch: LaunchOptions::default(),
        definitions: settings::definitions(),
        notice,
    }
}

#[tauri::command]
fn hardware_info() -> hardware::Hardware {
    hardware::detect()
}

#[tauri::command]
fn check_path(key: String, path: PathBuf) -> Reply<()> {
    reply(validate_path(&key, &path))
}

#[tauri::command]
fn save_config(state: State<'_, Launcher>, config: Config) -> Reply<()> {
    let _lock = state.settings_io.lock().unwrap_or_else(|e| e.into_inner());
    reply(config.save(&state.base))
}

#[tauri::command]
fn load_settings(state: State<'_, Launcher>, data_dir: PathBuf) -> Reply<Values> {
    let _lock = state.settings_io.lock().unwrap_or_else(|e| e.into_inner());
    reply(config::data_dir(&data_dir).and_then(|dir| settings::load(&dir)))
}

#[tauri::command]
fn save_settings(state: State<'_, Launcher>, data_dir: PathBuf, changes: Values) -> Reply<Values> {
    let _lock = state.settings_io.lock().unwrap_or_else(|e| e.into_inner());
    reply(config::data_dir(&data_dir).and_then(|dir| settings::save(&dir, &changes)))
}

#[tauri::command]
fn load_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
) -> Reply<bindings::BindingsPayload> {
    let _lock = state.settings_io.lock().unwrap_or_else(|e| e.into_inner());
    let target = bindings::resolve_path(&bindings_path, &game_dir, &state.base);
    reply(bindings::load(&target))
}

#[tauri::command]
fn save_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
    bindings: bindings::Bindings,
) -> Reply<bindings::BindingsPayload> {
    let _lock = state.settings_io.lock().unwrap_or_else(|e| e.into_inner());
    let target = bindings::resolve_path(&bindings_path, &game_dir, &state.base);
    reply(bindings::save(&target, bindings))
}

#[tauri::command]
fn reset_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
) -> Reply<bindings::BindingsPayload> {
    let _lock = state.settings_io.lock().unwrap_or_else(|e| e.into_inner());
    let target = bindings::resolve_path(&bindings_path, &game_dir, &state.base);
    reply(bindings::save(&target, bindings::Bindings::default()))
}

fn preflight_runtimes(
    app: &AppHandle,
    state: &Launcher,
    config: &Config,
    changes: &Values,
) -> Result<Vec<String>> {
    ensure!(!state.runner.busy(), "An operation is already running");
    config.validate()?;
    let root = process::runtime_dir(&config.paths.larp_exe)?;
    let mut effective_settings = {
        let _settings = state.settings_io.lock().unwrap_or_else(|e| e.into_inner());
        settings::load(&config.paths.data_dir).unwrap_or_default()
    };
    for (key, value) in changes {
        if value.eq_ignore_ascii_case(settings::DEFAULT) {
            effective_settings.remove(key);
        } else {
            effective_settings.insert(key.clone(), value.clone());
        }
    }
    let required = runtimes::required_component_ids(&config.launch, &effective_settings);
    let missing = runtimes::missing_required(&root, &config.paths.game_dir, &required);
    if missing.is_empty() {
        return Ok(Vec::new());
    }
    let joined = missing.join(", ");
    match runtimes::install_many(app, &root, &missing) {
        Ok(()) => Ok(vec![format!(
            "Pre-flight runtimes verified and installed: {joined}"
        )]),
        Err(error) => {
            if !runtimes::is_package_present(&root, &config.paths.game_dir, "agility") {
                anyhow::bail!(
                    "Missing required runtime Direct3D 12 Agility SDK could not be downloaded: {error:#}. Connect to the internet or import runtimes in the Runtimes tab."
                );
            }
            Ok(vec![format!(
                "Warning: pre-flight runtime download failed for [{joined}] ({error:#}); continuing launch."
            )])
        }
    }
}

#[tauri::command]
async fn start_process(
    app: AppHandle,
    state: State<'_, Launcher>,
    config: Config,
    kind: process::Kind,
    changes: Values,
) -> Reply<()> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        let _operation = state
            .operations
            .try_lock()
            .map_err(|_| "Runtime installation is in progress".to_owned())?;
        let preflight_notes = if kind == process::Kind::Play {
            reply(preflight_runtimes(&app, &state, &config, &changes))?
        } else {
            Vec::new()
        };
        let _settings = state.settings_io.lock().unwrap_or_else(|e| e.into_inner());
        reply(state.runner.start(
            app,
            &state.base,
            config,
            kind,
            changes,
            preflight_notes,
        ))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn stop_process(state: State<'_, Launcher>) -> Reply<()> {
    reply(state.runner.stop())
}

#[tauri::command]
async fn runtime_status(larp_exe: PathBuf) -> Reply<Vec<runtimes::Status>> {
    async_runtime::spawn_blocking(move || {
        let root = process::runtime_dir(&larp_exe).ok();
        runtimes::list(root.as_deref())
    })
    .await
    .map_err(|error| error.to_string())
}

fn runtime_operation(
    state: &Launcher,
    exe: &Path,
    action: impl FnOnce(&Path) -> Result<()>,
) -> Result<Vec<runtimes::Status>> {
    let _operation = state
        .operations
        .try_lock()
        .map_err(|_| anyhow::anyhow!("An installation is already in progress"))?;
    ensure!(
        !state.runner.busy(),
        "Stop the current cekcokGG operation before installing runtimes"
    );
    let root = process::runtime_dir(exe)?;
    action(&root)?;
    Ok(runtimes::list(Some(&root)))
}

#[tauri::command]
async fn install_runtimes(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    id: Option<String>,
) -> Reply<Vec<runtimes::Status>> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(runtime_operation(&state, &larp_exe, |root| {
            runtimes::install(&app, root, id.as_deref())
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn import_runtime(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    id: String,
    files: Vec<PathBuf>,
) -> Reply<Vec<runtimes::Status>> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(runtime_operation(&state, &larp_exe, |root| {
            runtimes::import(&app, root, &id, &files)
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn check_update() -> Reply<updater::UpdateInfo> {
    async_runtime::spawn_blocking(|| reply(updater::check()))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn install_update(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
) -> Reply<updater::UpdateInfo> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let _operation = state
                .operations
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Another installation or update is already in progress"))?;
            ensure!(
                !state.runner.busy(),
                "Stop cekcokGG before installing an update"
            );
            updater::install_and_restart(&app, &state.base, &larp_exe)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Community links the launcher may open. Only these fixed URLs are accepted.
const COMMUNITY_LINKS: &[(&str, &str)] = &[
    ("fluxer", "https://fluxer.gg/KWtkSeP9"),
    ("kofi", "https://ko-fi.com/skuza"),
    ("larpcity-releases", "https://github.com/larpcity/larp/releases"),
    ("nvidia-driver", "https://www.nvidia.com/en-us/geforce/drivers/"),
];

/// The folder `vodka.exe` runs from (its runtimes, the MFG ini), or the
/// launcher's own folder when vodka.exe is not chosen yet.
fn runtime_root(state: &Launcher, config: &Config) -> PathBuf {
    process::runtime_dir(&config.paths.larp_exe).unwrap_or_else(|_| state.base.clone())
}

#[tauri::command]
async fn pc_checks(state: State<'_, Launcher>, config: Config, console: String, texture: String) -> Reply<Vec<pcsetup::Check>> {
    let root = runtime_root(&state, &config);
    async_runtime::spawn_blocking(move || pcsetup::run_checks(&config, &root, &console, &texture))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn pc_fix(state: State<'_, Launcher>, config: Config, id: String) -> Reply<String> {
    let root = runtime_root(&state, &config);
    let result = async_runtime::spawn_blocking(move || pcsetup::apply(&id, &config, &root))
        .await
        .map_err(|error| error.to_string())?;
    reply(result)
}

#[tauri::command]
fn find_saves(data_dir: PathBuf, extra: Option<PathBuf>) -> Vec<pcsetup::SaveSource> {
    pcsetup::find_saves(&data_dir, extra.as_deref())
}

#[tauri::command]
fn import_saves(state: State<'_, Launcher>, source: PathBuf, data_dir: PathBuf) -> Reply<String> {
    let _settings = state.settings_io.lock().unwrap_or_else(|e| e.into_inner());
    reply(pcsetup::import_saves(&source, &data_dir))
}

fn open_in_explorer(target: impl AsRef<std::ffi::OsStr>, context: &'static str) -> Result<()> {
    let explorer = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .context("The Windows folder could not be located")?
        .join("explorer.exe");
    process::command(explorer)
        .arg(target)
        .spawn()
        .context(context)?;
    Ok(())
}

#[tauri::command]
fn open_link(name: String) -> Reply<()> {
    reply((|| {
        let url = COMMUNITY_LINKS
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, url)| *url)
            .context("Unknown link")?;
        open_in_explorer(url, "Opening the link in your browser")
    })())
}

#[tauri::command]
fn open_logs(state: State<'_, Launcher>) -> Reply<()> {
    reply((|| {
        let logs = state.base.join("logs");
        fs::create_dir_all(&logs).context("Creating the logs folder")?;
        open_in_explorer(logs, "Opening the logs folder")
    })())
}

#[tauri::command]
fn open_appdata_folder(state: State<'_, Launcher>) -> Reply<()> {
    reply((|| {
        fs::create_dir_all(&state.base).context("Creating the launcher data folder")?;
        open_in_explorer(&state.base, "Opening the AppData folder")
    })())
}

#[tauri::command]
fn create_desktop_shortcut() -> Reply<()> {
    reply((|| {
        let exe = std::env::current_exe().context("Locating the launcher executable")?;
        let exe_dir = exe.parent().context("Locating the launcher folder")?;
        let ico = exe_dir.join("cekcokgg.ico");
        let icon_path = if ico.is_file() { ico } else { exe.clone() };
        let exe_str = exe.to_string_lossy().replace('\'', "''");
        let dir_str = exe_dir.to_string_lossy().replace('\'', "''");
        let icon_str = icon_path.to_string_lossy().replace('\'', "''");
        let ps_script = format!(
            "$ws = New-Object -ComObject WScript.Shell; \
             $lnk = $ws.CreateShortcut((Join-Path ([Environment]::GetFolderPath('Desktop')) 'cekcokGG Launcher.lnk')); \
             $lnk.TargetPath = '{exe_str}'; \
             $lnk.WorkingDirectory = '{dir_str}'; \
             $lnk.IconLocation = '{icon_str},0'; \
             $lnk.Save()"
        );
        let status = process::command("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_script])
            .status()
            .context("Running PowerShell to create desktop shortcut")?;
        if !status.success() {
            anyhow::bail!("Failed to create desktop shortcut (exit {status})");
        }
        Ok(())
    })())
}

/// The build's identity (`build.rs`), kept in the executable as
/// `CEKCOKGG-BUILD-ID:<id>;` for scripts/build-release.ps1 to check.
#[used]
static BUILD_ID: &str = concat!("CEKCOKGG-BUILD-ID:", env!("CEKCOKGG_BUILD_ID"), ";");

#[cfg(windows)]
fn window_error_message(error: &str, runtime_available: bool) -> String {
    let mut message = format!("cekcokGG could not open the launcher window.\n\n{error}");
    if !runtime_available {
        message.push_str(
            "\n\nThe launcher uses Microsoft Edge WebView2 to display its interface. \
             Windows could not detect the runtime. Install or repair the Evergreen WebView2 Runtime, \
             then reopen the launcher.\n\nhttps://developer.microsoft.com/en-us/microsoft-edge/webview2/",
        );
    }
    message
}

#[cfg(windows)]
fn show_window_error(error: &tauri::Error) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::{HSTRING, w};

    let message = window_error_message(&error.to_string(), tauri::webview_version().is_ok());
    // The webview failed to open, so there is no parent window or web UI to show this error.
    unsafe {
        let _ = MessageBoxW(
            None,
            &HSTRING::from(message),
            w!("cekcokGG Launcher"),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(windows)]
fn acquire_single_instance() -> Option<windows::Win32::Foundation::HANDLE> {
    use windows::{
        Win32::{
            Foundation::{ERROR_ALREADY_EXISTS, GetLastError},
            System::Threading::CreateMutexW,
            UI::WindowsAndMessaging::{FindWindowW, SW_RESTORE, SetForegroundWindow, ShowWindow},
        },
        core::w,
    };
    unsafe {
        let handle = CreateMutexW(None, false, w!("Local\\cekcokGG-Launcher-SingleInstance")).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(hwnd) = FindWindowW(None, w!("cekcokGG"))
                && !hwnd.is_invalid()
            {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
            }
            return None;
        }
        Some(handle)
    }
}

fn main() {
    #[cfg(windows)]
    let Some(_instance_guard) = acquire_single_instance() else {
        return;
    };
    std::hint::black_box(BUILD_ID);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            updater::cleanup_old_launcher();
            let legacy = Path::new("F:/UserData/larp-launcher");
            let portable = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_owned))
                .filter(|dir| portable_directory(dir));
            let base = if let Some(dir) = portable {
                dir
            } else if use_legacy_directory(legacy, cfg!(debug_assertions)) {
                legacy.to_owned()
            } else {
                app.path().app_config_dir()?
            };
            let webview_data = base.join("webview");
            fs::create_dir_all(&webview_data)?;
            app.manage(Launcher {
                base,
                operations: Arc::default(),
                settings_io: Arc::default(),
                runner: process::Runner::default(),
            });
            let window = &app.config().app.windows[0];
            let result = tauri::WebviewWindowBuilder::from_config(app, window)?
                .data_directory(webview_data)
                .build();
            #[cfg(windows)]
            if let Err(error) = &result {
                show_window_error(error);
            }
            result?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if matches!(event, WindowEvent::CloseRequested { .. }) {
                let _ = window.state::<Launcher>().runner.stop();
            }
        })
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            hardware_info,
            check_path,
            save_config,
            load_settings,
            save_settings,
            load_bindings,
            save_bindings,
            reset_bindings,
            start_process,
            stop_process,
            runtime_status,
            install_runtimes,
            import_runtime,
            check_update,
            install_update,
            open_logs,
            open_appdata_folder,
            create_desktop_shortcut,
            open_link,
            pc_checks,
            pc_fix,
            find_saves,
            import_saves,
        ])
        .run(tauri::generate_context!())
        .expect("LARP Launcher failed to start");
}

// Preserve existing installations without selecting a developer-specific drive
// on a new player's PC just because a folder happens to exist there.
fn use_legacy_directory(dir: &Path, debug: bool) -> bool {
    dir.join("launcher-config.json").is_file() || (debug && dir.parent().is_some_and(Path::is_dir))
}

fn portable_directory(dir: &Path) -> bool {
    dir.join("launcher-config.json").is_file()
        || dir.join("cekcokgg-portable.txt").is_file()
        || dir.join("vodka-portable.txt").is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn webview_guidance_only_appears_when_runtime_detection_fails() {
        let missing = window_error_message("window creation failed", false);
        assert!(missing.contains("window creation failed"));
        assert!(missing.contains("Evergreen WebView2 Runtime"));
        let other = window_error_message("access denied", true);
        assert!(other.contains("access denied"));
        assert!(!other.contains("WebView2"));
    }

    #[test]
    fn release_only_reuses_an_existing_legacy_configuration() {
        let tmp = tempfile::tempdir().unwrap();
        let old = tmp.path().join("larp-launcher");
        assert!(use_legacy_directory(&old, true));
        assert!(!use_legacy_directory(&old, false));
        fs::create_dir(&old).unwrap();
        assert!(!use_legacy_directory(&old, false));
        fs::write(old.join("launcher-config.json"), b"{}").unwrap();
        assert!(use_legacy_directory(&old, false));
    }

    #[test]
    fn portable_mode_accepts_a_marker_or_an_existing_configuration() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        assert!(!portable_directory(dir));
        let marker = dir.join("cekcokgg-portable.txt");
        fs::write(&marker, b"").unwrap();
        assert!(portable_directory(dir));
        assert!(!dir.join("launcher-config.json").exists());
        fs::remove_file(&marker).unwrap();
        fs::create_dir(&marker).unwrap();
        assert!(!portable_directory(dir));
        fs::write(dir.join("launcher-config.json"), b"{}").unwrap();
        assert!(portable_directory(dir));
    }
}
