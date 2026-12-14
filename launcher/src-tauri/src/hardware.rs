use serde::Serialize;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub gpu: Option<String>,
    vram_bytes: Option<usize>,
    shared_vram_bytes: Option<usize>,
    ram_bytes: Option<u64>,
    vendor_id: Option<u32>,
    is_uma: bool,
    logical_cores: usize,
    os: String,
}

#[cfg(windows)]
pub fn detect() -> Hardware {
    static CACHED: std::sync::OnceLock<Hardware> = std::sync::OnceLock::new();
    CACHED.get_or_init(detect_uncached).clone()
}

#[cfg(windows)]
fn detect_uncached() -> Hardware {
    use windows::{
        Wdk::System::SystemServices::RtlGetVersion,
        Win32::{
            Graphics::Dxgi::{
                CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIFactory1, IDXGIFactory6,
            },
            System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX, OSVERSIONINFOW},
        },
        core::Interface,
    };

    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // DXGI fills the adapter descriptor and ntdll fills the sized version structure.
    let adapter = unsafe {
        CreateDXGIFactory1::<IDXGIFactory1>()
            .ok()
            .and_then(|factory| {
                let preferred = factory.cast::<IDXGIFactory6>().ok();
                (0..)
                    .map_while(|index| {
                        preferred
                            .as_ref()
                            .map_or_else(
                                || factory.EnumAdapters1(index),
                                |factory| {
                                    factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                                        index,
                                        DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                                    )
                                },
                            )
                            .ok()
                    })
                    .filter_map(|adapter| adapter.GetDesc1().ok())
                    .filter(|desc| desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
                    .find(|desc| {
                        desc.DedicatedVideoMemory > 0
                            || matches!(desc.VendorId, 0x10de | 0x1002 | 0x8086)
                    })
            })
    };
    let mut mem = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    let ram_bytes = unsafe { GlobalMemoryStatusEx(&mut mem) }
        .ok()
        .map(|()| mem.ullTotalPhys);
    let is_uma = adapter.as_ref().is_some_and(|desc| {
        desc.DedicatedVideoMemory < (2usize << 30) && desc.SharedSystemMemory >= (2usize << 30)
    });
    let os = if unsafe { RtlGetVersion(&mut version) }.is_ok() {
        let name = if version.dwBuildNumber >= 22000 {
            "Windows 11"
        } else {
            "Windows"
        };
        format!(
            "{name} · {}.{}.{}",
            version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber
        )
    } else {
        "Windows".into()
    };
    Hardware {
        gpu: adapter.as_ref().map(|desc| {
            String::from_utf16_lossy(&desc.Description)
                .trim_end_matches('\0')
                .to_owned()
        }),
        vram_bytes: adapter.as_ref().map(|desc| desc.DedicatedVideoMemory),
        shared_vram_bytes: adapter.as_ref().map(|desc| desc.SharedSystemMemory),
        ram_bytes,
        vendor_id: adapter.as_ref().map(|desc| desc.VendorId),
        is_uma,
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os,
    }
}

#[cfg(not(windows))]
pub fn detect() -> Hardware {
    Hardware {
        gpu: None,
        vram_bytes: None,
        shared_vram_bytes: None,
        ram_bytes: None,
        vendor_id: None,
        is_uma: false,
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os: std::env::consts::OS.to_owned(),
    }
}
