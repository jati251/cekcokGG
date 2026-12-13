//! AMD Radeon Anti-Lag 2 integration scaffold (`LARP_ANTILAG`).
//!
//! On AMD GPUs (`VendorId == 0x1002`), probes whether `amdxc64.dll` exports
//! `AmdExtD3DCreateInterface` and tracks the frame pacing / FPS-cap state
//! alongside NVIDIA Reflex ([`crate::reflex`]) and Intel XeLL.
//!
//! NOTE: Invoking `IAmdExtAntiLagApi::UpdateAntiLagState` requires AMD's
//! official `ffx_antilag2_dx12.h` ABI header (compiled as a small C++ shim
//! beside `d3d12ma/` in `build.rs`). This module avoids unverified raw COM
//! vtable calls so it is safe to run on every AMD driver version today.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::OnceLock;

use windows::core::GUID;

/// `IAmdExtAntiLagApi` COM interface GUID (`amdxc64.dll` extension interface).
pub const IID_AMD_EXT_ANTI_LAG_API: GUID = GUID::from_u128(0x4408_5fbe_e839_40c5_bf38_0ebc_5ab4_d0a6);

/// `IFfxAntiLag2Data` swapchain metadata GUID (AMD FidelityFX Anti-Lag 2 SDK).
pub const IID_FFX_ANTI_LAG2_DATA: GUID = GUID::from_u128(0x5083_ae5b_8070_4fca_8ee5_3582_dd36_7d13);

/// User preference parsed from `LARP_ANTILAG`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Automatically probe on AMD GPUs (`VendorId == 0x1002`).
    Auto,
    /// Force probing even if vendor detection is unexpected.
    On,
    /// Explicitly disabled.
    Off,
}

/// Parses `LARP_ANTILAG` (`auto` default | `1|on|true|yes` | `0|off|false|no`).
pub fn parse_mode(raw: Option<&str>) -> Mode {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("1" | "on" | "true" | "yes" | "enabled") => Mode::On,
        Some("0" | "off" | "false" | "no" | "disabled") => Mode::Off,
        _ => Mode::Auto,
    }
}

/// Resolved Anti-Lag 2 mode (`LARP_ANTILAG`).
pub fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| parse_mode(std::env::var("LARP_ANTILAG").ok().as_deref()))
}

/// Whether probing should run for the given `mode` and AMD adapter flag.
pub const fn should_probe(mode: Mode, is_amd: bool) -> bool {
    match mode {
        Mode::Off => false,
        Mode::On => true,
        Mode::Auto => is_amd,
    }
}

static PROBED: AtomicBool = AtomicBool::new(false);
static EXTENSION_EXPORT_FOUND: AtomicBool = AtomicBool::new(false);
static MIN_INTERVAL_US: AtomicU32 = AtomicU32::new(0);

/// Probes `amdxc64.dll` for `AmdExtD3DCreateInterface` when enabled on AMD GPUs.
/// Safe to call once during `Host::new`; never loads external DLLs or calls
/// unverified COM vtable slots.
pub fn init(is_amd: bool) {
    let m = mode();
    if !should_probe(m, is_amd) {
        return;
    }
    if PROBED.swap(true, Relaxed) {
        return;
    }
    let found = probe_amd_extension_export();
    EXTENSION_EXPORT_FOUND.store(found, Relaxed);
    tracing::info!(
        mode = ?m,
        is_amd,
        amd_ext_export = found,
        shim_linked = false,
        "AMD Anti-Lag 2: scaffold probed (link ffx_antilag2_dx12.h shim to activate pacing)"
    );
}

#[cfg(windows)]
fn probe_amd_extension_export() -> bool {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    // SAFETY: static null-terminated ASCII module and export names; read-only lookup.
    unsafe {
        let module = GetModuleHandleA(c"amdxc64.dll".as_ptr().cast());
        if module.is_null() {
            return false;
        }
        GetProcAddress(module, c"AmdExtD3DCreateInterface".as_ptr().cast()).is_some()
    }
}

#[cfg(not(windows))]
fn probe_amd_extension_export() -> bool {
    false
}

/// Records the requested minimum frame interval (microseconds) for future
/// `IAmdExtAntiLagApi::UpdateAntiLagState` submission.
pub fn set_minimum_interval_us(us: u32) {
    MIN_INTERVAL_US.store(us, Relaxed);
}

/// Returns a short diagnostic string describing current Anti-Lag 2 scaffold state.
pub fn status_line() -> String {
    if !PROBED.load(Relaxed) {
        return "AMD Anti-Lag 2: inactive".to_string();
    }
    let found = EXTENSION_EXPORT_FOUND.load(Relaxed);
    let interval_us = MIN_INTERVAL_US.load(Relaxed);
    format!(
        "AMD Anti-Lag 2: export={} shim=pending min_interval_us={interval_us}",
        if found { "found" } else { "absent" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_mode_handles_auto_on_off_and_aliases() {
        assert_eq!(parse_mode(None), Mode::Auto);
        assert_eq!(parse_mode(Some("")), Mode::Auto);
        assert_eq!(parse_mode(Some("auto")), Mode::Auto);
        assert_eq!(parse_mode(Some("1")), Mode::On);
        assert_eq!(parse_mode(Some("ON")), Mode::On);
        assert_eq!(parse_mode(Some("true")), Mode::On);
        assert_eq!(parse_mode(Some("0")), Mode::Off);
        assert_eq!(parse_mode(Some("off")), Mode::Off);
        assert_eq!(parse_mode(Some("false")), Mode::Off);
    }

    #[test]
    fn should_probe_respects_mode_and_vendor() {
        assert!(!should_probe(Mode::Auto, false));
        assert!(should_probe(Mode::Auto, true));
        assert!(should_probe(Mode::On, false));
        assert!(should_probe(Mode::On, true));
        assert!(!should_probe(Mode::Off, true));
        assert!(!should_probe(Mode::Off, false));
    }

    #[test]
    fn guids_match_amd_gpuopen_constants() {
        assert_eq!(IID_AMD_EXT_ANTI_LAG_API.data1, 0x4408_5fbe);
        assert_eq!(IID_FFX_ANTI_LAG2_DATA.data1, 0x5083_ae5b);
    }
}
