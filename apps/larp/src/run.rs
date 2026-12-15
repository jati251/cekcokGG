use std::path::Path;

use anyhow::{Context, Result};

use crate::{Console, Unimplemented};

pub struct RunOptions<'a> {
    pub exe: &'a Path,
    pub unimplemented: Unimplemented,
    pub strict: bool,
    pub execute: bool,
    pub console: Option<Console>,
    pub stream_budget: Option<u64>,
    pub card_budget: Option<u64>,
    pub title_args: &'a [String],
}

pub fn run(opts: RunOptions<'_>) -> Result<()> {
    let RunOptions {
        exe,
        unimplemented,
        strict,
        execute,
        console,
        stream_budget,
        card_budget,
        title_args,
    } = opts;
    use std::sync::Arc;
    use larp_hle::{HleResolver, HostPolicy};
    use larp_loader::{BindReport, UnimplementedPolicy, WithTitleDlls};

    // A title that relaunched itself: the old process must be gone first.
    larp_hle::modules::lifecycle::wait_for_previous();
    let cfg = larp_core::Config::load()?;
    let original = std::fs::read(exe).with_context(|| format!("reading {}", exe.display()))?;
    let prepared = larp_loader::prepare(&original)?;
    let hash = prepared.original_hash.to_hex();
    match larp_game::identify(&hash) {
        Some(build) => println!("build          {} ({hash})", build.label),
        None => println!("build          unknown ({hash})"),
    }

    let images = cfg.cache_subdir("images")?;
    larp_hle::modules::d3d12x::use_shader_cache(cfg.cache_subdir("shaders")?);
    // Our replacement shaders, before the title starts.
    larp_hle::modules::d3d12x::shader_replace::open().map_err(anyhow::Error::msg)?;
    // DirectStorage's decoded results, beside the translations.
    larp_hle::modules::dstorage::use_cache(cfg.cache_subdir("dstorage")?);
    let image = larp_loader::load(&prepared, &images)?;
    // The title's watchdog is fed while a draw or dispatch waits for its
    // pipeline (`larp_gpu::pipeline`, "wait for every pipeline").
    if let Some(heartbeat) = larp_loader::watchdog_heartbeat(image.base(), &prepared.original_hash) {
        larp_hle::modules::d3d12x::feed_watchdog_at(heartbeat);
    }
    // The program is mapped from the copy `load` wrote: the file's bytes
    // and their patched copy are not read again, and were held for the
    // whole run (two blocks of 114.7 MB each for the title, in
    // physical memory: one run's memory map).
    drop(prepared);
    drop(original);
    larp_hle::runtime::set_main_image(image.base());
    larp_hle::runtime::set_image_path(image.base(), exe);
    larp_hle::modules::kernel::set_title_args(exe, title_args);
    println!(
        "mapped at      {:#x} (preferred {:#x})",
        image.base(),
        image.info().image_base
    );
    let resolver = HleResolver::new(if strict {
        HostPolicy::none()
    } else {
        HostPolicy::default()
    });
    let wanted = |dll: &str| title_dll(&resolver.host, dll);
    let title_dir = exe.parent().unwrap_or(Path::new("."));
    // A missing manifest leaves id 0 and no storage quota.
    let manifest =
        std::fs::read_to_string(title_dir.join("MicrosoftGame.config")).unwrap_or_default();
    let title = larp_hle::runtime::Title::from_manifest(&manifest);
    let storage = cfg.data_subdir(&format!("{:08X}/storage", title.id))?;
    println!(
        "title          {:08X}, storage {} ({} MB)",
        title.id,
        storage.display(),
        title.storage_bytes >> 20
    );
    // The console's fixed drives: the package as `G:`, temporary files `T:`.
    larp_hle::modules::files::mount_at('G', title_dir);
    let temp = cfg.data_subdir(&format!("{:08X}/temp", title.id))?;
    larp_hle::modules::files::mount_at('T', &temp);
    larp_hle::runtime::set_title(larp_hle::runtime::Title { storage, ..title });
    let cli_console = console.is_some();
    let console = resolve_console(
        console,
        std::env::var("LARP_PROFILE").ok().as_deref(),
        &larp_hle::runtime::title().settings_file(),
    );
    larp_hle::console::set(console);
    if cli_console {
        larp_hle::settings::set_cli_profile(console);
    }
    println!("profile        {}", console.name());
    tracing::info!(profile = console.name(), "active performance profile");
    larp_hle::cardmem::ask(card_budget.map(|mb| mb << 20));
    let dlls = larp_loader::load_title_dlls(image.info(), title_dir, &images, &wanted)?;
    for (name, dll) in &dlls {
        println!("title dll      {name} at {:#x}", dll.base());
        larp_hle::runtime::set_image_path(dll.base(), &title_dir.join(name));
        if name.eq_ignore_ascii_case("bink2scarlett.dll") {
            larp_hle::modules::bink::attach(|sym| dll.export(sym));
        }
    }

    let policy = match unimplemented {
        Unimplemented::Trap => UnimplementedPolicy::Trap,
        Unimplemented::Zero => UnimplementedPolicy::ReturnZero,
    };
    let with_dlls = WithTitleDlls {
        inner: &resolver,
        dlls: &dlls,
    };
    let show = |name: &str, report: BindReport| {
        println!(
            "bound          {name}: {} hle, {} host, {} title, {} missing",
            report.hle,
            report.host,
            report.title,
            report.missing.len()
        );
        for m in &report.missing {
            println!("  missing      {}!{}", m.dll, m.symbol);
        }
    };
    for (name, dll) in &dlls {
        show(name, dll.bind_imports(&with_dlls, policy)?);
    }
    let exe_name = exe.file_name().unwrap_or_default().to_string_lossy();
    show(&exe_name, image.bind_imports(&with_dlls, policy)?);
    if !execute {
        println!("not executing (pass --execute to start the title)");
        return Ok(());
    }
    let _sleep_guard = SleepInhibitGuard::acquire();
    // Before any hook: it aims the title's instructions at moved arrays, and a detour's copy of some would not follow.
    crate::subrender::recording_threads(&hash, image.base());
    install_prompts(&image, &hash);
    install_localization(&image, &hash, &cfg.data_dir);
    // DualSense adaptive triggers, R2 notch, PS5 rumble curve, light bar and
    // USB haptics (ported from larpcity/larp #1525/#1380/#1672): hooks into
    // the title before it runs, and their release when `run` returns.
    larp_hle::modules::gameinput::install_dualsense_triggers();
    struct PadReleaseGuard;
    impl Drop for PadReleaseGuard {
        fn drop(&mut self) {
            larp_game::localize::flush_capture();
            larp_hle::modules::gameinput::shutdown();
        }
    }
    let _pad_release = PadReleaseGuard;
    // Which processors title threads run on, before anything starts one.
    larp_hle::modules::placement::start();
    // Ensure required D3D12/SDL3/upscaler/frame-gen runtimes exist and wire
    // LARP_* env vars (including LARP_MFG_UNLOCKER) BEFORE settings::load or
    // any host D3D12/DLSS/Streamline/FSR/XeSS initialization can run.
    let settings_file = larp_hle::runtime::title().settings_file();
    crate::runtimes::ensure_before_run(&settings_file);
    // The settings file before the hooks that read it.
    larp_hle::settings::load(settings_file);
    larp_loader::report_crashes();
    larp_loader::log_crashes_to(temp.with_file_name("crashes.log"));
    larp_hle::modules::kernel::report_host_aborts();
    larp_hle::modules::kernel::save_pipelines_on_console_close();
    larp_hle::runtime::use_console_timers();
    // Every thread's stack when the title stops for good (the stall observer).
    larp_hle::modules::d3d12x::stacks_at_stall(larp_loader::dump_stacks);
    #[cfg(feature = "diagnostics")]
    diagnostics();
    bvh_builder(&image, &hash)?;
    crate::hooks::constant_uploads(&hash, image.base());
    crate::hooks::fence_wait(&hash, image.base());
    crate::hooks::capacities(&hash, image.base());
    crate::pieces::install(&hash, image.base()).map_err(anyhow::Error::msg)?;
    crate::hooks::stream_pager(&hash, image.base(), stream_budget.map(|mb| mb << 20)).map_err(anyhow::Error::msg)?;
    crate::mips::install(&hash, image.base()).map_err(anyhow::Error::msg)?;
    crate::hooks::streamed_final(&hash, image.base());
    larp_hle::mouselook::install_for(&hash, image.base());
    larp_hle::vehicle::install_for(&hash, image.base());
    larp_hle::native_actions::install_for(&hash, image.base());
    crate::hooks::render_phases(&hash, image.base());
    crate::hooks::render_phases_create(&hash, image.base());
    crate::hooks::reflex(&hash, image.base());
    crate::hooks::global_tables(&hash, image.base());
    crate::hooks::descriptor_tables(&hash, image.base());
    crate::hooks::wcheap_final(&hash, image.base());
    let rr_at_start = dlss(&hash, &image)?;
    apply_denoiser_patches(&hash, image.base(), rr_at_start);
    crate::hooks::view_pool_free(&hash, image.base());
    crate::hooks::stream_band_choice(&hash, image.base());
    crate::hooks::settings(&hash, image.base());
    crate::hooks::tunables(&hash, image.base());
    crate::hooks::first_person(&hash, image.base());
    crate::hooks::turn_limit(&hash, image.base());
    crate::hooks::population(&hash, image.base());
    crate::hooks::aim_vignette(&hash, image.base());
    crate::hooks::rain_height_range(&hash, image.base());
    crate::weather::install(&hash, image.base());
    crate::rain::install(&hash, image.base(), image.info().size_of_image as usize, crate::weather::installed());
    crate::copyback::install(&hash, image.base()).map_err(anyhow::Error::msg)?;
    #[cfg(feature = "diagnostics")]
    crate::hooks::mip_counts(&hash, image.base());
    #[cfg(feature = "diagnostics")]
    crate::hooks::speech(&hash, image.base());
    crate::hooks::video_planes(&hash, image.base());
    crate::heap_events::heap_events(&hash, image.base());
    // Start built-in VI-Ultrawide after `settings::load()` and all core hooks/capacities
    // have finished patching `.text`/`.data` so 16:10 resolutions in `settings.ini` are
    // honored and `ultrawide-patcher` never races with core hooks.
    crate::mods::start_ultrawide(exe.parent(), image.base());
    let late = LateDlls {
        host: resolver.host.clone(),
        title_dir: title_dir.to_owned(),
        cache_dir: images,
        policy,
        mapped: std::sync::Mutex::new(dlls.clone()),
        lock: LoaderLock::default(),
    };
    larp_hle::runtime::set_title_dll_loader(Box::new(move |file| {
        late.load(file, show).map_err(|e| format!("{e:#}"))
    }));
    // SAFETY: imports are bound; from here on we run title code.
    let main = unsafe { Arc::new(image).spawn_main(dlls, larp_hle::modules::placement::title_thread)? };
    let code = main
        .join()
        .map_err(|_| anyhow::anyhow!("title main thread panicked"))??;
    println!("title exited with {code}");
    larp_gpu::pipeline::save_pipeline_cache();
    Ok(())
}

/// The title's calls into the console's ray-tracing structure builder
/// (`XboxBvhBuilder.dll`) go to `larp_gpu::bvh`, which answers the prebuild with the host's
/// sizes and the build, rehydrate and copy calls with host structures alone (the prebuild with
/// the DLL's own when the host has no ray tracing), and the title's structure memory is the
/// layer's buffers (`crate::hooks::bvh_memory`). Only if all four imports are there and both
/// memory functions are detoured; else no import is touched (a detour placed runs the function
/// as it was), and nothing builds the title's structures.
fn bvh_builder(image: &larp_loader::LoadedImage, hash: &str) -> Result<()> {
    use larp_hle::bvh;
    const DLL: &str = "xboxbvhbuilder";
    const PREBUILD: &str = "?GetRaytracingAccelerationStructurePrebuildInfo@XboxBvhBuilder@@";
    let imports = [
        (PREBUILD, bvh::prebuild as *const () as usize),
        ("?BuildRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@", bvh::build as *const () as usize),
        ("?RehydrateRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@", bvh::rehydrate as *const () as usize),
        ("?CopyRaytracingAccelerationStructure@XboxBvhBuilder@@", bvh::copy as *const () as usize),
    ];
    // All four first: one missing, or bound to nothing (the prebuild's is called without host
    // ray tracing), leaves every slot as it was.
    let bound = |symbol: &str| image.bound_import(DLL, symbol).is_some_and(|(_, at)| at != 0);
    if let Some((missing, _)) = imports.iter().find(|(symbol, _)| !bound(symbol)) {
        tracing::warn!("hook: none for the ray-tracing structure builder: no bound import {missing}");
        return Ok(());
    }
    if !crate::hooks::bvh_memory(hash, image.base()) {
        tracing::warn!("hook: none for the ray-tracing structure builder: its structure memory's functions are not detoured");
        return Ok(());
    }
    let mut console_prebuild = 0;
    for (symbol, entry) in imports {
        let original = image.hook_import(DLL, symbol, entry)?;
        if symbol == PREBUILD {
            console_prebuild = original.unwrap_or(0);
        }
        tracing::debug!("hook: {symbol} (host ray tracing)");
    }
    bvh::now_hooked(console_prebuild);
    Ok(())
}

/// Unless `LARP_UPSCALER=off`: the title's FidelityFX upscaler is answered
/// by DLSS or FSR (`larp_gpu::dlss`, `larp_gpu::fsr`): the four
/// FidelityFX imports go to the layer and the title's upscaler pick is
/// detoured to the FidelityFX path. Everything is checked first (the build's
/// hooks, the imports, NGX and AMD's runtime on the host device); each of
/// the two missing is said, and with neither the title is left as it is.
fn dlss(hash: &str, image: &larp_loader::LoadedImage) -> Result<bool> {
    use larp_hle::dlss;
    let mode = larp_game::hooks::hooks(hash).and_then(|h| h.upscaler_mode);
    if !dlss::wanted() {
        if let Some(mode) = mode {
            crate::hooks::upscaler_fallback(image.base(), &mode);
        }
        return Ok(false);
    }
    let not_used = |why: &str| {
        println!("dlss           not used: {why}");
        dlss::not_used(why);
    };
    const DLL: &str = "amd_fidelityfx_loader_xbox";
    let Some(mode) = mode else {
        not_used("no hooks for this build (the upscaler's pick)");
        return Ok(false);
    };
    let imports = [
        ("ffxCreateContext", dlss::create_context as *const () as usize),
        ("ffxDestroyContext", dlss::destroy_context as *const () as usize),
        ("ffxDispatch", dlss::dispatch as *const () as usize),
        ("ffxQuery", dlss::query as *const () as usize),
    ];
    if let Some((missing, _)) = imports.iter().find(|(symbol, _)| image.bound_import(DLL, symbol).is_none()) {
        not_used(&format!("no import {missing}"));
        return Ok(false);
    }
    // Each upscaler readied by itself: one missing leaves the other.
    let mut ready = false;
    for (upscaler, name, prepared) in [
        (dlss::DLSS, "DLSS", dlss::prepare()),
        (dlss::FSR, "FSR", larp_hle::fsr::prepare()),
        (dlss::XESS, "XeSS", larp_hle::xess::prepare()),
    ] {
        match prepared {
            Ok(line) => {
                println!("dlss           {name}: {line}");
                ready = true;
            }
            Err(why) => {
                println!("dlss           {name} not there: {why}");
                dlss::missing(upscaler, &why);
            }
        }
    }
    if !ready {
        crate::hooks::upscaler_fallback(image.base(), &mode);
        not_used("none of DLSS, FSR and XeSS is there");
        return Ok(false);
    }
    // The imports first: only the FidelityFX path calls them, and it is not
    // taken until the pick is detoured. The console's FidelityFX code is
    // never called.
    for (symbol, entry) in imports {
        image.hook_import(DLL, symbol, entry)?;
        tracing::debug!("hook: {symbol} (LARP_UPSCALER)");
    }
    let hooked = crate::hooks::upscaler_mode(image.base(), &mode);
    if hooked {
        // Frame generation goes by the upscaler dispatch's inputs.
        crate::hooks::camera_source(hash, image.base());
        // Each generator's answer: DLSS's where Streamline is set up,
        // AMD's where its runtime loads (`larp_hle::ffx::prepare`).
        for line in larp_hle::dlssfg::prepare() {
            println!("dlss           {line}");
        }
    }
    Ok(hooked && dlss::rr_at_start() && larp_hle::rr::asked())
}

fn apply_denoiser_patches(hash: &str, base: usize, _rr_active: bool) {
    let Some(build) = larp_game::identify(hash) else {
        return;
    };
    let setting = std::env::var("LARP_TITLE_DENOISERS").unwrap_or_default();
    let setting = setting.trim();
    // Keep the title's reflection & shadow denoisers intact by default even
    // when Ray Reconstruction is active: disabling the reflection spatial
    // filters causes car-window red/salmon reflection artifacts and up to
    // 16-34% reflective-scene GPU regressions (PR #930 A/B). Explicit opt-in
    // remains available via `LARP_TITLE_DENOISERS=0` or `=reflections`.
    let (why, lists): (&str, &[&[larp_game::CodePatch]]) = if setting == "0" {
        ("LARP_TITLE_DENOISERS=0", &[build.denoiser_filters, build.denoiser_histories])
    } else if setting.eq_ignore_ascii_case("reflections") {
        ("LARP_TITLE_DENOISERS=reflections", &[build.denoiser_filters])
    } else {
        ("", &[])
    };
    let mut patched = 0usize;
    for list in lists {
        for p in *list {
            // SAFETY: checked `expect` bytes inside the mapped title image before title threads start.
            match unsafe { larp_loader::patch(base + p.rva, p.expect, p.write) } {
                Ok(()) => patched += 1,
                Err(e) => tracing::warn!(patch = p.name, rva = format_args!("{:#x}", p.rva), "{why}: denoiser patch skipped: {e}"),
            }
        }
    }
    if patched > 0 {
        println!("dlss           {why}: patched {patched} title denoiser site(s)");
    }
}

/// The debugging aids (README): scheduled stack dumps.
#[cfg(feature = "diagnostics")]
fn diagnostics() {
    larp_loader::dump_stacks_on_schedule();
    larp_hle::modules::audio::timing_probe();
}

/// DLLs the host or our runtime provide are never taken from the title.
fn title_dll(host: &larp_hle::HostPolicy, dll: &str) -> bool {
    // `bink2scarlett.dll` is a title DLL that `larp-hle::modules::bink` only
    // partially wraps (forwarding to its real exports), so it must still be
    // mapped alongside the title for all unhooked Bink imports.
    if dll.eq_ignore_ascii_case("bink2scarlett.dll") {
        return true;
    }
    !host.allows(dll) && !larp_hle::registry().iter().any(|m| m.serves(dll))
}

/// Title DLLs the title loads itself (`LoadLibrary`) that nothing imports,
/// e.g. The title's upscaler behind its FidelityFX loader.
struct LateDlls {
    host: larp_hle::HostPolicy,
    title_dir: std::path::PathBuf,
    cache_dir: std::path::PathBuf,
    policy: larp_loader::UnimplementedPolicy,
    /// Every title DLL mapped so far, to bind new ones against.
    mapped: std::sync::Mutex<Vec<(String, larp_loader::LoadedImage)>>,
    lock: LoaderLock,
}

impl LateDlls {
    /// Every `LoadLibrary` of the title comes here first. Returns a title
    /// image called `file`, mapping it and the title DLLs it needs first,
    /// binding them and running their `DllMain` on the calling thread, as
    /// the Windows loader would; `None` if `file` is no title image.
    fn load(
        &self,
        file: &str,
        show: impl Fn(&str, larp_loader::BindReport),
    ) -> Result<Option<usize>> {
        use larp_hle::runtime::{forget_image, image_named, set_image_path};
        // Waits while another thread initialises a DLL; a `DllMain` that
        // loads another DLL re-enters.
        self.lock.hold(|| {
            if let Some(base) = image_named(file) {
                return Ok(Some(base));
            }
            let new = {
                let mut mapped = self.mapped.lock().unwrap_or_else(|e| e.into_inner());
                let wanted = |dll: &str| title_dll(&self.host, dll) && image_named(dll).is_none();
                let new = larp_loader::load_title_dll(
                    file,
                    &self.title_dir,
                    &self.cache_dir,
                    &wanted,
                )?;
                let hle = larp_hle::HleResolver::new(self.host.clone());
                let old = larp_loader::WithTitleDlls {
                    inner: &hle,
                    dlls: &mapped,
                };
                let resolver = larp_loader::WithTitleDlls {
                    inner: &old,
                    dlls: &new,
                };
                for (name, dll) in &new {
                    println!(
                        "title dll      {name} at {:#x} (loaded by the title)",
                        dll.base()
                    );
                    show(name, dll.bind_imports(&resolver, self.policy)?);
                    set_image_path(dll.base(), &self.title_dir.join(name));
                }
                // Visible before their `DllMain`s run, which may load more.
                mapped.extend(new.iter().cloned());
                new
            };
            let failed = new.iter().enumerate().find_map(|(i, (name, dll))| {
                // SAFETY: bound above, dependencies attached first.
                let attached = unsafe { dll.attach() };
                attached
                    .err()
                    .map(|e| (i, e.context(format!("attaching {name}"))))
            });
            let Some((i, error)) = failed else {
                return Ok(new.last().map(|(_, dll)| dll.base()));
            };
            // As `LoadLibrary` does when a `DllMain` fails: detach what this
            // load attached (the failed one too) and unmap all of it.
            let bases: Vec<_> = new.iter().map(|(_, d)| d.base()).collect();
            self.mapped
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|(_, d)| !bases.contains(&d.base()));
            for (_, done) in new[..=i].iter().rev() {
                // SAFETY: attached (or failing to) on this thread just now.
                unsafe { done.detach() };
            }
            for (_, dll) in new {
                forget_image(dll.base());
                // SAFETY: detached, and no title code holds it yet.
                unsafe { dll.unload() };
            }
            Err(error)
        })
    }
}

/// The Windows loader lock's shape: one thread at a time, re-entered by
/// the thread that holds it.
#[derive(Default)]
struct LoaderLock {
    owner: std::sync::Mutex<(Option<std::thread::ThreadId>, usize)>,
    free: std::sync::Condvar,
}

impl LoaderLock {
    fn hold<T>(&self, f: impl FnOnce() -> T) -> T {
        struct Unlock<'a>(&'a LoaderLock);
        impl Drop for Unlock<'_> {
            fn drop(&mut self) {
                let mut owner = self.0.owner.lock().unwrap_or_else(|e| e.into_inner());
                owner.1 -= 1;
                if owner.1 == 0 {
                    owner.0 = None;
                    self.0.free.notify_one();
                }
            }
        }
        let me = std::thread::current().id();
        {
            let mut owner = self.owner.lock().unwrap_or_else(|e| e.into_inner());
            while owner.0.is_some_and(|o| o != me) {
                owner = self.free.wait(owner).unwrap_or_else(|e| e.into_inner());
            }
            *owner = (Some(me), owner.1 + 1);
        }
        let _unlock = Unlock(self);
        f()
    }
}

/// Prevents Windows display sleep and screensavers while the title runs
/// (especially on gamepad / cutscenes where no mouse/keyboard events arrive).
struct SleepInhibitGuard;

impl SleepInhibitGuard {
    const ES_CONTINUOUS: u32 = 0x8000_0000;
    const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
    const ES_DISPLAY_REQUIRED: u32 = 0x0000_0002;

    fn set_state(flags: u32) {
        unsafe extern "system" {
            fn SetThreadExecutionState(es_flags: u32) -> u32;
        }
        // SAFETY: Win32 kernel32 call with valid documented flags.
        unsafe {
            SetThreadExecutionState(flags);
        }
    }

    fn acquire() -> Self {
        Self::set_state(Self::ES_CONTINUOUS | Self::ES_SYSTEM_REQUIRED | Self::ES_DISPLAY_REQUIRED);
        Self
    }
}

impl Drop for SleepInhibitGuard {
    fn drop(&mut self) {
        Self::set_state(Self::ES_CONTINUOUS);
    }
}

/// Installs on-screen button prompts (PC keyboard key caps, PlayStation, or stock Xbox).
/// `LARP_PROMPTS` overrides; otherwise `Prompts` in `bindings.ini` (`auto` selects PC
/// keyboard key caps whenever `bindings.ini` is active).
fn install_prompts(image: &larp_loader::LoadedImage, hash: &str) {
    use larp_game::prompts::Style;
    use larp_hle::modules::gameinput::mnk::{self, PromptMode};
    enum SelectedPrompts {
        Auto,
        Fixed(Style),
        Off,
    }
    let env_style = std::env::var("LARP_PROMPTS")
        .ok()
        .map(|s| s.trim().to_ascii_lowercase());
    let selected = match env_style.as_deref() {
        Some("0" | "off" | "xbox" | "none") => SelectedPrompts::Off,
        Some("playstation" | "ps" | "dualsense") => SelectedPrompts::Fixed(Style::PlayStation),
        Some("keys" | "keycaps" | "keyboard" | "kb") => SelectedPrompts::Fixed(Style::KeyCaps),
        Some("auto") => SelectedPrompts::Auto,
        _ => match (mnk::enabled(), mnk::prompt_mode()) {
            (true, PromptMode::Keys) => SelectedPrompts::Fixed(Style::KeyCaps),
            (true, PromptMode::PlayStation) => SelectedPrompts::Fixed(Style::PlayStation),
            (true, PromptMode::Xbox) => SelectedPrompts::Off,
            (true, PromptMode::Auto) | (false, _) => SelectedPrompts::Auto,
        },
    };
    if mnk::enabled() {
        larp_game::prompts::use_bound_keys(mnk::bound_keys());
    }
    let Some(b) = larp_game::identify(hash) else {
        return;
    };
    let (label, styles, pick): (&str, Vec<Style>, larp_game::prompts::hook::Pick) = match selected {
        SelectedPrompts::Auto => {
            let at_start = if larp_hle::modules::gameinput::playstation::connected() {
                Some(Style::PlayStation)
            } else if larp_hle::modules::gameinput::xinput_connected() {
                None
            } else if mnk::enabled() {
                Some(Style::KeyCaps)
            } else {
                None
            };
            let pick = Box::new(move || {
                use larp_hle::modules::gameinput::LastInput;
                match larp_hle::modules::gameinput::last_input() {
                    None => at_start,
                    Some(LastInput::KeyboardMouse) => Some(Style::KeyCaps),
                    Some(LastInput::PlayStationPad) => Some(Style::PlayStation),
                    Some(LastInput::Pad) => None,
                }
            });
            ("live auto (KBM / PlayStation / Xbox)", vec![Style::KeyCaps, Style::PlayStation], pick)
        }
        SelectedPrompts::Fixed(style) => {
            let label = match style {
                Style::PlayStation => "PlayStation symbols",
                Style::KeyCaps => "Keyboard key caps",
            };
            (label, vec![style], Box::new(move || Some(style)))
        }
        SelectedPrompts::Off => return,
    };
    // SAFETY: image is mapped and no title threads run yet.
    match unsafe { larp_game::prompts::hook::install(image, b.key_prompts, styles, pick) } {
        Ok(()) => println!("prompts        {label}: hook placed"),
        Err(refused) => println!("prompts        {label}: {refused}"),
    }
}

/// Installs the Indonesian (`id-ID`) runtime text translation hook and/or
/// opt-in English string capture (`LARP_TEXT_DUMP=1`) on known builds.
fn install_localization(image: &larp_loader::LoadedImage, hash: &str, data_dir: &Path) {
    let lang_env = std::env::var("LARP_GAME_LANGUAGE").ok();
    let dump_env = std::env::var("LARP_TEXT_DUMP").ok();
    let enable_id = larp_game::localize::is_indonesian_locale(lang_env.as_deref());
    let enable_dump = larp_game::localize::text_dump_enabled(dump_env.as_deref());
    if !enable_id && !enable_dump {
        return;
    }
    if larp_game::identify(hash).is_none() {
        tracing::warn!("localize: build not recognized, skipping text hook");
        return;
    }
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let dicts = larp_game::localize::dictionary_paths(exe_dir.as_deref(), data_dir);
    let capture_path = enable_dump.then(|| data_dir.join("lang").join("en-US.captured.json"));
    // SAFETY: image is mapped and no title threads run yet.
    match unsafe {
        larp_game::localize::install(image, enable_id, enable_dump, &dicts, capture_path.clone())
    } {
        Ok(count) => {
            if enable_id {
                println!("localize       Bahasa Indonesia (id-ID): hook placed ({count} entries)");
            }
            if let Some(path) = capture_path {
                println!("localize       text capture active -> {}", path.display());
            }
        }
        Err(err) => {
            println!("localize       hook skipped ({err})");
            tracing::warn!(%err, "localize: failed to place string_assign detour");
        }
    }
}

fn parse_profile_to_console(raw: &str) -> Option<larp_hle::console::Console> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "2" | "xbox-x" | "xbox-series-x" | "series-x" | "high" | "ultra" => {
            Some(larp_hle::console::Console::XboxX)
        }
        "1" | "xbox-s" | "xbox-series-s" | "series-s" | "balanced" | "med" | "medium"
        | "pc-optimized" => Some(larp_hle::console::Console::XboxS),
        "0" | "low" | "low-end" | "lowend" | "ultra-light" | "potato" | "handheld"
        | "pascal-4gb" => Some(larp_hle::console::Console::Low),
        _ => None,
    }
}

fn read_ini_performance_profile(text: &str) -> Option<String> {
    let mut found = None;
    for line in text.lines() {
        let stripped = line.split([';', '#']).next().unwrap_or("").trim();
        if stripped.is_empty() {
            continue;
        }
        if let Some((k, v)) = stripped.split_once('=')
            && k.trim().eq_ignore_ascii_case("performance_profile")
        {
            let val = v.trim();
            if val.eq_ignore_ascii_case("default") || val.is_empty() {
                found = None;
            } else {
                found = Some(val.to_owned());
            }
        }
    }
    found
}

fn activate_profile_flags(raw: &str) {
    match raw.trim().to_ascii_lowercase().as_str() {
        "handheld" => larp_hle::console::enable_handheld(),
        "pascal-4gb" => larp_hle::console::enable_pascal_4gb(),
        _ => {}
    }
}

fn resolve_console(
    cli_console: Option<Console>,
    env_profile: Option<&str>,
    settings_path: &Path,
) -> larp_hle::console::Console {
    if let Some(c) = cli_console {
        return match c {
            Console::Low => larp_hle::console::Console::Low,
            Console::Handheld => {
                larp_hle::console::enable_handheld();
                larp_hle::console::Console::Low
            }
            Console::Pascal4Gb => {
                larp_hle::console::enable_pascal_4gb();
                larp_hle::console::Console::Low
            }
            Console::XboxS => larp_hle::console::Console::XboxS,
            Console::XboxX => larp_hle::console::Console::XboxX,
        };
    }
    if let Some(raw) = env_profile
        && let Some(env_val) = parse_profile_to_console(raw)
    {
        activate_profile_flags(raw);
        return env_val;
    }
    if let Ok(text) = std::fs::read_to_string(settings_path)
        && let Some(raw) = read_ini_performance_profile(&text)
        && let Some(ini_val) = parse_profile_to_console(&raw)
    {
        activate_profile_flags(&raw);
        return ini_val;
    }
    larp_hle::console::Console::XboxS
}

#[cfg(test)]
mod console_profile_tests {
    use super::*;

    #[test]
    fn settings_ini_performance_profile_maps_to_real_console_mode() {
        assert_eq!(parse_profile_to_console("xbox-x"), Some(larp_hle::console::Console::XboxX));
        assert_eq!(parse_profile_to_console("high"), Some(larp_hle::console::Console::XboxX));
        assert_eq!(parse_profile_to_console("xbox-s"), Some(larp_hle::console::Console::XboxS));
        assert_eq!(parse_profile_to_console("balanced"), Some(larp_hle::console::Console::XboxS));
        assert_eq!(parse_profile_to_console("low"), Some(larp_hle::console::Console::Low));
        assert_eq!(parse_profile_to_console("low-end"), Some(larp_hle::console::Console::Low));
        assert_eq!(
            read_ini_performance_profile("[picture]\n; comment\nperformance_profile = xbox-x\n").as_deref(),
            Some("xbox-x")
        );
        assert_eq!(
            read_ini_performance_profile("[picture]\nperformance_profile = default\n"),
            None
        );
        // Explicit CLI --console always wins over env/ini.
        assert_eq!(
            resolve_console(Some(Console::XboxS), Some("xbox-x"), Path::new("missing.ini")),
            larp_hle::console::Console::XboxS
        );
        // Env LARP_PROFILE resolves when CLI is omitted.
        assert_eq!(
            resolve_console(None, Some("xbox-x"), Path::new("missing.ini")),
            larp_hle::console::Console::XboxX
        );
        assert_eq!(
            resolve_console(None, Some("xbox-s"), Path::new("missing.ini")),
            larp_hle::console::Console::XboxS
        );
        assert_eq!(
            resolve_console(None, Some("low"), Path::new("missing.ini")),
            larp_hle::console::Console::Low
        );
        // Default fallback is Xbox S.
        assert_eq!(
            resolve_console(None, None, Path::new("missing.ini")),
            larp_hle::console::Console::XboxS
        );
    }
}
