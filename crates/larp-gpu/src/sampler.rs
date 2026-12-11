//! Samplers as the host describes them, from the console's sampler
//! description (`CreateSamplerX`), which names the hardware's sampler
//! fields. (Immediate samplers in shader code come decoded with the
//! translation.)

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Graphics::Direct3D12::*;

/// Parses an explicit `LARP_MAX_ANISO` override (`1..=16`, clamped).
/// Returns `None` when unset, empty, or invalid so the profile default applies.
fn parse_max_aniso_env(raw: Option<&str>) -> Option<u32> {
    let value = raw?.trim();
    if value.is_empty() {
        return None;
    }
    value.parse::<u32>().ok().map(|v| v.clamp(1, 16))
}

/// Resolves the maximum sampler anisotropy (`1..=16`): explicit `LARP_MAX_ANISO`
/// wins (clamped to `1..=16`); when unset, defaults to `4` in Handheld mode
/// (saves LPDDR5 bandwidth on 7 Xe-Cores), `8` in Turbo mode, and `16` otherwise.
fn parse_max_aniso(raw: Option<&str>, turbo: bool, handheld: bool) -> u32 {
    parse_max_aniso_env(raw).unwrap_or(if handheld {
        4
    } else if turbo {
        8
    } else {
        16
    })
}

/// Effective maximum sampler anisotropy (`1..=16`). Caches only the
/// `LARP_MAX_ANISO` environment variable so `console::set(...)` / Turbo /
/// Handheld mode is honored dynamically.
fn max_anisotropy() -> u32 {
    static ENV: OnceLock<Option<String>> = OnceLock::new();
    static LOGGED: AtomicBool = AtomicBool::new(false);
    let raw = ENV.get_or_init(|| {
        let raw = std::env::var("LARP_MAX_ANISO").ok();
        if let Some(ref value) = raw
            && !value.trim().is_empty()
            && parse_max_aniso_env(Some(value)).is_none()
        {
            tracing::warn!(value, "sampler: invalid LARP_MAX_ANISO, using profile default");
        }
        raw
    });
    let handheld = crate::console::is_handheld();
    let cap = parse_max_aniso(raw.as_deref(), crate::console::is_turbo(), handheld);
    if cap < 16 && !LOGGED.swap(true, Ordering::Relaxed) {
        let via = if parse_max_aniso_env(raw.as_deref()).is_some() {
            "LARP_MAX_ANISO"
        } else if handheld {
            "Handheld mode default"
        } else {
            "Turbo mode default"
        };
        tracing::info!(max_aniso = cap, via, "sampler: capping MaxAnisotropy");
    }
    cap
}

enum MipBias {
    Auto,
    AutoSoft,
    Offset(f32),
    Off,
}

fn mip_bias_offset() -> f32 {
    static MODE: OnceLock<MipBias> = OnceLock::new();
    let mode = MODE.get_or_init(|| {
        let value = std::env::var("LARP_MIP_BIAS").unwrap_or_default();
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => MipBias::Auto,
            "auto-soft" => MipBias::AutoSoft,
            "off" => MipBias::Off,
            value => match value.parse::<f32>() {
                Ok(offset) if offset.is_finite() => MipBias::Offset(offset),
                _ => {
                    tracing::warn!(value, "sampler: invalid LARP_MIP_BIAS, using auto");
                    MipBias::Auto
                }
            },
        }
    });
    let Some(ratio) = crate::dlss::render_ratio() else { return 0.0 };
    match mode {
        MipBias::Auto => ratio.log2() - 1.0,
        MipBias::AutoSoft => ratio.log2(),
        MipBias::Offset(offset) => *offset,
        MipBias::Off => 0.0,
    }
}

/// The fields both forms share.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fields {
    /// Point 0, bilinear 1, anisotropic point 2, anisotropic bilinear 3.
    mag: u32,
    min: u32,
    /// None 0, point 1, linear 2.
    mip: u32,
    /// Plain 0, minimum 1, maximum 2.
    mode: u32,
    /// Host address modes.
    address: [u32; 3],
    anisotropy: u32,
    /// Host comparison function.
    compare: u32,
    min_lod: f32,
    max_lod: f32,
    bias: f32,
    border: [f32; 4],
}

impl Fields {
    fn host(&self, mip_bias_offset: impl FnOnce() -> f32, max_aniso: u32) -> D3D12_SAMPLER_DESC {
        let linear = |f: u32| u32::from(f == 1 || f == 3);
        let aniso = self.mag >= 2 || self.min >= 2;
        // The console compares when the instruction says so, with the
        // sampler's function; the host needs a comparison sampler for that.
        // A sampler given a real test (less ... greater-or-equal) is one;
        // never, always and none are plain samplers.
        const LESS: u32 = 2;
        const GREATER_EQUAL: u32 = 7;
        let compares = (LESS..=GREATER_EQUAL).contains(&self.compare);
        let reduction = match self.mode {
            1 => 2,
            2 => 3,
            _ => u32::from(compares),
        };
        let filter = if aniso {
            0x55
        } else {
            linear(self.min) << 4 | linear(self.mag) << 2 | u32::from(self.mip == 2)
        };
        let mut bias = self.bias;
        if reduction == 0
            && self.compare < LESS
            && self.mip != 0
            && self.min_lod < self.max_lod
            && (aniso || linear(self.min) != 0 || linear(self.mag) != 0)
        {
            let offset = mip_bias_offset();
            if offset != 0.0 {
                bias = (bias + offset).clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX);
            }
        }
        D3D12_SAMPLER_DESC {
            Filter: D3D12_FILTER((reduction << 7 | filter) as i32),
            AddressU: D3D12_TEXTURE_ADDRESS_MODE(self.address[0] as i32),
            AddressV: D3D12_TEXTURE_ADDRESS_MODE(self.address[1] as i32),
            AddressW: D3D12_TEXTURE_ADDRESS_MODE(self.address[2] as i32),
            MipLODBias: bias,
            MaxAnisotropy: if aniso {
                self.anisotropy.clamp(1, max_aniso.clamp(1, 16))
            } else {
                1
            },
            ComparisonFunc: D3D12_COMPARISON_FUNC(self.compare.max(1) as i32),
            BorderColor: self.border,
            MinLOD: self.min_lod,
            // Without a mip filter the console samples mip 0 only.
            MaxLOD: if self.mip == 0 {
                self.min_lod
            } else {
                self.max_lod
            },
        }
    }
}

/// The console's sampler description (27 words): flags, magnification,
/// minification, mip and depth filters, filter mode, three address modes,
/// minimum and maximum LOD, LOD bias, secondary bias, anisotropy, its bias
/// and threshold, comparison, border color, then tuning words.
pub(crate) fn console(words: &[u32; 27]) -> D3D12_SAMPLER_DESC {
    let f = |i: usize| f32::from_bits(words[i]);
    Fields {
        mag: words[1],
        min: words[2],
        mip: words[3],
        mode: words[5],
        address: [words[6], words[7], words[8]],
        min_lod: f(9),
        max_lod: f(10),
        bias: f(11),
        anisotropy: words[13],
        compare: words[16],
        border: [f(17), f(18), f(19), f(20)],
    }
    .host(mip_bias_offset, max_anisotropy())
}

#[cfg(test)]
mod tests {
    use super::{Fields, parse_max_aniso};

    #[test]
    fn bias_only_changes_mipmapped_texture_filters() {
        let linear = Fields {
            mag: 1,
            min: 1,
            mip: 2,
            mode: 0,
            address: [1; 3],
            anisotropy: 8,
            compare: 1,
            min_lod: 0.0,
            max_lod: 8.0,
            bias: 0.5,
            border: [0.0; 4],
        };
        let offset = || -1.5;
        assert_eq!(linear.host(offset, 16).MipLODBias, -1.0);
        assert_eq!(Fields { min: 3, ..linear }.host(offset, 16).MipLODBias, -1.0);
        for excluded in [
            Fields { compare: 2, ..linear },
            Fields { mode: 1, ..linear },
            Fields { mode: 2, ..linear },
            Fields { mip: 0, ..linear },
            Fields { max_lod: 0.0, ..linear },
            Fields { mag: 0, min: 0, ..linear },
        ] {
            assert_eq!(excluded.host(offset, 16).MipLODBias, linear.bias);
        }
    }

    #[test]
    fn parse_max_aniso_clamps_and_defaults_to_4_in_handheld_8_in_turbo_and_16_otherwise() {
        assert_eq!(parse_max_aniso(None, false, false), 16);
        assert_eq!(parse_max_aniso(None, true, false), 8);
        assert_eq!(parse_max_aniso(None, true, true), 4);
        assert_eq!(parse_max_aniso(None, false, true), 4);
        assert_eq!(parse_max_aniso(Some(""), false, false), 16);
        assert_eq!(parse_max_aniso(Some("  "), true, false), 8);
        assert_eq!(parse_max_aniso(Some("  "), true, true), 4);
        assert_eq!(parse_max_aniso(Some("invalid"), false, false), 16);
        assert_eq!(parse_max_aniso(Some("invalid"), true, false), 8);
        assert_eq!(parse_max_aniso(Some("invalid"), true, true), 4);
        assert_eq!(parse_max_aniso(Some("0"), false, false), 1);
        assert_eq!(parse_max_aniso(Some("4"), true, false), 4);
        assert_eq!(parse_max_aniso(Some("8"), true, true), 8);
        assert_eq!(parse_max_aniso(Some("16"), true, true), 16);
        assert_eq!(parse_max_aniso(Some("32"), false, false), 16);
    }

    #[test]
    fn host_sampler_clamps_anisotropy_to_cap() {
        let aniso_16 = Fields {
            mag: 3,
            min: 3,
            mip: 2,
            mode: 0,
            address: [1; 3],
            anisotropy: 16,
            compare: 1,
            min_lod: 0.0,
            max_lod: 8.0,
            bias: 0.0,
            border: [0.0; 4],
        };
        assert_eq!(aniso_16.host(|| 0.0, 8).MaxAnisotropy, 8);
        assert_eq!(aniso_16.host(|| 0.0, 16).MaxAnisotropy, 16);
        assert_eq!(Fields { anisotropy: 4, ..aniso_16 }.host(|| 0.0, 8).MaxAnisotropy, 4);
        assert_eq!(Fields { mag: 1, min: 1, ..aniso_16 }.host(|| 0.0, 8).MaxAnisotropy, 1);
    }
}
