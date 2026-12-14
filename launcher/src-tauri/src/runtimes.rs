use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use reqwest::blocking::Client;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tempfile::NamedTempFile;
use zip::ZipArchive;

use crate::{
    config::LaunchOptions,
    settings::{DEFAULT, Values},
};

const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
const MAX_MEMBER: u64 = 192 * 1024 * 1024;

struct Member {
    name: &'static str,
    in_archive: &'static str,
    sha256: &'static str,
}

impl Member {
    const fn new(name: &'static str, in_archive: &'static str, sha256: &'static str) -> Self {
        Self {
            name,
            in_archive,
            sha256,
        }
    }
}

enum Source {
    Archive {
        url: &'static str,
        pin: Option<&'static str>,
    },
    Files {
        base: &'static str,
    },
}

struct Package {
    id: &'static str,
    title: &'static str,
    detail: &'static str,
    folder: &'static str,
    source: Source,
    members: &'static [Member],
}

const PACKAGES: &[Package] = &[
    Package {
        id: "agility",
        title: "Direct3D 12 Agility SDK 1.620.2",
        detail: "Microsoft’s Direct3D 12 runtime.",
        folder: "D3D12",
        source: Source::Archive {
            url: "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.d3d12/1.620.2/microsoft.direct3d.d3d12.1.620.2.nupkg",
            pin: None,
        },
        members: &[
            Member::new(
                "D3D12Core.dll",
                "build/native/bin/x64/D3D12Core.dll",
                "70A6D47D335B4A15180544C01A35B84474522A369DC582D85FE057313A3AEAA0",
            ),
            Member::new(
                "LICENSE.txt",
                "LICENSE.txt",
                "c30b054818f141f016901bbb6260069bed3bdb0ee30bbad52f389258ec1a50af",
            ),
        ],
    },
    Package {
        id: "sdl",
        title: "SDL3 3.4.20",
        detail: "Window and controller support.",
        folder: "",
        source: Source::Archive {
            url: "https://github.com/libsdl-org/SDL/releases/download/release-3.4.20/SDL3-3.4.20-win32-x64.zip",
            pin: None,
        },
        members: &[
            Member::new(
                "SDL3.dll",
                "SDL3.dll",
                "66844F10251CC1C10619ED5D8E4E3224F564900EE6D69BA87D63DE782ADDAE40",
            ),
            Member::new(
                "LICENSE.txt",
                "LICENSE.txt",
                "1c040b8271b37e5076359f8fd54240e371114112924d2df81ef87c7d6a1dfdfd",
            ),
        ],
    },
    Package {
        id: "dlss",
        title: "NVIDIA DLSS 310.9.16",
        detail: "DLSS upscaling for GeForce RTX.",
        folder: "dlss",
        source: Source::Files {
            base: "https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel",
        },
        members: &[Member::new(
            "nvngx_dlss.dll",
            "",
            "d00b5b0ab29c3ca101b70c3a5ecb3a01b7ef33766a3383a28a18623083e6123e",
        )],
    },
    Package {
        id: "dlss-rr",
        title: "NVIDIA DLSS Ray Reconstruction 310.9.16",
        detail: "DLSS Ray Reconstruction denoiser (nvngx_dlssd.dll) for GeForce RTX.",
        folder: "dlss",
        source: Source::Files {
            base: "https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel",
        },
        members: &[Member::new(
            "nvngx_dlssd.dll",
            "",
            "b49435ae346f227feafe7bbe937d88277ea0ee7323975ec06488f377fdb46cee",
        )],
    },
    Package {
        id: "dlss-int8",
        title: "DLSS INT8 Accelerator 0.4.3-bugfix2",
        detail: "Hardware INT8 Tensor Core acceleration for DLSS SR & Ray Reconstruction on GeForce RTX 20/30 (sdli1995/dlssg_for_sm86).",
        folder: "dlss-int8",
        source: Source::Archive {
            url: "https://github.com/sdli1995/dlssg_for_sm86/releases/download/0.4.3-bugfix2/dlssg-release-0.4.3-bugfix2-x64.zip",
            pin: Some("032735c063d372d52961ca4583d449fa2f800be74d5d6373da3ee9b574bc0860"),
        },
        members: &[
            // Use a private name so Windows only loads the DLL when VODKA requests it.
            Member::new(
                "dlssg_sm86.dll",
                "version.dll",
                "898190fe1521027cd6b3a2a881a2558a993be7dbf9c94ec90c6128e36f634a56",
            ),
            Member::new(
                "dlssg_sm86/backend/sm86_backend.dll",
                "dlssg_sm86/backend/sm86_backend.dll",
                "2e73ff16db16cf75bd9aecfdbe918520c112db4595572602bab0be311e472fdb",
            ),
            Member::new(
                "dlssg_sm86/kernels/fg_kernels.dll",
                "dlssg_sm86/kernels/fg_kernels.dll",
                "1b98a185873edefbfac0fbc2874b1da85289b84c963d340f87c7cc5e7eaff7b3",
            ),
            Member::new(
                "dlssg_sm86/runtime/nvngx_dlssg.dll",
                "dlssg_sm86/runtime/nvngx_dlssg.dll",
                "cadee1aa6db3907babdc3285da2aebc4553d92b89c38ba3eae8abd8bba1bea72",
            ),
            Member::new(
                "dlssg_sm86/sr/nvngx_dlss.dll",
                "dlssg_sm86/sr/nvngx_dlss.dll",
                "858ccff96360c3098db9264cd6f13d04a027e09b6ce7ad5bbc297570e824b4f2",
            ),
            Member::new(
                "dlssg_sm86/sr/sr_kernels.dll",
                "dlssg_sm86/sr/sr_kernels.dll",
                "da77fb2ee39137145545511b68a179c85942b32615ddc615dcc4807a9c48801c",
            ),
            Member::new(
                "dlssg_sm86/rr/nvngx_dlssd.dll",
                "dlssg_sm86/rr/nvngx_dlssd.dll",
                "8be37e0da7a04852a84e45315f7d231ca59a3c3c71f6b4ea9680e883966b3cbf",
            ),
            Member::new(
                "dlssg_sm86/rr/rr_kernels.dll",
                "dlssg_sm86/rr/rr_kernels.dll",
                "66450c1e516c8341323adb95eb4b872b8165ee6bec0edc0c7919368c94d4cc7a",
            ),
            Member::new(
                "THIRD_PARTY_NOTICES.txt",
                "THIRD_PARTY_NOTICES.txt",
                "4963071aad4988b4b2323a35eb36ae0fbb23faba3d50be03cf0d85313f5206b9",
            ),
        ],
    },
    Package {
        id: "fsr",
        title: "AMD FidelityFX 2.4.0",
        detail: "FSR upscaling and universal 2× frame generation for any Direct3D 12 GPU.",
        folder: "fsr",
        source: Source::Files {
            base: "https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/raw/7539ae8b6568ad29ed78a753404351daf3b5cca7/Kits/FidelityFX/signedbin",
        },
        members: &[
            Member::new(
                "amd_fidelityfx_loader_dx12.dll",
                "",
                "e2191d3c0828be45eb8affd4e3ec0378f2293adc345b772a7170edcf3b021ecb",
            ),
            Member::new(
                "amd_fidelityfx_upscaler_dx12.dll",
                "",
                "aad4fccccb29084a655f9a4f9f613bd22c8c03fb4a0f8840148cc6543b4ccace",
            ),
            Member::new(
                "amd_fidelityfx_framegeneration_dx12.dll",
                "",
                "e6843252f58b0341a0d80f6a20bc0d840643ee95bc48c22cac08745344577bb6",
            ),
        ],
    },
    Package {
        id: "xess",
        title: "Intel XeSS 3.0.2",
        detail: "XeSS Super Resolution and Frame Generation + XeLL (2× on NVIDIA/AMD, 2×–4× on Intel Arc).",
        folder: "xess",
        source: Source::Archive {
            url: "https://github.com/intel/xess/releases/download/v3.0.2/XeSS_SDK_3.0.2.zip",
            pin: Some("88b8a373f30e33f3558a77a93e634f11b8132fc3047ea1a8edeead32b8471990"),
        },
        members: &[
            Member::new(
                "libxess.dll",
                "bin/libxess.dll",
                "251659dd84a3e84de67c886a4186e01f3eca49b00641906fe38bb6b807e5d5b7",
            ),
            Member::new(
                "libxess_fg.dll",
                "bin/libxess_fg.dll",
                "ec5e0c65e075570c6ede72618bb666d0be0c2e10b2ea9762c0fe8cb8e375ab27",
            ),
            Member::new(
                "libxell.dll",
                "bin/libxell.dll",
                "d2030dcd694fda8f2ec7e044b13e6db8f0b56d4ba9113a5efad334e3f3ded8c7",
            ),
            Member::new(
                "LICENSE.txt",
                "LICENSE.txt",
                "784be42c39a4a4d03cf85d88e15e59d75828fca773ce45b8dbfffbd7eaf208df",
            ),
        ],
    },
    Package {
        id: "streamline",
        title: "NVIDIA Streamline 2.14.16",
        detail: "Native DLSS frame generation and Reflex (RTX 40/50 native; RTX 20/30 with MFG-Unlocker).",
        folder: "streamline",
        source: Source::Archive {
            url: "https://github.com/NVIDIA-RTX/Streamline/releases/download/v2.14.16/streamline-sdk-v2.14.16.zip",
            pin: Some("32041e51db0cab709a271b72a352281b690c2abbd669a827809401a5dd23956b"),
        },
        // Member pins come from the archive verified against the release pin above.
        members: &[
            Member::new(
                "sl.interposer.dll",
                "bin/x64/sl.interposer.dll",
                "b1d7395aebd7b9722841d64dcf7433680020b6a8e421f851c16d5ba0c2182edf",
            ),
            Member::new(
                "sl.common.dll",
                "bin/x64/sl.common.dll",
                "38eea3b4209afc455636ea372b5933d65fcc13becec6c84d101dcfc4d8648f75",
            ),
            Member::new(
                "sl.dlss_g.dll",
                "bin/x64/sl.dlss_g.dll",
                "3ed9538df724993bea8a050195a6a78b9c8c8a566d5b05ade477aab3c390e90f",
            ),
            Member::new(
                "sl.reflex.dll",
                "bin/x64/sl.reflex.dll",
                "443577e869352436ff7ec8f4d9c90418d3e95368436ce219261e0f4f07a38122",
            ),
            Member::new(
                "sl.pcl.dll",
                "bin/x64/sl.pcl.dll",
                "5698c38e722318681f215c9fe68e45b9bedd51378acc699d8eee26e961e57770",
            ),
            Member::new(
                "nvngx_dlssg.dll",
                "bin/x64/nvngx_dlssg.dll",
                "8d59d49b36410dd6b62fef2503a5871d347415bd85d943fa0848563a95dd50c7",
            ),
        ],
    },
    Package {
        id: "mfg",
        title: "Universal MFG-Unlocker 1.7.3",
        detail: "Unlocks native Streamline DLSS Frame Generation (2×–4×) on GeForce RTX 20/30/40 series (dashdogy/MFG-Unlocker).",
        folder: "mfg",
        source: Source::Archive {
            url: "https://github.com/dashdogy/MFG-Unlocker/releases/download/v1.7.3/MFGUnlocker-v1.7.3.zip",
            pin: Some("004a22747fd00aa0ea906b5d9a6f2f7ef35578631b7f3849da73cba811cd1222"),
        },
        members: &[Member::new(
            "MFGUnlocker.dll",
            "MFGUnlocker.dll",
            "ae31d1d40ad47c017e7a61c94b40ee828475ebc544bf4a84711c70b7fa46db7c",
        )],
    },
];

#[derive(Clone, Copy, PartialEq, Serialize)]
enum State {
    Verified,
    Installed,
    Missing,
}

#[derive(Serialize)]
pub struct Status {
    id: &'static str,
    title: &'static str,
    detail: &'static str,
    folder: &'static str,
    status: State,
    missing: Vec<&'static str>,
    mismatched: Vec<&'static str>,
}

#[derive(Clone, Serialize)]
struct Progress<'a> {
    id: &'static str,
    message: &'a str,
    bytes: u64,
    total: Option<u64>,
}

fn progress(app: &AppHandle, package: &Package, message: &str, bytes: u64, total: Option<u64>) {
    let _ = app.emit(
        "runtime-progress",
        Progress {
            id: package.id,
            message,
            bytes,
            total,
        },
    );
}

fn hash(source: impl Read) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut source.take(MAX_DOWNLOAD + 1), &mut hash).and_then(|bytes| {
        if bytes > MAX_DOWNLOAD {
            Err(std::io::Error::other("File exceeds the download limit"))
        } else {
            Ok(bytes)
        }
    })?;
    Ok(format!("{:x}", hash.finalize()))
}

fn verify(actual: &str, expected: &str, file: &str) -> Result<()> {
    ensure!(
        actual.eq_ignore_ascii_case(expected),
        "SHA-256 mismatch for {file}. Expected {expected}, received {actual}"
    );
    Ok(())
}

fn status(root: &Path, package: &Package) -> Status {
    let dir = root.join(package.folder);
    let mut missing = Vec::new();
    let mut mismatched = Vec::new();
    for member in package.members {
        let file = dir.join(member.name);
        if !file.is_file() {
            missing.push(member.name);
        } else if !File::open(file)
            .ok()
            .and_then(|file| hash(file).ok())
            .is_some_and(|actual| actual.eq_ignore_ascii_case(member.sha256))
        {
            mismatched.push(member.name);
        }
    }
    let status = if !missing.is_empty() {
        State::Missing
    } else if !mismatched.is_empty() {
        State::Installed
    } else {
        State::Verified
    };
    Status {
        id: package.id,
        title: package.title,
        detail: package.detail,
        folder: package.folder,
        status,
        missing,
        mismatched,
    }
}

pub fn list(root: Option<&Path>) -> Vec<Status> {
    PACKAGES
        .iter()
        .map(|package| {
            if let Some(root) = root {
                status(root, package)
            } else {
                Status {
                    id: package.id,
                    title: package.title,
                    detail: package.detail,
                    folder: package.folder,
                    status: State::Missing,
                    missing: package.members.iter().map(|file| file.name).collect(),
                    mismatched: Vec::new(),
                }
            }
        })
        .collect()
}

// reqwest's outer display often contains only the URL. Classify the causes
// without sending network details or URL parameters to the UI (#819).
fn transfer_problem(error: &(dyn std::error::Error + 'static)) -> String {
    let mut cause = Some(error);
    let mut connection = false;
    while let Some(err) = cause {
        if let Some(request) = err.downcast_ref::<reqwest::Error>() {
            if let Some(code) = request.status() {
                return format!("HTTP error {}.", code.as_u16());
            }
            if request.is_timeout() {
                return "Connection timed out.".into();
            }
            connection |= request.is_connect();
        } else {
            let text = err.to_string().to_ascii_lowercase();
            if text.contains("certificate") || text.contains("unknownissuer") {
                return "Certificate verification failed.".into();
            }
            if text.contains("dns") || text.contains("failed to lookup address") {
                return "DNS lookup failed.".into();
            }
            if err
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut)
            {
                return "Connection timed out.".into();
            }
        }
        cause = err.source();
    }
    if connection {
        "Connection failed."
    } else {
        "Network request failed."
    }
    .into()
}

fn download(
    app: &AppHandle,
    client: &Client,
    package: &Package,
    dir: &Path,
    url: &str,
    name: &str,
) -> Result<NamedTempFile> {
    let problem = |error: &(dyn std::error::Error + 'static)| {
        anyhow::anyhow!("Could not download {}. {}", package.title, transfer_problem(error))
    };
    let mut response = client
        .get(url)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|error| problem(&error))?;
    let total = response.content_length();
    ensure!(
        total.is_none_or(|bytes| bytes <= MAX_DOWNLOAD),
        "{name} exceeds the download size limit"
    );
    let mut file = NamedTempFile::new_in(dir)?;
    let mut buffer = vec![0u8; 128 * 1024];
    let mut bytes = 0;
    let mut last = Instant::now();
    progress(app, package, name, 0, total);
    loop {
        let read = response.read(&mut buffer).map_err(|error| problem(&error))?;
        if read == 0 {
            break;
        }
        bytes += read as u64;
        ensure!(
            bytes <= MAX_DOWNLOAD,
            "{name} exceeds the download size limit"
        );
        file.write_all(&buffer[..read])?;
        if last.elapsed() >= Duration::from_millis(100) {
            progress(app, package, name, bytes, total);
            last = Instant::now();
        }
    }
    progress(app, package, name, bytes, total);
    file.seek(SeekFrom::Start(0))?;
    Ok(file)
}

fn stage(mut source: impl Read, parent: &Path, member: &Member) -> Result<NamedTempFile> {
    // Stage on the runtime filesystem so persisting into a subdirectory is atomic.
    let mut output = NamedTempFile::new_in(parent)?;
    let bytes = std::io::copy(&mut source.by_ref().take(MAX_MEMBER + 1), &mut output)?;
    ensure!(
        bytes <= MAX_MEMBER,
        "{} exceeds the file size limit",
        member.name
    );
    output.seek(SeekFrom::Start(0))?;
    verify(&hash(&mut output)?, member.sha256, member.name)?;
    output.as_file().sync_all()?;
    Ok(output)
}

type Staged<'a> = Vec<(&'a Member, NamedTempFile)>;

fn extract<'a>(
    mut archive: impl Read + Seek,
    parent: &Path,
    members: &'a [Member],
    pin: Option<&str>,
) -> Result<Staged<'a>> {
    if let Some(pin) = pin {
        verify(&hash(&mut archive)?, pin, "the runtime archive")?;
        archive.seek(SeekFrom::Start(0))?;
    }
    let mut archive = ZipArchive::new(archive).context("Opening the runtime archive")?;
    members
        .iter()
        .map(|member| {
            let entry = archive
                .by_name(member.in_archive)
                .with_context(|| format!("Finding {} in the runtime archive", member.in_archive))?;
            Ok((member, stage(entry, parent, member)?))
        })
        .collect()
}

fn commit(dir: &Path, staged: Staged<'_>) -> Result<()> {
    for (member, file) in staged {
        let destination = dir.join(member.name);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        file.persist(&destination)
            .with_context(|| format!("Installing {}", destination.display()))?;
    }
    Ok(())
}

fn lookup(id: &str) -> Result<&'static Package> {
    PACKAGES
        .iter()
        .find(|package| package.id == id)
        .context("Unknown runtime package")
}

fn install_one(
    app: &AppHandle,
    client: &Client,
    root: &Path,
    package: &Package,
    current: &Status,
) -> Result<()> {
    let dir = root.join(package.folder);
    fs::create_dir_all(&dir)?;
    let staged = match package.source {
        Source::Archive { url, pin } => {
            let file = download(
                app,
                client,
                package,
                &dir,
                url,
                "Downloading official archive",
            )?;
            progress(app, package, "Verifying archive files", 0, None);
            extract(file, &dir, package.members, pin)?
        }
        Source::Files { base } => {
            let mut staged = Vec::new();
            for member in package.members.iter().filter(|member| {
                current.missing.contains(&member.name) || current.mismatched.contains(&member.name)
            }) {
                let file = download(
                    app,
                    client,
                    package,
                    &dir,
                    &format!("{base}/{}", member.name),
                    member.name,
                )?;
                staged.push((member, stage(file, &dir, member)?));
            }
            staged
        }
    };
    progress(app, package, "Installing verified files", 0, None);
    commit(&dir, staged)
}

fn is_truthy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "on" | "yes"
    )
}

fn setting_value<'a>(settings: &'a Values, key: &str) -> Option<&'a str> {
    settings
        .get(key)
        .map(|v| v.trim())
        .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case(DEFAULT))
}

/// Determines which runtime package IDs in [`PACKAGES`] are required for the
/// selected launch options and `settings.ini` values.
pub fn required_component_ids(
    launch: &LaunchOptions,
    settings_values: &Values,
) -> Vec<&'static str> {
    let mut need = [false; PACKAGES.len()];
    let mut mark = |id: &str| {
        if let Some(idx) = PACKAGES.iter().position(|pkg| pkg.id == id) {
            need[idx] = true;
        }
    };

    let is_handheld = launch.handheld_mode || launch.console.eq_ignore_ascii_case("handheld");

    // Core runtimes always required by cekcokgg.exe (Agility SDK D3D12Core.dll + SDL3.dll).
    mark("agility");
    mark("sdl");

    // Upscaler selection (default: Intel XeSS under Handheld, NVIDIA DLSS elsewhere).
    let upscaler = setting_value(settings_values, "upscaler").map(str::to_ascii_lowercase);
    let explicit_dlss_upscaler = matches!(upscaler.as_deref(), Some("dlss" | "1"));
    match upscaler.as_deref() {
        Some("off" | "0") => {}
        Some("fsr" | "2") => mark("fsr"),
        Some("xess" | "3") => mark("xess"),
        Some("dlss" | "1") => mark("dlss"),
        None if is_handheld => mark("xess"),
        None => mark("dlss"),
        Some(_) if is_handheld => mark("xess"),
        Some(_) => mark("dlss"),
    }

    // Optional DLSS Ray Reconstruction denoiser.
    if (!is_handheld || explicit_dlss_upscaler)
        && setting_value(settings_values, "ray_reconstruction").is_some_and(is_truthy)
    {
        mark("dlss");
        mark("dlss-rr");
    }

    // Optional DLSS INT8 Accelerator.
    if (!is_handheld || explicit_dlss_upscaler)
        && !launch.dlss_int8.trim().is_empty()
        && !launch.dlss_int8.trim().eq_ignore_ascii_case("off")
    {
        mark("dlss");
        mark("dlss-int8");
    }

    // Frame Generation & Frame Generator selection.
    let fg_setting = setting_value(settings_values, "frame_generation").map(str::to_ascii_lowercase);
    let fg_explicitly_off = matches!(
        fg_setting.as_deref(),
        Some("0" | "off" | "false" | "no")
    );
    let fg_active = fg_setting.is_some() && !fg_explicitly_off;
    let fg_backend = setting_value(settings_values, "frame_generator").map(str::to_ascii_lowercase);
    let needs_mfg = launch.use_mfg_unlocker && launch.mfg_unlocker.as_os_str().is_empty();
    match fg_backend.as_deref() {
        Some("dlss" | "1") if fg_active => {
            mark("dlss");
            mark("streamline");
            if needs_mfg {
                mark("mfg");
            }
        }
        Some("fsr" | "2") if fg_active => mark("fsr"),
        Some("xess" | "3") if fg_active => mark("xess"),
        Some("dlss" | "1" | "fsr" | "2" | "xess" | "3") => {}
        _ if is_handheld => {
            if explicit_dlss_upscaler {
                if fg_active {
                    mark("dlss");
                    mark("streamline");
                    if needs_mfg {
                        mark("mfg");
                    }
                }
            } else if !fg_explicitly_off {
                mark("xess");
            }
        }
        _ if fg_active => {
            mark("dlss");
            mark("streamline");
            if needs_mfg {
                mark("mfg");
            }
        }
        _ => {}
    }

    PACKAGES
        .iter()
        .enumerate()
        .filter_map(|(idx, pkg)| need[idx].then_some(pkg.id))
        .collect()
}

fn dir_has_package_dlls(dir: &Path, package: &Package) -> bool {
    let mut has_dll = false;
    for member in package.members {
        if member.name.to_ascii_lowercase().ends_with(".dll") {
            has_dll = true;
            if !dir.join(member.name).is_file() {
                return false;
            }
        }
    }
    if has_dll {
        true
    } else {
        package.members.iter().all(|m| dir.join(m.name).is_file())
    }
}

/// Fast-path check: returns `true` when all required DLLs for `id` already exist
/// under `root` (or `game_dir/bin` for non-core runtimes).
pub fn is_package_present(root: &Path, game_dir: &Path, id: &str) -> bool {
    let Ok(package) = lookup(id) else {
        return false;
    };
    if dir_has_package_dlls(&root.join(package.folder), package) {
        return true;
    }
    if !matches!(package.id, "agility" | "sdl") && !game_dir.as_os_str().is_empty() {
        return dir_has_package_dlls(&game_dir.join("bin").join(package.folder), package);
    }
    false
}

/// Filters `required` to only the package IDs whose DLLs are currently missing.
pub fn missing_required(
    root: &Path,
    game_dir: &Path,
    required: &[&'static str],
) -> Vec<&'static str> {
    required
        .iter()
        .copied()
        .filter(|id| !is_package_present(root, game_dir, id))
        .collect()
}

/// Downloads and verifies only the specified package IDs, emitting `runtime-progress`
/// events for each package.
pub fn install_many(app: &AppHandle, root: &Path, ids: &[&str]) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let client = Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(900))
        .user_agent("LARP Launcher/0.1")
        .build()?;
    let mut errors = Vec::new();
    for &id in ids {
        let package = lookup(id)?;
        let current = status(root, package);
        if current.status != State::Verified
            && let Err(error) = install_one(app, &client, root, package, &current)
        {
            errors.push(format!("{}: {error:#}", package.title));
        }
    }
    ensure!(errors.is_empty(), "{}", errors.join("\n"));
    Ok(())
}

pub fn install(app: &AppHandle, root: &Path, id: Option<&str>) -> Result<()> {
    let client = Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(900))
        .user_agent("LARP Launcher/0.1")
        .build()?;
    if let Some(id) = id {
        let package = lookup(id)?;
        let current = status(root, package);
        if current.status != State::Verified {
            install_one(app, &client, root, package, &current)?;
        }
        return Ok(());
    }
    let mut errors = Vec::new();
    for package in PACKAGES {
        let current = status(root, package);
        if current.status == State::Missing
            && let Err(error) = install_one(app, &client, root, package, &current)
        {
            errors.push(format!("{}: {error:#}", package.title));
        }
    }
    ensure!(errors.is_empty(), "{}", errors.join("\n"));
    Ok(())
}

pub fn import(app: &AppHandle, root: &Path, id: &str, files: &[PathBuf]) -> Result<()> {
    let package = lookup(id)?;
    let dir = root.join(package.folder);
    ensure!(!files.is_empty(), "Choose at least one runtime file");
    fs::create_dir_all(&dir)?;
    let mut staged = Vec::new();
    for file in files {
        let display = file
            .file_name()
            .context("Missing file name")?
            .to_string_lossy();
        progress(app, package, &format!("Verifying {display}"), 0, None);
        let mut source = File::open(file).with_context(|| format!("Opening {}", file.display()))?;
        let actual = hash(&mut source)?;
        source.seek(SeekFrom::Start(0))?;
        if let Some(member) = package
            .members
            .iter()
            .find(|member| actual.eq_ignore_ascii_case(member.sha256))
        {
            staged.push((member, stage(source, &dir, member)?));
        } else if let Source::Archive { pin, .. } = package.source {
            staged.extend(
                extract(source, &dir, package.members, pin).with_context(|| {
                    format!(
                        "{} is not a verified file or archive for {}",
                        display, package.title
                    )
                })?,
            );
        } else {
            bail!(
                "SHA-256 mismatch: {display} does not match a file for {}",
                package.title
            );
        }
    }
    commit(&dir, staged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_creates_nested_runtime_directories() {
        let temp = tempfile::tempdir().unwrap();
        let member = Member::new(
            "dlssg_sm86/backend/sample.dll",
            "",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        );
        let staged = stage(&b"abc"[..], temp.path(), &member).unwrap();
        commit(temp.path(), vec![(&member, staged)]).unwrap();
        assert_eq!(
            fs::read(temp.path().join(member.name)).unwrap().as_slice(),
            b"abc"
        );
    }

    #[test]
    fn invalid_runtime_file_never_replaces_an_installed_file() {
        let temp = tempfile::tempdir().unwrap();
        let old = temp.path().join("sample.dll");
        fs::write(&old, "original").unwrap();
        let member = Member::new(
            "sample.dll",
            "",
            "d00b5b0ab29c3ca101b70c3a5ecb3a01b7ef33766a3383a28a18623083e6123e",
        );
        assert!(stage("modified".as_bytes(), temp.path(), &member).is_err());
        assert_eq!(fs::read_to_string(old).unwrap(), "original");
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }

    #[test]
    fn required_component_ids_for_default_settings() {
        let launch = LaunchOptions::default();
        let settings = Values::new();
        assert_eq!(
            required_component_ids(&launch, &settings),
            vec!["agility", "sdl", "dlss"]
        );
    }

    #[test]
    fn required_component_ids_for_dlss_and_frame_generation() {
        let mut launch = LaunchOptions::default();
        let settings = Values::from([
            ("upscaler".into(), "dlss".into()),
            ("frame_generation".into(), "2x".into()),
            ("frame_generator".into(), "dlss".into()),
        ]);
        assert_eq!(
            required_component_ids(&launch, &settings),
            vec!["agility", "sdl", "dlss", "streamline", "mfg"]
        );

        // Default frame_generator with frame_generation enabled also selects DLSS FG.
        let default_gen = Values::from([("frame_generation".into(), "3x".into())]);
        assert_eq!(
            required_component_ids(&launch, &default_gen),
            vec!["agility", "sdl", "dlss", "streamline", "mfg"]
        );

        // Disabling MFG-Unlocker omits the mfg package while keeping Streamline.
        launch.use_mfg_unlocker = false;
        assert_eq!(
            required_component_ids(&launch, &settings),
            vec!["agility", "sdl", "dlss", "streamline"]
        );
    }

    #[test]
    fn required_component_ids_for_fsr_and_frame_generation() {
        let launch = LaunchOptions::default();
        let settings = Values::from([
            ("upscaler".into(), "fsr".into()),
            ("frame_generation".into(), "2x".into()),
            ("frame_generator".into(), "fsr".into()),
        ]);
        assert_eq!(
            required_component_ids(&launch, &settings),
            vec!["agility", "sdl", "fsr"]
        );
    }

    #[test]
    fn required_component_ids_for_xess_and_frame_generation() {
        let launch = LaunchOptions::default();
        let settings = Values::from([
            ("upscaler".into(), "xess".into()),
            ("frame_generation".into(), "2x".into()),
            ("frame_generator".into(), "xess".into()),
        ]);
        assert_eq!(
            required_component_ids(&launch, &settings),
            vec!["agility", "sdl", "xess"]
        );
    }

    #[test]
    fn required_component_ids_for_ray_reconstruction_and_dlss_int8() {
        let launch = LaunchOptions {
            dlss_int8: "m-int8".into(),
            ..LaunchOptions::default()
        };
        let settings = Values::from([("ray_reconstruction".into(), "on".into())]);
        assert_eq!(
            required_component_ids(&launch, &settings),
            vec!["agility", "sdl", "dlss", "dlss-rr", "dlss-int8"]
        );
    }

    #[test]
    fn missing_required_detects_only_absent_packages() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("bin");
        let game = temp.path().join("game");
        fs::create_dir_all(root.join("D3D12")).unwrap();
        fs::write(root.join("D3D12").join("D3D12Core.dll"), b"dll").unwrap();
        fs::write(root.join("SDL3.dll"), b"dll").unwrap();
        fs::create_dir_all(game.join("bin").join("dlss")).unwrap();
        fs::write(
            game.join("bin").join("dlss").join("nvngx_dlss.dll"),
            b"dll",
        )
        .unwrap();

        let required = ["agility", "sdl", "dlss", "streamline", "mfg"];
        assert_eq!(
            missing_required(&root, &game, &required),
            vec!["streamline", "mfg"]
        );
    }

    #[test]
    fn required_component_ids_for_handheld_defaults_to_xess_unless_dlss_chosen() {
        let launch = LaunchOptions {
            console: "handheld".into(),
            ..LaunchOptions::default()
        };
        assert_eq!(
            required_component_ids(&launch, &Values::new()),
            vec!["agility", "sdl", "xess"]
        );

        // Auto frame_generator with frame_generation=2x under handheld still selects XeSS, not Streamline/MFG.
        let auto_fg = Values::from([("frame_generation".into(), "2x".into())]);
        assert_eq!(
            required_component_ids(&launch, &auto_fg),
            vec!["agility", "sdl", "xess"]
        );

        // Explicit DLSS upscaler under handheld selects NVIDIA DLSS (and Streamline/MFG when FG is on).
        let explicit_dlss = Values::from([("upscaler".into(), "dlss".into())]);
        assert_eq!(
            required_component_ids(&launch, &explicit_dlss),
            vec!["agility", "sdl", "dlss"]
        );
        let explicit_dlss_fg = Values::from([
            ("upscaler".into(), "dlss".into()),
            ("frame_generation".into(), "2x".into()),
        ]);
        assert_eq!(
            required_component_ids(&launch, &explicit_dlss_fg),
            vec!["agility", "sdl", "dlss", "streamline", "mfg"]
        );

        // Modern 3-tier profile (`low`) paired with `handheld_mode: true` (e.g. MSI Claw)
        // must also select Intel XeSS instead of NVIDIA DLSS/Streamline/MFG.
        let claw_launch = LaunchOptions {
            console: "low".into(),
            handheld_mode: true,
            ..LaunchOptions::default()
        };
        assert_eq!(
            required_component_ids(&claw_launch, &Values::new()),
            vec!["agility", "sdl", "xess"]
        );
        assert_eq!(
            required_component_ids(&claw_launch, &auto_fg),
            vec!["agility", "sdl", "xess"]
        );
    }
}
