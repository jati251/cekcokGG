//! Theme palette, color helpers, and `LARP_OVERLAY_THEME` parsing for all
//! in-game overlays (F9 performance HUD, F10 settings menu, pipeline banner).

use std::sync::OnceLock;

use super::Tone;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct OverlayPalette {
    pub(super) bg: [u8; 3],
    pub(super) bg_elevated: [u8; 3],
    pub(super) surface: [u8; 3],
    pub(super) surface_hover: [u8; 3],
    pub(super) border: [u8; 3],
    pub(super) border_strong: [u8; 3],
    pub(super) fg: [u8; 3],
    pub(super) fg_muted: [u8; 3],
    pub(super) fg_subtle: [u8; 3],
    pub(super) accent: [u8; 3],
    pub(super) accent_secondary: [u8; 3],
    pub(super) accent_tertiary: [u8; 3],
    pub(super) ok: [u8; 3],
    pub(super) warn: [u8; 3],
    pub(super) danger: [u8; 3],
}

#[inline]
pub(super) fn blend(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    std::array::from_fn(|i| {
        (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    })
}

#[inline]
pub(super) fn gradient3(a: [u8; 3], mid: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.52 {
        blend(a, mid, t / 0.52)
    } else {
        blend(mid, b, (t - 0.52) / 0.48)
    }
}

fn parse_hex_rgb(value: &str) -> Option<[u8; 3]> {
    let hex = value.trim().strip_prefix('#').unwrap_or(value.trim());
    if hex.len() != 6 {
        return None;
    }
    Some([
        u8::from_str_radix(&hex[0..2], 16).ok()?,
        u8::from_str_radix(&hex[2..4], 16).ok()?,
        u8::from_str_radix(&hex[4..6], 16).ok()?,
    ])
}

impl OverlayPalette {
    /// Signature cekcokGG Duotone Emerald & Ocean Teal palette: deep ocean-teal
    /// to rich forest-emerald backdrop, crisp white active highlights, and
    /// harmonious emerald + cyan-teal accents.
    pub(super) const CEKCOK: Self = Self {
        bg: [0x08, 0x16, 0x1f],            // Deep ocean teal-navy
        bg_elevated: [0x0e, 0x24, 0x29],   // Dark lagoon teal
        surface: [0x15, 0x36, 0x30],       // Rich emerald-teal
        surface_hover: [0x1f, 0x4b, 0x47], // Elevated lagoon highlight
        border: [0x26, 0x5c, 0x56],        // Clean teal-jade border
        border_strong: [0x38, 0x85, 0x7c], // Crisp aqua-jade border
        fg: [0xff, 0xff, 0xff],
        fg_muted: [0x94, 0xc2, 0xc0],      // Soft seafoam-slate muted
        fg_subtle: [0x5e, 0x8c, 0x8a],
        accent: [0x34, 0xd3, 0x99],        // Vibrant emerald green
        accent_secondary: [0x22, 0xd3, 0xee], // Luminous cyan-teal
        accent_tertiary: [0x14, 0xb8, 0xa6],  // Bridge turquoise-teal
        ok: [0x4a, 0xde, 0x80],
        warn: [0xfb, 0xbf, 0x24],
        danger: [0xfb, 0x71, 0x85],
    };

    const VICE: Self = Self {
        bg: [0x0b, 0x09, 0x14],
        bg_elevated: [0x14, 0x10, 0x22],
        surface: [0x1d, 0x18, 0x30],
        surface_hover: [0x29, 0x22, 0x42],
        border: [0x2f, 0x27, 0x4a],
        border_strong: [0x4c, 0x3f, 0x73],
        fg: [0xf8, 0xf6, 0xff],
        fg_muted: [0xb1, 0xa7, 0xcc],
        fg_subtle: [0x75, 0x6b, 0x94],
        accent: [0xff, 0x2e, 0x93],
        accent_secondary: [0x00, 0xe5, 0xff],
        accent_tertiary: [0xff, 0x6b, 0x2b],
        ok: [0x2e, 0xe6, 0xa6],
        warn: [0xff, 0xc8, 0x57],
        danger: [0xff, 0x5c, 0x8a],
    };

    const EMBER: Self = Self {
        bg: [0x0c, 0x0b, 0x0a],
        bg_elevated: [0x14, 0x12, 0x10],
        surface: [0x1c, 0x19, 0x17],
        surface_hover: [0x26, 0x22, 0x1f],
        border: [0x2a, 0x25, 0x22],
        border_strong: [0x43, 0x3b, 0x35],
        fg: [0xf5, 0xf2, 0xee],
        fg_muted: [0xa8, 0x9f, 0x96],
        fg_subtle: [0x73, 0x6a, 0x62],
        accent: [0xf9, 0x73, 0x16],
        accent_secondary: [0xf9, 0x73, 0x16],
        accent_tertiary: [0xfb, 0x92, 0x3c],
        ok: [0x4a, 0xde, 0x80],
        warn: [0xfb, 0xbf, 0x24],
        danger: [0xf8, 0x71, 0x71],
    };

    const OBSIDIAN: Self = Self {
        bg: [0x0c, 0x0c, 0x0c],
        bg_elevated: [0x12, 0x12, 0x12],
        surface: [0x18, 0x18, 0x18],
        surface_hover: [0x22, 0x22, 0x22],
        border: [0x26, 0x26, 0x26],
        border_strong: [0x3e, 0x3e, 0x3e],
        fg: [0xf2, 0xf2, 0xf2],
        fg_muted: [0xa3, 0xa3, 0xa3],
        fg_subtle: [0x6e, 0x6e, 0x6e],
        accent: [0xf5, 0xf5, 0xf5],
        accent_secondary: [0xd4, 0xd4, 0xd4],
        accent_tertiary: [0xa3, 0xa3, 0xa3],
        ok: [0x7f, 0xa6, 0x8a],
        warn: [0xbf, 0xa0, 0x6c],
        danger: [0xbf, 0x75, 0x75],
    };

    const PAPER: Self = Self {
        bg: [0xf7, 0xf6, 0xf3],
        bg_elevated: [0xfd, 0xfd, 0xfc],
        surface: [0xef, 0xed, 0xe8],
        surface_hover: [0xe5, 0xe2, 0xdb],
        border: [0xde, 0xdb, 0xd4],
        border_strong: [0xb5, 0xb0, 0xa6],
        fg: [0x14, 0x14, 0x13],
        fg_muted: [0x52, 0x50, 0x4c],
        fg_subtle: [0x82, 0x7f, 0x78],
        accent: [0x14, 0x14, 0x13],
        accent_secondary: [0x29, 0x28, 0x26],
        accent_tertiary: [0x52, 0x50, 0x4c],
        ok: [0x3f, 0x6b, 0x4b],
        warn: [0x8f, 0x6c, 0x2e],
        danger: [0x94, 0x3d, 0x3d],
    };

    const ZINC: Self = Self {
        bg: [0x18, 0x18, 0x1b],
        bg_elevated: [0x1f, 0x1f, 0x23],
        surface: [0x27, 0x27, 0x2c],
        surface_hover: [0x31, 0x31, 0x38],
        border: [0x32, 0x32, 0x3a],
        border_strong: [0x4d, 0x4d, 0x59],
        fg: [0xf4, 0xf4, 0xf6],
        fg_muted: [0xa1, 0xa1, 0xaa],
        fg_subtle: [0x71, 0x71, 0x7a],
        accent: [0xf4, 0xf4, 0xf6],
        accent_secondary: [0xd4, 0xd4, 0xd8],
        accent_tertiary: [0xa1, 0xa1, 0xaa],
        ok: [0x7e, 0xa6, 0x8d],
        warn: [0xc2, 0xa4, 0x6e],
        danger: [0xc2, 0x78, 0x7c],
    };

    const CHALK: Self = Self {
        bg: [0xe6, 0xe6, 0xe4],
        bg_elevated: [0xf0, 0xf0, 0xee],
        surface: [0xdc, 0xdc, 0xd9],
        surface_hover: [0xd0, 0xd0, 0xcc],
        border: [0xc4, 0xc4, 0xc0],
        border_strong: [0x92, 0x92, 0x8d],
        fg: [0x17, 0x17, 0x17],
        fg_muted: [0x4a, 0x4a, 0x48],
        fg_subtle: [0x72, 0x72, 0x6f],
        accent: [0x1a, 0x1a, 0x1a],
        accent_secondary: [0x33, 0x33, 0x32],
        accent_tertiary: [0x5a, 0x5a, 0x57],
        ok: [0x38, 0x61, 0x44],
        warn: [0x87, 0x64, 0x28],
        danger: [0x8c, 0x38, 0x38],
    };

    const INK: Self = Self {
        bg: [0x00, 0x00, 0x00],
        bg_elevated: [0x08, 0x08, 0x08],
        surface: [0x11, 0x11, 0x11],
        surface_hover: [0x1d, 0x1d, 0x1d],
        border: [0x2c, 0x2c, 0x2c],
        border_strong: [0x68, 0x68, 0x68],
        fg: [0xff, 0xff, 0xff],
        fg_muted: [0xc2, 0xc2, 0xc2],
        fg_subtle: [0x80, 0x80, 0x80],
        accent: [0xff, 0xff, 0xff],
        accent_secondary: [0xff, 0xff, 0xff],
        accent_tertiary: [0xc2, 0xc2, 0xc2],
        ok: [0xff, 0xff, 0xff],
        warn: [0xb8, 0xb8, 0xb8],
        danger: [0xff, 0xff, 0xff],
    };

    fn from_preset(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "cekcok" | "cekcokgg" => Some(Self::CEKCOK),
            "vice" => Some(Self::VICE),
            "ember" => Some(Self::EMBER),
            "obsidian" => Some(Self::OBSIDIAN),
            "paper" => Some(Self::PAPER),
            "zinc" => Some(Self::ZINC),
            "chalk" => Some(Self::CHALK),
            "ink" => Some(Self::INK),
            _ => None,
        }
    }

    pub(super) fn parse(spec: &str) -> Self {
        let mut p = Self::CEKCOK;
        let (mut custom_accent, mut custom_secondary, mut custom_tertiary) = (false, false, false);
        for part in spec.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            if let Some((key, val)) = part.split_once('=') {
                if key.eq_ignore_ascii_case("preset") {
                    if let Some(preset) = Self::from_preset(val) {
                        p = preset;
                    }
                    continue;
                }
                let Some(rgb) = parse_hex_rgb(val) else { continue };
                match key.trim().to_ascii_lowercase().as_str() {
                    "bg" => p.bg = rgb,
                    "bg-elevated" => p.bg_elevated = rgb,
                    "surface" => p.surface = rgb,
                    "surface-hover" => p.surface_hover = rgb,
                    "border" => p.border = rgb,
                    "border-strong" => p.border_strong = rgb,
                    "fg" => p.fg = rgb,
                    "fg-muted" => p.fg_muted = rgb,
                    "fg-subtle" => p.fg_subtle = rgb,
                    "accent" => { p.accent = rgb; custom_accent = true; }
                    "accent-secondary" | "cyan" => { p.accent_secondary = rgb; custom_secondary = true; }
                    "accent-tertiary" | "magenta" => { p.accent_tertiary = rgb; custom_tertiary = true; }
                    "ok" => p.ok = rgb,
                    "warn" => p.warn = rgb,
                    "danger" => p.danger = rgb,
                    _ => {}
                }
            } else if let Some(preset) = Self::from_preset(part) {
                p = preset;
            }
        }
        if custom_accent && !custom_secondary && !custom_tertiary {
            if p.bg == Self::CEKCOK.bg && p.accent == Self::CEKCOK.accent {
                p.accent_secondary = Self::CEKCOK.accent_secondary;
                p.accent_tertiary = Self::CEKCOK.accent_tertiary;
            } else if p.bg == Self::VICE.bg && p.accent == Self::VICE.accent {
                p.accent_secondary = Self::VICE.accent_secondary;
                p.accent_tertiary = Self::VICE.accent_tertiary;
            } else {
                p.accent_secondary = p.accent;
                p.accent_tertiary = blend(p.accent, p.fg, 0.22);
            }
        }
        p
    }
}

pub(super) fn current() -> &'static OverlayPalette {
    static PALETTE: OnceLock<OverlayPalette> = OnceLock::new();
    PALETTE.get_or_init(|| {
        std::env::var("LARP_OVERLAY_THEME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(|s| OverlayPalette::parse(&s))
            .unwrap_or(OverlayPalette::CEKCOK)
    })
}

pub(super) fn tone(t: Tone) -> [u8; 3] {
    let p = current();
    match t {
        Tone::Heading => p.fg,
        Tone::Text => blend(p.fg, p.fg_muted, 0.14),
        Tone::Dim => p.fg_muted,
        Tone::Value => p.fg,
        Tone::Fixed => p.danger,
        Tone::Now => p.ok,
        Tone::Later => p.warn,
        Tone::Rgb(colour) => colour,
    }
}

#[cfg(test)]
mod tests {
    use super::OverlayPalette;

    #[test]
    fn overlay_palette_parses_presets_and_token_overrides() {
        assert_eq!(OverlayPalette::parse("cekcok"), OverlayPalette::CEKCOK);
        assert_eq!(OverlayPalette::parse("cekcokGG"), OverlayPalette::CEKCOK);
        assert_eq!(OverlayPalette::parse("vice"), OverlayPalette::VICE);
        assert_eq!(OverlayPalette::parse("ember"), OverlayPalette::EMBER);
        assert_eq!(OverlayPalette::parse("paper"), OverlayPalette::PAPER);
        assert_eq!(OverlayPalette::parse("ink"), OverlayPalette::INK);
        assert_eq!(OverlayPalette::parse("unknown"), OverlayPalette::CEKCOK);

        let custom = OverlayPalette::parse("obsidian;accent=#ff5500;bg=#101010;ok=#00ff88");
        assert_eq!(custom.bg, [0x10, 0x10, 0x10]);
        assert_eq!(custom.accent, [0xff, 0x55, 0x00]);
        assert_eq!(custom.ok, [0x00, 0xff, 0x88]);
        assert_eq!(custom.fg, OverlayPalette::OBSIDIAN.fg);
    }
}
