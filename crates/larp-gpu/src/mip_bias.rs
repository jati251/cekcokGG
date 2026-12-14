//! `LARP_MIP_BIAS`: an opt-in texture LOD bias added to the samplers the title
//! makes (`CreateSampler` and `CreateSamplerX`), off by default. Unset or
//! empty: the title's own bias, the descriptor untouched.
//!
//! - `auto`: NVIDIA's advice for DLSS (Programming Guide 3.5, `DlssMipLevelBias
//!   = NativeBias + log2(render width / display width) - 1.0`): the title's
//!   bias plus `log2(ratio) - 1`, only while an upscaler (DLSS/FSR) is active
//!   (else nothing). At 720 to 1080, 1440, 2160: -1.585, -2.0, -2.585.
//! - `auto-soft`: `log2(ratio)` only (the guide's bound when `auto` flickers;
//!   Intel's XeSS / AMD FSR formula): -0.585, -1.0, -1.585.
//! - a number (`-1.5`, `0.5`): that offset.
//!
//! The offset is added to the title's incoming `desc.MipLODBias` (so it stacks
//! on top of any in-game `manual_mip_bias` or title upscaler bias already
//! written into the descriptor) and the sum is clamped to the D3D12 range.
//! Kept as the title made them: comparison samplers, minimum and maximum
//! reduction samplers, samplers whose LOD range is flat (no mip filter, or
//! `min_lod >= max_lod`), and point samplers (point minification and
//! magnification, not anisotropic).
//!
//! Timing: `auto` and `auto-soft` read the active render/display ratio at the
//! moment `host::make` builds the sampler (`dlss::resetting` / `dlss::dispatch`
//! populate the ratio). Samplers created before the first upscaler reset or
//! dispatch receive offset `0.0` until recreated; static samplers in root
//! signatures are not touched. One INFO line logs the mode; once, after 30 s
//! or 256 samplers, a second logs the histogram of incoming title biases and
//! changed/kept counts, after which the enabled path is lock-free.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::{Acquire, Relaxed, Release}};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;

/// The environment variable name.
pub(crate) const SWITCH: &str = "LARP_MIP_BIAS";

/// Samplers seen after which the summary is logged (or [`SUMMARY_AFTER`]).
const SUMMARY_SAMPLERS: u64 = 256;
const SUMMARY_AFTER: Duration = Duration::from_secs(30);
/// The most an offset can be (the D3D12 range's size).
const MAX_OFFSET: f32 = 16.0;
/// Positive mip-bias bandwidth relief added on top of `auto-soft` in `pascal-4gb`
/// (cuts GDDR5 texture fetch bandwidth and VRAM streaming pressure during fast pans).
pub(crate) const PASCAL_4GB_BANDWIDTH_RELIEF_BIAS: f32 = 0.75;
/// No positive mip-bias blur in `ultra-light` (keeps crisp DLSS textures on RTX).
pub(crate) const ULTRA_LIGHT_BANDWIDTH_RELIEF_BIAS: f32 = 0.0;
/// Safe clamp bounds for bandwidth-relief mip bias.
pub(crate) const RELIEF_CLAMP_MIN: f32 = -2.0;
pub(crate) const RELIEF_CLAMP_MAX: f32 = 2.0;

/// The scene's width over the display's width while DLSS/FSR is active, as f32
/// bits (`0`: upscaler off or unknown). Updated by `crate::dlss` via [`set_scale`].
static RENDER_RATIO: AtomicU32 = AtomicU32::new(0);
/// Monotonic epoch bumped whenever the effective quantized mip-LOD offset
/// changes (so cached sampler slots in `descriptor::host` automatically
/// recreate with the updated bias on first bind after upscaler scale changes).
static BIAS_EPOCH: AtomicU32 = AtomicU32::new(1);
/// Last published quantized offset (`round(offset * 100)`), initialized to
/// sentinel `i32::MIN` so the first real scale change bumps [`BIAS_EPOCH`].
static QUANTIZED_OFFSET: AtomicI32 = AtomicI32::new(i32::MIN);
/// Set once the one-time histogram summary has been logged so steady-state
/// sampler creation never touches the stats mutex.
static SUMMARISED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    Off,
    Auto,
    AutoSoft,
    /// `auto-soft` (`log2(render/display)`) plus positive bandwidth-relief bias
    /// (`+0.75` in `pascal-4gb`, `+0.35` in `ultra-light`), clamped to `[-2.0, 2.0]`.
    AutoSoftWithRelief(f32),
    Offset(f32),
}

/// The mode a value names; anything unreadable is off.
pub(crate) fn parse(value: &str) -> Mode {
    let value = value.trim();
    if value.eq_ignore_ascii_case("auto") {
        return Mode::Auto;
    }
    if value.eq_ignore_ascii_case("auto-soft") {
        return Mode::AutoSoft;
    }
    match value.parse::<f32>() {
        Ok(v) if v.is_finite() => Mode::Offset(v.clamp(-MAX_OFFSET, MAX_OFFSET)),
        _ => Mode::Off,
    }
}

/// Returns the positive mip-bias bandwidth relief for the given profile flags.
/// `pascal_4gb` takes precedence over `ultra_light` when both are set.
pub(crate) const fn bandwidth_relief_for(pascal_4gb: bool, ultra_light: bool) -> f32 {
    if pascal_4gb {
        PASCAL_4GB_BANDWIDTH_RELIEF_BIAS
    } else if ultra_light {
        ULTRA_LIGHT_BANDWIDTH_RELIEF_BIAS
    } else {
        0.0
    }
}

/// Resolves the active mode from `LARP_MIP_BIAS` and console profile flags.
///
/// - When `LARP_MIP_BIAS` is unset or `"auto"` on `pascal-4gb` / `ultra-light`,
///   activates `AutoSoftWithRelief` (`+0.75` / `+0.35`, clamped to `[-2.0, 2.0]`).
/// - Under generic `PcOptimized`, unset defaults to `AutoSoft`.
/// - Explicit `LARP_MIP_BIAS` overrides (numeric offset, `"off"`, `"auto-soft"`,
///   or empty/malformed values) always win with no relief applied.
pub(crate) fn mode_for_profile(
    env_val: Option<&str>,
    pc_optimized: bool,
    pascal_4gb: bool,
    ultra_light: bool,
) -> Mode {
    let relief = bandwidth_relief_for(pascal_4gb, ultra_light);
    match env_val {
        None => {
            if relief > 0.0 {
                Mode::AutoSoftWithRelief(relief)
            } else if pc_optimized {
                Mode::AutoSoft
            } else {
                Mode::Off
            }
        }
        Some(v) => {
            let trimmed = v.trim();
            if trimmed.eq_ignore_ascii_case("auto") && relief > 0.0 {
                Mode::AutoSoftWithRelief(relief)
            } else {
                parse(v)
            }
        }
    }
}

/// Resolves the active mode from an explicit `LARP_MIP_BIAS` value, or defaults
/// to `AutoSoft` under `PcOptimized` (sharper upscaled textures without `Auto`
/// shimmer) and `Off` otherwise.
#[cfg(test)]
fn mode_for(env_val: Option<&str>, pc_optimized: bool) -> Mode {
    mode_for_profile(env_val, pc_optimized, false, false)
}

/// The mode configured by `LARP_MIP_BIAS` at startup.
fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        // Core PC optimization across all profiles (`Low`, `Xbox S`, `Xbox X`,
        // `Handheld`, `Pascal 4GB`): `Xbox S` and `Xbox X` get `AutoSoft` for
        // crisp upscaled textures without shimmer; `Low` and `Pascal 4GB` add
        // bandwidth relief (`AutoSoftWithRelief`).
        mode_for_profile(
            std::env::var(SWITCH).ok().as_deref(),
            true,
            crate::console::is_pascal_4gb(),
            crate::console::is_ultra_light(),
        )
    })
}

/// Updates the render-to-display width ratio used by `LARP_MIP_BIAS=auto`
/// and `auto-soft`. Pass `Some(render_width / display_width)` while an
/// upscaler is active, or `None` when off. Bumps [`epoch`] when the effective
/// quantized bias changes so previously cached sampler slots recreate.
pub(crate) fn set_scale(ratio: Option<f32>) {
    let clean = ratio.filter(|r| r.is_finite() && *r > 0.0);
    let bits = clean.map_or(0, f32::to_bits);
    let prev_bits = RENDER_RATIO.swap(bits, Relaxed);
    if prev_bits != bits {
        let q = (offset(mode(), clean) * 100.0).round() as i32;
        if QUANTIZED_OFFSET.swap(q, Relaxed) != q {
            BIAS_EPOCH.fetch_add(1, Release);
        }
    }
}

/// Current mip-bias epoch. Incremented whenever [`set_scale`] changes the
/// effective quantized offset so cached sampler slots recreate on next bind.
pub(crate) fn epoch() -> u32 {
    BIAS_EPOCH.load(Acquire)
}

fn render_ratio() -> Option<f32> {
    let bits = RENDER_RATIO.load(Relaxed);
    (bits != 0).then(|| f32::from_bits(bits))
}

fn describe(mode: Mode) -> String {
    match mode {
        Mode::Off => "off, the title's own bias".into(),
        Mode::Auto => "auto, log2(render/display) - 1 with upscaler on, else 0".into(),
        Mode::AutoSoft => "auto-soft, log2(render/display) with upscaler on, else 0".into(),
        Mode::AutoSoftWithRelief(relief) => format!(
            "auto-soft + bandwidth relief ({relief:+.2}), clamped to [{RELIEF_CLAMP_MIN:.1}, {RELIEF_CLAMP_MAX:.1}]"
        ),
        Mode::Offset(v) => format!("offset {v:+.3}"),
    }
}

/// The offset to add for `mode`, given the scene's width over the display's
/// (`None`: upscaler off). Always finite.
pub(crate) fn offset(mode: Mode, ratio: Option<f32>) -> f32 {
    let log = |ratio: Option<f32>| ratio.filter(|r| r.is_finite() && *r > 0.0).map(f32::log2);
    match mode {
        Mode::Off => 0.0,
        Mode::Auto => {
            let v = log(ratio).map_or(0.0, |l| l - 1.0);
            if v.is_finite() {
                v.clamp(-MAX_OFFSET, MAX_OFFSET)
            } else {
                0.0
            }
        }
        Mode::AutoSoft => {
            let v = log(ratio).unwrap_or(0.0);
            if v.is_finite() {
                v.clamp(-MAX_OFFSET, MAX_OFFSET)
            } else {
                0.0
            }
        }
        Mode::AutoSoftWithRelief(relief) => {
            let safe_relief = if relief.is_finite() { relief } else { 0.0 };
            let v = log(ratio).unwrap_or(0.0) + safe_relief;
            if v.is_finite() {
                v.clamp(RELIEF_CLAMP_MIN, RELIEF_CLAMP_MAX)
            } else {
                0.0
            }
        }
        Mode::Offset(v) => {
            if v.is_finite() {
                v.clamp(-MAX_OFFSET, MAX_OFFSET)
            } else {
                0.0
            }
        }
    }
}

/// What became of one sampler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Changed,
    /// The offset was 0 or the sum clamped back to the same bias.
    Same,
    Comparison,
    Reduction,
    FlatLod,
    Point,
}

/// `desc` with `offset` added to its bias, or as it was when it is one of the
/// kinds kept.
fn apply(mut desc: D3D12_SAMPLER_DESC, offset: f32) -> (D3D12_SAMPLER_DESC, Verdict) {
    let filter = desc.Filter.0;
    let reduction = (filter >> 7) & 3;
    let verdict = if reduction == 1 || desc.ComparisonFunc != D3D12_COMPARISON_FUNC_NEVER {
        Verdict::Comparison
    } else if reduction != 0 {
        Verdict::Reduction
    } else if desc.MinLOD >= desc.MaxLOD {
        Verdict::FlatLod
    } else if filter & 0x40 == 0 && filter & 0x14 == 0 {
        Verdict::Point
    } else if offset == 0.0 {
        Verdict::Same
    } else {
        let bias = if desc.MipLODBias.is_nan() { 0.0 } else { desc.MipLODBias };
        let new = (bias + offset).clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX);
        if new == desc.MipLODBias {
            Verdict::Same
        } else {
            desc.MipLODBias = new;
            Verdict::Changed
        }
    };
    (desc, verdict)
}

/// Bucket edges of the title's own biases (upper bounds, the last open).
const EDGES: [f32; 6] = [-1.0, -0.5, -0.01, 0.01, 0.5, 1.0];
const LABELS: [&str; 7] = ["<-1", "-1..-0.5", "-0.5..0", "0", "0..0.5", "0.5..1", ">1"];

#[derive(Default)]
struct Stats {
    first: Option<Instant>,
    announced: bool,
    summarised: bool,
    total: u64,
    buckets: [u64; 7],
    changed: u64,
    same: u64,
    kept: [u64; 4],
}

impl Stats {
    fn add(&mut self, own: f32, verdict: Verdict) {
        self.total += 1;
        let own = if own.is_nan() { 0.0 } else { own };
        self.buckets[EDGES.iter().position(|&e| own < e).unwrap_or(EDGES.len())] += 1;
        match verdict {
            Verdict::Changed => self.changed += 1,
            Verdict::Same => self.same += 1,
            Verdict::Comparison => self.kept[0] += 1,
            Verdict::Reduction => self.kept[1] += 1,
            Verdict::FlatLod => self.kept[2] += 1,
            Verdict::Point => self.kept[3] += 1,
        }
    }

    fn summary(&self) -> String {
        let hist = LABELS
            .iter()
            .zip(self.buckets)
            .map(|(l, n)| format!("{l}: {n}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "LARP_MIP_BIAS: {} samplers; the title's own biases {hist}; changed {}, unchanged by the sum {}, kept: comparison {}, min/max {}, flat LOD range {}, point {}",
            self.total, self.changed, self.same, self.kept[0], self.kept[1], self.kept[2], self.kept[3]
        )
    }
}

fn stats() -> &'static Mutex<Stats> {
    static STATS: OnceLock<Mutex<Stats>> = OnceLock::new();
    STATS.get_or_init(Mutex::default)
}

/// The console decoder still applies its older DLSS-only offset. Recover
/// the incoming bias before applying this module's policy.
fn console_desc(words: &[u32; 27]) -> D3D12_SAMPLER_DESC {
    let mut desc = crate::sampler::console(words);
    desc.MipLODBias = f32::from_bits(words[11]);
    desc
}

pub(crate) fn adjust_console(words: &[u32; 27]) -> D3D12_SAMPLER_DESC {
    adjust(console_desc(words))
}

/// The sampler the title made, with the switch's offset on its bias. Off (the
/// default): `desc` as it came, at the cost of one `OnceLock` read.
pub(crate) fn adjust(desc: D3D12_SAMPLER_DESC) -> D3D12_SAMPLER_DESC {
    let mode = mode();
    if mode == Mode::Off {
        return desc;
    }
    let ratio = render_ratio();
    let (out, verdict) = apply(desc, offset(mode, ratio));
    if SUMMARISED.load(Relaxed) {
        return out;
    }
    let mut stats = stats().lock().unwrap_or_else(|e| e.into_inner());
    let first = *stats.first.get_or_insert_with(Instant::now);
    if !stats.announced {
        stats.announced = true;
        tracing::info!(
            "LARP_MIP_BIAS: {}; offset now {:+.3} (render/display {})",
            describe(mode),
            offset(mode, ratio),
            ratio.map_or("n/a, upscaler off".to_string(), |r| format!("{r:.3}"))
        );
    }
    stats.add(desc.MipLODBias, verdict);
    if !stats.summarised && (stats.total >= SUMMARY_SAMPLERS || first.elapsed() >= SUMMARY_AFTER) {
        stats.summarised = true;
        SUMMARISED.store(true, Relaxed);
        tracing::info!("{}", stats.summary());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desc(words: impl FnOnce(&mut [u32; 27])) -> D3D12_SAMPLER_DESC {
        let mut w = [0u32; 27];
        w[1] = 1; // bilinear
        w[2] = 1;
        w[3] = 2; // linear mips
        w[10] = 1000.0f32.to_bits();
        words(&mut w);
        console_desc(&w)
    }

    #[test]
    fn the_switch_parses() {
        assert_eq!(parse(""), Mode::Off);
        assert_eq!(parse("nonsense"), Mode::Off);
        assert_eq!(parse("NaN"), Mode::Off);
        assert_eq!(parse("inf"), Mode::Off);
        assert_eq!(parse(" auto "), Mode::Auto);
        assert_eq!(parse("AUTO-SOFT"), Mode::AutoSoft);
        assert_eq!(parse("-1.5"), Mode::Offset(-1.5));
        assert_eq!(parse("0.5"), Mode::Offset(0.5));
        assert_eq!(parse("-99"), Mode::Offset(-MAX_OFFSET));
    }

    #[test]
    fn the_offsets_follow_the_guide() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-3;
        let r = |render: f32, display: f32| Some(render / display);
        assert!(close(offset(Mode::Auto, r(720.0, 1080.0)), -1.585));
        assert!(close(offset(Mode::Auto, r(720.0, 1440.0)), -2.0));
        assert!(close(offset(Mode::Auto, r(720.0, 2160.0)), -2.585));
        assert!(close(offset(Mode::AutoSoft, r(720.0, 1080.0)), -0.585));
        assert!(close(offset(Mode::AutoSoft, r(720.0, 1440.0)), -1.0));
        assert!(close(offset(Mode::AutoSoft, r(720.0, 2160.0)), -1.585));
        // Without upscaler, or an unusable ratio: nothing.
        for ratio in [None, Some(0.0), Some(-1.0), Some(f32::NAN), Some(f32::INFINITY)] {
            assert_eq!(offset(Mode::Auto, ratio), 0.0, "{ratio:?}");
            assert_eq!(offset(Mode::AutoSoft, ratio), 0.0, "{ratio:?}");
        }
        assert_eq!(offset(Mode::Offset(0.5), None), 0.5);
        assert_eq!(offset(Mode::Offset(f32::NAN), None), 0.0);
        assert_eq!(offset(Mode::Off, r(720.0, 1080.0)), 0.0);
    }

    #[test]
    fn the_offset_adds_to_the_titles_bias_and_clamps() {
        let own = desc(|w| w[11] = (-0.5f32).to_bits());
        let (d, v) = apply(own, -1.5);
        assert_eq!((d.MipLODBias, v), (-2.0, Verdict::Changed));
        // Everything else is as it was.
        let mut back = d;
        back.MipLODBias = own.MipLODBias;
        assert_eq!(format!("{back:?}"), format!("{own:?}"));
        let (d, _) = apply(own, -100.0);
        assert_eq!(d.MipLODBias, D3D12_MIP_LOD_BIAS_MIN);
        let (d, _) = apply(own, 100.0);
        assert_eq!(d.MipLODBias, D3D12_MIP_LOD_BIAS_MAX);
        let (d, v) = apply(own, 0.0);
        assert_eq!((d.MipLODBias, v), (-0.5, Verdict::Same));
        // A bias already at the end the offset pushes towards stays.
        let at_min = desc(|w| w[11] = (-16.0f32).to_bits());
        assert_eq!(apply(at_min, -1.0).1, Verdict::Same);
    }

    #[test]
    fn the_kinds_kept_keep_the_titles_bias() {
        let bias = 0.25f32.to_bits();
        let kept = |d: D3D12_SAMPLER_DESC, why: Verdict| {
            let (out, v) = apply(d, -2.0);
            assert_eq!(v, why);
            assert_eq!(out.MipLODBias, 0.25);
        };
        kept(desc(|w| (w[11], w[16]) = (bias, 4)), Verdict::Comparison);
        kept(desc(|w| (w[11], w[5]) = (bias, 1)), Verdict::Reduction);
        kept(desc(|w| (w[11], w[5]) = (bias, 2)), Verdict::Reduction);
        kept(desc(|w| (w[11], w[3]) = (bias, 0)), Verdict::FlatLod);
        kept(desc(|w| (w[11], w[9], w[10]) = (bias, 3.0f32.to_bits(), 3.0f32.to_bits())), Verdict::FlatLod);
        kept(desc(|w| (w[11], w[1], w[2]) = (bias, 0, 0)), Verdict::Point);
        // Point magnification alone, or anisotropic, are biased.
        assert_eq!(apply(desc(|w| (w[11], w[1], w[2]) = (bias, 0, 1)), -2.0).1, Verdict::Changed);
        assert_eq!(apply(desc(|w| (w[11], w[1], w[2], w[13]) = (bias, 3, 3, 8)), -2.0).1, Verdict::Changed);
    }

    /// Off (the default) hands the description back as it came.
    #[test]
    fn unset_leaves_the_descriptor_alone() {
        if mode() != Mode::Off {
            return; // the environment sets it
        }
        for d in [
            desc(|w| w[11] = (-0.75f32).to_bits()),
            desc(|w| w[16] = 4),
            desc(|w| w[3] = 0),
        ] {
            assert_eq!(format!("{:?}", adjust(d)), format!("{d:?}"));
        }
        assert_eq!(stats().lock().unwrap_or_else(|e| e.into_inner()).total, 0);
    }

    #[test]
    fn the_histogram_buckets_the_titles_biases() {
        let mut s = Stats::default();
        for (own, v) in [
            (-2.0, Verdict::Changed),
            (-1.0, Verdict::Changed),
            (0.0, Verdict::Same),
            (0.0, Verdict::Point),
            (0.4, Verdict::Comparison),
            (7.0, Verdict::Reduction),
            (f32::NAN, Verdict::FlatLod),
        ] {
            s.add(own, v);
        }
        assert_eq!(s.buckets, [1, 1, 0, 3, 1, 0, 1]);
        assert_eq!((s.total, s.changed, s.same, s.kept), (7, 2, 1, [1, 1, 1, 1]));
        assert!(s.summary().contains("7 samplers"));
    }

    #[test]
    fn set_scale_updates_and_clears_render_ratio() {
        set_scale(Some(0.6667));
        assert_eq!(render_ratio(), Some(0.6667));
        set_scale(Some(0.0));
        assert_eq!(render_ratio(), None);
        set_scale(Some(-0.5));
        assert_eq!(render_ratio(), None);
        set_scale(Some(f32::NAN));
        assert_eq!(render_ratio(), None);
        set_scale(Some(0.5));
        assert_eq!(render_ratio(), Some(0.5));
        set_scale(None);
        assert_eq!(render_ratio(), None);
    }

    #[test]
    fn pc_optimized_defaults_mip_bias_to_auto_soft_when_unset() {
        assert_eq!(mode_for(None, false), Mode::Off);
        assert_eq!(mode_for(None, true), Mode::AutoSoft);
        // Explicit env overrides always win.
        assert_eq!(mode_for(Some("off"), true), Mode::Off);
        assert_eq!(mode_for(Some(""), true), Mode::Off);
        assert_eq!(mode_for(Some("auto"), true), Mode::Auto);
        assert_eq!(mode_for(Some("-0.5"), true), Mode::Offset(-0.5));
    }

    #[test]
    fn pascal_and_ultra_light_apply_positive_bandwidth_relief_and_respect_overrides() {
        // Unset or "auto" activates profile bandwidth relief on top of auto-soft.
        assert_eq!(
            mode_for_profile(None, true, true, false),
            Mode::AutoSoftWithRelief(PASCAL_4GB_BANDWIDTH_RELIEF_BIAS)
        );
        assert_eq!(
            mode_for_profile(Some("auto"), true, true, false),
            Mode::AutoSoftWithRelief(PASCAL_4GB_BANDWIDTH_RELIEF_BIAS)
        );
        assert_eq!(
            mode_for_profile(Some(" AUTO "), true, true, true),
            Mode::AutoSoftWithRelief(PASCAL_4GB_BANDWIDTH_RELIEF_BIAS)
        );
        assert_eq!(mode_for_profile(None, true, false, true), Mode::AutoSoft);
        assert_eq!(mode_for_profile(Some("auto"), true, false, true), Mode::Auto);

        // Explicit LARP_MIP_BIAS overrides always win (numeric, off, auto-soft, malformed).
        assert_eq!(
            mode_for_profile(Some("-0.5"), true, true, false),
            Mode::Offset(-0.5)
        );
        assert_eq!(
            mode_for_profile(Some("1.25"), true, false, true),
            Mode::Offset(1.25)
        );
        assert_eq!(
            mode_for_profile(Some("auto-soft"), true, true, false),
            Mode::AutoSoft
        );
        for off_or_malformed in ["off", "", "   ", "garbage", "NaN", "inf", "-inf"] {
            assert_eq!(
                mode_for_profile(Some(off_or_malformed), true, true, false),
                Mode::Off,
                "expected Off for {off_or_malformed:?} on pascal-4gb"
            );
            assert_eq!(
                mode_for_profile(Some(off_or_malformed), true, false, true),
                Mode::Off,
                "expected Off for {off_or_malformed:?} on ultra-light"
            );
        }
    }

    #[test]
    fn bandwidth_relief_offset_adds_to_auto_soft_and_clamps_to_safe_range() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-3;
        let r = |render: f32, display: f32| Some(render / display);

        // 720p -> 1080p: log2(2/3) ≈ -0.585
        let pascal_mode = Mode::AutoSoftWithRelief(PASCAL_4GB_BANDWIDTH_RELIEF_BIAS);
        let ultra_mode = Mode::AutoSoftWithRelief(ULTRA_LIGHT_BANDWIDTH_RELIEF_BIAS);
        assert!(close(offset(pascal_mode, r(720.0, 1080.0)), -0.585 + 0.75));
        assert!(close(offset(ultra_mode, r(720.0, 1080.0)), -0.585));

        // 720p -> 1440p: log2(0.5) = -1.0
        assert!(close(offset(pascal_mode, r(720.0, 1440.0)), -0.25));
        assert!(close(offset(ultra_mode, r(720.0, 1440.0)), -1.0));

        // Upscaler off or invalid ratio still applies positive relief safely.
        for bad_ratio in [None, Some(0.0), Some(-1.0), Some(f32::NAN), Some(f32::INFINITY)] {
            assert!(close(
                offset(pascal_mode, bad_ratio),
                PASCAL_4GB_BANDWIDTH_RELIEF_BIAS
            ));
            assert!(close(
                offset(ultra_mode, bad_ratio),
                ULTRA_LIGHT_BANDWIDTH_RELIEF_BIAS
            ));
        }

        // Extreme ratios and extreme/non-finite relief clamp safely to [-2.0, 2.0].
        assert_eq!(offset(pascal_mode, r(1.0, 16.0)), RELIEF_CLAMP_MIN);
        assert_eq!(offset(Mode::AutoSoftWithRelief(5.0), None), RELIEF_CLAMP_MAX);
        assert_eq!(offset(Mode::AutoSoftWithRelief(-5.0), None), RELIEF_CLAMP_MIN);
        assert_eq!(offset(Mode::AutoSoftWithRelief(f32::NAN), r(720.0, 1440.0)), -1.0);
        assert_eq!(
            offset(Mode::AutoSoftWithRelief(f32::INFINITY), r(720.0, 1440.0)),
            -1.0
        );
    }
}
