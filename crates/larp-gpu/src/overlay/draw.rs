//! Lightweight CPU-side vector & dual-TrueType rasterizer for overlay panels.
//!
//! Styled after the GTA VI sunset-plum settings aesthetic:
//! - Paired typography: `Bahnschrift Condensed` (headings/tabs/sections) + `Segoe UI` (body/values).
//! - Slanted trapezoid tabs (solid white active tab with dark text).
//! - Iconic white-to-plum horizontal fade selection bar with high-contrast dark text.
//! - Real pill toggle switches for boolean on/off values and pink-sunset slider meters.

use super::palette::{self, OverlayPalette, blend, gradient3};
use super::truetype::{self, Face, Weight};
use super::{Band, CELL_W, Look, Panel, Picture, Span, Tone, row_height, size, top};

struct Canvas {
    w: u32,
    h: u32,
    pixels: Vec<[u8; 3]>,
}

impl Canvas {
    fn new(w: u32, h: u32, fill: [u8; 3]) -> Self {
        Self { w, h, pixels: vec![fill; (w * h) as usize] }
    }

    fn fill_rect(&mut self, x0: u32, y0: u32, x1: u32, y1: u32, col: [u8; 3]) {
        let (x0, x1) = (x0.min(self.w), x1.min(self.w));
        if x0 >= x1 {
            return;
        }
        for y in y0..y1.min(self.h) {
            let row = (y * self.w) as usize;
            self.pixels[row + x0 as usize..row + x1 as usize].fill(col);
        }
    }

    /// Fills a subtly slanted trapezoid (right-leaning top edge, like GTA VI tabs).
    fn fill_slanted(
        &mut self,
        x0: u32,
        y0: u32,
        x1: u32,
        y1: u32,
        skew: f32,
        fill_col: [u8; 3],
        border_col: Option<[u8; 3]>,
    ) {
        let (y0, y1) = (y0.min(self.h), y1.min(self.h));
        if y1 <= y0 || x1 <= x0 {
            return;
        }
        let fh = (y1 - y0) as f32;
        for py in y0..y1 {
            let ty = (py - y0) as f32 / fh;
            let shift = (1.0 - ty) * skew;
            let lx = x0 as f32 + shift;
            let rx = x1 as f32 + shift;
            let start = (lx.floor().max(0.0) as u32).min(self.w);
            let end = (rx.ceil().max(0.0) as u32).min(self.w);
            let row = (py * self.w) as usize;
            let is_tb = border_col.is_some() && (py == y0 || py + 1 == y1);
            for px in start..end {
                let fx = px as f32 + 0.5;
                let cov = (fx - lx).min(rx - fx).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let col = match border_col {
                    Some(bc) if is_tb || fx - lx < 1.2 || rx - fx < 1.2 => bc,
                    _ => fill_col,
                };
                let idx = row + px as usize;
                self.pixels[idx] = if cov >= 0.999 { col } else { blend(self.pixels[idx], col, cov) };
            }
        }
    }

    /// Fills an anti-aliased rounded rectangle, skipping SDF math in the interior.
    fn fill_rrect(
        &mut self,
        x0: u32,
        y0: u32,
        x1: u32,
        y1: u32,
        radius: f32,
        mut color_at: impl FnMut(f32, f32) -> [u8; 3],
    ) {
        let (x0, x1) = (x0.min(self.w), x1.min(self.w));
        let (y0, y1) = (y0.min(self.h), y1.min(self.h));
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let fw = (x1 - x0) as f32;
        let fh = (y1 - y0) as f32;
        let r = radius.min(fw * 0.5).min(fh * 0.5);
        let r_int = (r.ceil() as u32 + 1).min((x1 - x0) / 2).min((y1 - y0) / 2);
        let (ix0, ix1) = (x0 + r_int, x1 - r_int);
        let (iy0, iy1) = (y0 + r_int, y1 - r_int);

        for py in y0..y1 {
            let ty = (py - y0) as f32 / fh;
            let row_off = (py * self.w) as usize;
            if py >= iy0 && py < iy1 {
                for px in x0..x1 {
                    self.pixels[row_off + px as usize] = color_at((px - x0) as f32 / fw, ty);
                }
                continue;
            }
            let fy = py as f32 + 0.5;
            for px in x0..x1 {
                let tx = (px - x0) as f32 / fw;
                if px >= ix0 && px < ix1 {
                    self.pixels[row_off + px as usize] = color_at(tx, ty);
                    continue;
                }
                let d = sdf_rrect(px as f32 + 0.5, fy, x0 as f32, y0 as f32, x1 as f32, y1 as f32, r);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let c = color_at(tx, ty);
                    let idx = row_off + px as usize;
                    self.pixels[idx] = if cov >= 0.999 { c } else { blend(self.pixels[idx], c, cov) };
                }
            }
        }
    }

    /// Strokes an anti-aliased rounded rectangle outline, skipping all interior pixels.
    fn stroke_rrect(
        &mut self,
        x0: u32,
        y0: u32,
        x1: u32,
        y1: u32,
        radius: f32,
        thickness: f32,
        mut color_at: impl FnMut(f32, f32) -> [u8; 3],
    ) {
        let (x0, x1) = (x0.min(self.w), x1.min(self.w));
        let (y0, y1) = (y0.min(self.h), y1.min(self.h));
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let fw = (x1 - x0) as f32;
        let fh = (y1 - y0) as f32;
        let r = radius.min(fw * 0.5).min(fh * 0.5);
        let half_t = (thickness * 0.5).max(0.5);
        let band = (r.ceil() + thickness.ceil() + 2.0) as u32;
        let (ix0, ix1) = ((x0 + band).min(x1), x1.saturating_sub(band).max(x0));
        let (iy0, iy1) = ((y0 + band).min(y1), y1.saturating_sub(band).max(y0));
        let edge_t = (thickness.ceil() as u32 + 2).min((x1 - x0) / 2);

        for py in y0..y1 {
            let fy = py as f32 + 0.5;
            let ty = (py - y0) as f32 / fh;
            let row_off = (py * self.w) as usize;
            let mid_y = py >= iy0 && py < iy1;
            let ranges: [(u32, u32); 2] = if mid_y {
                [(x0, (x0 + edge_t).min(x1)), (x1.saturating_sub(edge_t).max(x0), x1)]
            } else {
                [(x0, x1), (0, 0)]
            };
            for (rx0, rx1) in ranges {
                for px in rx0..rx1 {
                    if mid_y && px >= ix0 && px < ix1 {
                        continue;
                    }
                    let d = sdf_rrect(px as f32 + 0.5, fy, x0 as f32, y0 as f32, x1 as f32, y1 as f32, r);
                    let ring = (d + half_t).abs() - half_t;
                    let cov = (0.5 - ring).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        let c = color_at((px - x0) as f32 / fw, ty);
                        let idx = row_off + px as usize;
                        self.pixels[idx] = blend(self.pixels[idx], c, cov);
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, x: i32, y: i32, max_x: u32, face: Face, h: u32, w: Weight, s: &str, col: [u8; 3]) {
        let _ = truetype::draw(&mut self.pixels, self.w, self.h, x, y, max_x, face, h, w, s, col);
    }
}

#[inline]
fn sdf_rrect(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let hx = ((x1 - x0) * 0.5 - r).max(0.0);
    let hy = ((y1 - y0) * 0.5 - r).max(0.0);
    let dx = (px - cx).abs() - hx;
    let dy = (py - cy).abs() - hy;
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r
}

#[derive(Clone, Copy)]
enum TextKind {
    Normal,
    Title,
    Section,
    Selected,
    HeadBig,
    HeadSub,
    Card,
    Footer,
    StatusPill,
}

fn is_status_pill(text: &str) -> bool {
    matches!(
        text.trim().to_ascii_lowercase().as_str(),
        "now" | "now, resets" | "next start" | "environment" | "rebind" | "listening"
    )
}

/// Detects boolean on/off setting values so we can render a sleek toggle switch.
fn parse_bool_toggle(text: &str) -> Option<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "on" | "default (on)" | "< on >" | "title (on)" => Some(true),
        "off" | "default (off)" | "< off >" | "title (off)" => Some(false),
        _ => None,
    }
}

fn draw_backdrop(c: &mut Canvas, p: &OverlayPalette) {
    // Harmonious 2-color diagonal gradient: deep ocean-teal (lower-left) -> rich emerald (upper-right).
    let upper = blend(p.surface, p.accent, 0.22);
    let mid = blend(p.bg_elevated, p.accent_tertiary, 0.14);
    let lower = blend(p.bg, p.accent_secondary, 0.06);
    let (hd, wd) = (c.h.saturating_sub(1).max(1) as f32, c.w.saturating_sub(1).max(1) as f32);
    for y in 0..c.h {
        let ty = y as f32 / hd;
        let row = (y * c.w) as usize;
        for x in 0..c.w {
            let tx = x as f32 / wd;
            let diag = (tx * 0.55 + (1.0 - ty) * 0.65).clamp(0.0, 1.0);
            c.pixels[row + x as usize] = gradient3(lower, mid, upper, diag);
        }
    }
}

fn draw_cards(c: &mut Canvas, panel: &Panel, look: &Look, p: &OverlayPalette, one: u32) {
    let mut cy = top(panel, look);
    let mut i = 0;
    while i < panel.rows.len() {
        if panel.rows[i].band != Band::Card {
            cy += row_height(&panel.rows[i].band, look);
            i += 1;
            continue;
        }
        let start_y = cy;
        while i < panel.rows.len() && panel.rows[i].band == Band::Card {
            cy += row_height(&panel.rows[i].band, look);
            i += 1;
        }
        let left = look.px(look.margin / 2);
        let right = c.w.saturating_sub(left);
        let (y0, y1) = (look.px(start_y) + one, look.px(cy).saturating_sub(one));
        let rad = (5.0 * look.scale).max(3.0);
        let fill = blend(p.bg, p.bg_elevated, 0.72);
        c.fill_rrect(left, y0, right, y1, rad, |_, _| fill);
        // Thin lavender top accent hairline like the right-side description panel in the reference.
        c.fill_rect(left + 4, y0, right.saturating_sub(4), y0 + one, blend(p.border, p.fg, 0.25));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_band(
    c: &mut Canvas,
    band: &Band,
    next_band: Option<&Band>,
    y: u32,
    rh: u32,
    w: u32,
    look: &Look,
    p: &OverlayPalette,
    one: u32,
    row_has_spans: bool,
) {
    let (y0, y1) = (look.px(y), look.px(y + rh));
    match band {
        Band::Title => {
            let (x0, x1) = (one, c.w.saturating_sub(one));
            c.fill_rect(x0, y0, x1, y1, blend(p.bg, p.bg_elevated, 0.55));
            c.fill_rect(look.px(look.margin), y1.saturating_sub(one), c.w.saturating_sub(look.px(look.margin)), y1, blend(p.border, p.fg, 0.18));
        }
        Band::Section => {
            let left = look.px(look.margin);
            let right = c.w.saturating_sub(left);
            c.fill_rect(left, y1.saturating_sub(one), right, y1, blend(p.border, p.fg, 0.22));
        }
        Band::Footer => {
            let (x0, x1) = (one, c.w.saturating_sub(one));
            c.fill_rect(x0, y0, x1, y0 + one, blend(p.border, p.fg, 0.18));
            c.fill_rect(x0, y0 + one, x1, y1, blend(p.bg, p.bg_elevated, 0.35));
        }
        Band::Selected => {
            // Iconic white-to-translucent-emerald horizontal fade bar!
            let left = look.px(look.margin / 2);
            let right = c.w.saturating_sub(left);
            let pad_y = one.min(y1.saturating_sub(y0) / 6);
            let (sy0, sy1) = (y0 + pad_y, y1.saturating_sub(pad_y).max(y0 + pad_y + one));
            let fade_end = blend(p.surface_hover, p.fg, 0.20);
            let span_w = right.saturating_sub(left).max(1) as f32;
            for py in sy0..sy1.min(c.h) {
                let is_border = py == sy0 || py + 1 == sy1;
                let row = (py * c.w) as usize;
                for px in left..right.min(c.w) {
                    let tx = (px - left) as f32 / span_w;
                    let t = ((tx - 0.42) / 0.58).clamp(0.0, 1.0).powf(1.15);
                    let col = blend(p.fg, fade_end, t);
                    c.pixels[row + px as usize] = if is_border { blend(col, p.fg, 0.35) } else { col };
                }
            }
        }
        Band::Plain => {
            // Delicate hairline under option rows, skipped before meters/sections/rules/footers.
            let skip = matches!(next_band, Some(Band::Meter { .. } | Band::Section | Band::Rule | Band::Footer) | None);
            if row_has_spans && !skip {
                let left = look.px(look.margin);
                let right = c.w.saturating_sub(left);
                c.fill_rect(left, y1.saturating_sub(one), right, y1, blend(p.bg_elevated, p.fg, 0.10));
            }
        }
        Band::Rule => {
            let line = look.px(y + rh / 2);
            let (x0, x1) = (look.px(look.margin), c.w.saturating_sub(look.px(look.margin)));
            c.fill_rect(x0, line, x1, line + one, blend(p.bg_elevated, p.fg, 0.14));
        }
        Band::Bars(bars) => {
            let (left, right) = (look.margin, w - look.margin);
            let (top_g, base) = (y + 3, y + rh - 3);
            let graph_h = base.saturating_sub(top_g).max(4);
            let (gx0, gy0, gx1, gy1) = (look.px(left), look.px(top_g), look.px(right), look.px(base));
            let track = blend(p.bg, p.bg_elevated, 0.55);
            let rad = (4.0 * look.scale).max(2.0);
            c.fill_rrect(gx0, gy0, gx1, gy1 + one, rad, |_, _| track);
            let ref_col = blend(track, p.fg, 0.10);
            for frac in [1u32, 2, 3] {
                let ry = look.px(top_g + graph_h * frac / 4);
                c.fill_rect(gx0 + 2, ry, gx1.saturating_sub(2), ry + one, ref_col);
            }
            let shown = bars.len().min(((right - left).saturating_sub(4) / 3) as usize);
            let mut x = right.saturating_sub(2) - shown as u32 * 3;
            for &(tall, tone_of) in &bars[bars.len() - shown..] {
                let bar = (u32::from(tall) * (graph_h - 2) / 255).max(u32::from(tall > 0));
                let col_top = if tone_of == Tone::Fixed { p.warn } else { p.accent };
                let col_bot = if tone_of == Tone::Fixed { p.danger } else { p.accent_secondary };
                let (bx0, bx1, by0, by1) = (look.px(x), look.px(x + 2), look.px(base - bar), look.px(base));
                let bh = by1.saturating_sub(by0).max(1) as f32;
                let cap_y1 = (by0 + one).min(by1);
                for py in by0..by1.min(c.h) {
                    let ty = (py - by0) as f32 / bh;
                    let gcol = if py < cap_y1 {
                        blend(col_top, p.fg, 0.45)
                    } else {
                        blend(blend(col_top, col_bot, ty), track, 0.20 + ty * 0.65)
                    };
                    let row = (py * c.w) as usize;
                    c.pixels[row + bx0.min(c.w) as usize..row + bx1.min(c.w) as usize].fill(gcol);
                }
                x += 3;
            }
            c.stroke_rrect(gx0, gy0, gx1, gy1 + one, rad, 1.0, |_, _| blend(p.border, p.fg, 0.16));
        }
        Band::Meter { parts, mark, thick } => {
            // Sleek pink-sunset slider bar with vertical tick mark (like Reference Image 1).
            let (left, right) = (look.px(look.margin), look.px(w - look.margin));
            let top_y = look.px(y + 1);
            let bottom_y = look.px(y + 1 + u32::from(*thick)).max(top_y + 2);
            let rad = ((bottom_y - top_y) as f32 * 0.5).max(1.5);
            let track = blend(p.bg, p.fg, 0.16);
            c.fill_rrect(left, top_y, right, bottom_y, rad, |_, _| track);
            let along = |at: u64| left + (at * u64::from(right - left) / u64::from(u16::MAX)) as u32;
            let mut at = 0u64;
            for &(len, colour) in parts {
                let next = (at + u64::from(len)).min(u64::from(u16::MAX));
                let (sx0, sx1) = (along(at), along(next));
                if sx1 > sx0 {
                    let seg_r = if at == 0 || next == u64::from(u16::MAX) { rad } else { 0.5 };
                    c.fill_rrect(sx0, top_y, sx1, bottom_y, seg_r, |_, ty| blend(colour, p.fg, (1.0 - ty) * 0.20));
                }
                at = next;
            }
            if let Some(mark) = mark {
                let x = along(u64::from(*mark)).min(right.saturating_sub(one));
                c.fill_rect(x, y0, x + one, y1, p.fg);
            }
        }
        Band::Card | Band::Head => {}
    }
}

fn draw_toggle_switch(c: &mut Canvas, x: u32, y0: u32, row_h: u32, on: bool, selected: bool, look: &Look, p: &OverlayPalette) {
    let sw = look.px(28).max(18);
    let sh = look.px(13).max(9).min(row_h.saturating_sub(4));
    let sy0 = y0 + row_h.saturating_sub(sh) / 2;
    let rad = sh as f32 * 0.5;
    let track = if on {
        p.accent
    } else if selected {
        blend(p.bg_elevated, p.fg, 0.25)
    } else {
        blend(p.bg, p.fg, 0.14)
    };
    let border = if on {
        blend(p.accent, p.fg, 0.35)
    } else if selected {
        p.bg
    } else {
        blend(p.border, p.fg, 0.35)
    };
    c.fill_rrect(x, sy0, x + sw, sy0 + sh, rad, |_, _| track);
    c.stroke_rrect(x, sy0, x + sw, sy0 + sh, rad, 1.0, |_, _| border);
    let pad = look.px(2).max(2);
    let knob = sh.saturating_sub(2 * pad).max(4);
    let kx = if on { x + sw - pad - knob } else { x + pad };
    let ky = sy0 + pad;
    c.fill_rrect(kx, ky, kx + knob, ky + knob, knob as f32 * 0.5, |_, _| p.fg);
}

#[allow(clippy::too_many_arguments)]
fn draw_footer(c: &mut Canvas, text: &str, y0: u32, row_h: u32, right_limit: u32, look: &Look, p: &OverlayPalette) {
    let font_h = (13.0 * look.scale).round().max(9.0) as u32;
    let key_h = (12.0 * look.scale).round().max(9.0) as u32;
    let (pad_x, gap) = (look.px(6).max(4), look.px(6).max(4));

    let mut tokens: Vec<(bool, &str)> = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        if open > 0 {
            tokens.push((false, &rest[..open]));
        }
        if let Some(close) = rest[open + 1..].find(']') {
            tokens.push((true, &rest[open + 1..open + 1 + close]));
            rest = &rest[open + 2 + close..];
        } else {
            tokens.push((false, &rest[open..]));
            rest = "";
            break;
        }
    }
    if !rest.is_empty() {
        tokens.push((false, rest));
    }

    let total_w: u32 = tokens.iter().map(|&(is_key, part)| {
        if is_key {
            truetype::measure(part, Face::Condensed, key_h, Weight::Bold).map_or(20, |(w, _)| w) + 2 * pad_x + gap
        } else {
            truetype::measure(part, Face::Condensed, font_h, Weight::Bold).map_or(16, |(w, _)| w) + 2
        }
    }).sum();

    let mut cur_x = right_limit.saturating_sub(total_w).max(look.px(look.margin));
    let dark_ink = [0x09, 0x1a, 0x12];
    for (is_key, part) in tokens {
        if is_key {
            let (tw, th) = truetype::measure(part, Face::Condensed, key_h, Weight::Bold).unwrap_or((20, key_h));
            let kw = tw + 2 * pad_x;
            let kh = (th + look.px(4).max(3)).min(row_h.saturating_sub(4));
            let ky0 = y0 + row_h.saturating_sub(kh) / 2;
            let rad = (3.5 * look.scale).max(2.5);
            // Crisp white keycap pill with dark bold text (like L1/R1/X/O in the reference!).
            c.fill_rrect(cur_x, ky0, cur_x + kw, ky0 + kh, rad, |_, _| p.fg);
            c.text((cur_x + pad_x) as i32, (ky0 + kh.saturating_sub(th) / 2) as i32, cur_x + kw, Face::Condensed, key_h, Weight::Bold, part, dark_ink);
            cur_x += kw + gap;
        } else {
            let upper = part.to_ascii_uppercase();
            let (tw, th) = truetype::measure(&upper, Face::Condensed, font_h, Weight::Bold).unwrap_or((16, font_h));
            let ty = (y0 + row_h.saturating_sub(th) / 2) as i32;
            c.text(cur_x as i32, ty, right_limit, Face::Condensed, font_h, Weight::Bold, &upper, p.fg_muted);
            cur_x += tw + 2;
        }
    }
}

fn mask_rounded_frame(c: &mut Canvas, look: &Look, p: &OverlayPalette) {
    let rad = (8.0 * look.scale).max(5.0);
    let r_int = (rad.ceil() as u32 + 2).min(c.w / 2).min(c.h / 2);
    let corner_bg = [0, 0, 0];
    for py in 0..c.h {
        if py >= r_int && py < c.h.saturating_sub(r_int) {
            continue;
        }
        let fy = py as f32 + 0.5;
        let row = (py * c.w) as usize;
        for px in 0..c.w {
            if px >= r_int && px < c.w.saturating_sub(r_int) {
                continue;
            }
            let d = sdf_rrect(px as f32 + 0.5, fy, 0.0, 0.0, c.w as f32, c.h as f32, rad);
            if d > 0.5 {
                c.pixels[row + px as usize] = corner_bg;
            } else if d > -0.5 {
                c.pixels[row + px as usize] = blend(corner_bg, c.pixels[row + px as usize], (0.5 - d).clamp(0.0, 1.0));
            }
        }
    }
    c.stroke_rrect(0, 0, c.w, c.h, rad, 1.0, |tx, ty| {
        blend(p.border, gradient3(p.accent, p.accent_tertiary, p.accent_secondary, tx), (1.0 - ty) * 0.42)
    });
}

/// Rasterizes `panel` with `look` into an RGB [`Picture`].
pub(super) fn raster(panel: &Panel, look: Look) -> Picture {
    let p = palette::current();
    let (w, h) = size(panel, &look);
    let (width, height) = (look.px(w).max(1), look.px(h).max(1));
    let one = look.px(1).max(1);
    let mut c = Canvas::new(width, height, p.bg);

    draw_backdrop(&mut c, p);
    draw_cards(&mut c, panel, &look, p, one);

    let mut y = top(panel, &look);
    let mut texts: Vec<(u32, u32, u32, TextKind, &str, [u8; 3], Tone, bool, bool)> = Vec::new();
    for (idx, row) in panel.rows.iter().enumerate() {
        let rh = row_height(&row.band, &look);
        let next_band = panel.rows.get(idx + 1).map(|r| &r.band);
        draw_band(&mut c, &row.band, next_band, y, rh, w, &look, p, one, !row.spans.is_empty());
        if !matches!(row.band, Band::Bars(_) | Band::Meter { .. } | Band::Rule) {
            let (y0, y1) = (look.px(y), look.px(y + rh));
            let is_sel = row.band == Band::Selected;
            for (n, span) in row.spans.iter().enumerate() {
                let kind = classify_span(&row.band, n, span);
                let right_aligned = n > 0
                    && u32::from(span.column) + span.text.chars().count() as u32 + 1 >= u32::from(panel.columns);
                texts.push((
                    u32::from(span.column),
                    y0,
                    y1,
                    kind,
                    span.text.as_str(),
                    palette::tone(span.tone),
                    span.tone,
                    is_sel,
                    right_aligned,
                ));
            }
        }
        y += rh;
    }

    let body_px = (15.5 * look.scale).round().max(11.0) as u32;
    let small_px = (13.5 * look.scale).round().max(10.0) as u32;
    let head_px = (19.0 * look.scale).round().max(13.0) as u32;
    let big_px = (34.0 * look.scale).round().max(18.0) as u32;
    let content_right = width.saturating_sub(look.px(look.margin));
    let right_limit = width.saturating_sub(look.px(look.margin / 2));
    let dark_ink = [0x09, 0x1a, 0x12];

    for (col, y0, y1, kind, text, colour, raw_tone, is_sel, right_aligned) in texts {
        let x = look.px(look.margin + col * CELL_W);
        let row_h = y1.saturating_sub(y0);
        match kind {
            TextKind::Title => {
                // Active `[TAB]` / `[BADGE]` -> solid white slanted trapezoid with dark condensed text!
                if let Some(inner) = text.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                    let fh = (15.0 * look.scale).round().max(10.0) as u32;
                    let (tw, th) = truetype::measure(inner, Face::Condensed, fh, Weight::Bold).unwrap_or((inner.len() as u32 * 8, fh));
                    let (pad_x, pad_y) = (look.px(10).max(7), look.px(3).max(2));
                    let (pw, ph) = (tw + 2 * pad_x, (th + 2 * pad_y).min(row_h.saturating_sub(6)));
                    let bx0 = if right_aligned {
                        content_right.saturating_sub(pw + 4)
                    } else {
                        x.min(content_right.saturating_sub(pw + 4))
                    };
                    let by0 = y0 + row_h.saturating_sub(ph) / 2;
                    c.fill_slanted(bx0, by0, bx0 + pw, by0 + ph, 4.0 * look.scale, p.fg, None);
                    c.text((bx0 + pad_x + 1) as i32, (by0 + ph.saturating_sub(th) / 2) as i32, bx0 + pw + 4, Face::Condensed, fh, Weight::Bold, inner, dark_ink);
                } else if col > 20 && raw_tone == Tone::Dim {
                    // Inactive slanted tab trapezoid (subtle translucent emerald with thin border)!
                    let inner = text.trim();
                    let fh = (15.0 * look.scale).round().max(10.0) as u32;
                    let (tw, th) = truetype::measure(inner, Face::Condensed, fh, Weight::Bold).unwrap_or((inner.len() as u32 * 8, fh));
                    let (pad_x, pad_y) = (look.px(9).max(6), look.px(3).max(2));
                    let (pw, ph) = (tw + 2 * pad_x, (th + 2 * pad_y).min(row_h.saturating_sub(6)));
                    let bx0 = if right_aligned {
                        content_right.saturating_sub(pw + 4)
                    } else {
                        x.min(content_right.saturating_sub(pw + 4))
                    };
                    let by0 = y0 + row_h.saturating_sub(ph) / 2;
                    let tab_bg = blend(p.surface, p.fg, 0.06);
                    let tab_bd = blend(p.border, p.fg, 0.16);
                    c.fill_slanted(bx0, by0, bx0 + pw, by0 + ph, 4.0 * look.scale, tab_bg, Some(tab_bd));
                    c.text((bx0 + pad_x + 1) as i32, (by0 + ph.saturating_sub(th) / 2) as i32, bx0 + pw + 4, Face::Condensed, fh, Weight::Bold, inner, p.fg);
                } else {
                    let fh = if col <= 12 { head_px } else { small_px };
                    let (tw, th) = truetype::measure(text, Face::Condensed, fh, Weight::Bold).unwrap_or((0, fh));
                    let dx = if right_aligned { content_right.saturating_sub(tw) } else { x };
                    c.text(dx as i32, (y0 + row_h.saturating_sub(th) / 2) as i32, right_limit, Face::Condensed, fh, Weight::Bold, text, colour);
                }
            }
            TextKind::StatusPill => {
                let label = text.trim().to_ascii_uppercase();
                let fh = (12.0 * look.scale).round().max(9.0) as u32;
                let (tw, th) = truetype::measure(&label, Face::Condensed, fh, Weight::Bold).unwrap_or((label.len() as u32 * 7, fh));
                let (pad_x, pad_y) = (look.px(7).max(5), look.px(2).max(2));
                let (pw, ph) = (tw + 2 * pad_x, (th + 2 * pad_y).min(row_h.saturating_sub(4)));
                let bx0 = x.min(content_right.saturating_sub(pw));
                let by0 = y0 + row_h.saturating_sub(ph) / 2;
                let rad = (ph as f32 * 0.5).max(3.0);
                let fill = if is_sel { blend(p.bg, colour, 0.30) } else { blend(p.bg, colour, 0.18) };
                c.fill_rrect(bx0, by0, bx0 + pw, by0 + ph, rad, |_, _| fill);
                c.stroke_rrect(bx0, by0, bx0 + pw, by0 + ph, rad, 1.0, |_, _| blend(p.bg, colour, 0.65));
                c.text((bx0 + pad_x) as i32, (by0 + ph.saturating_sub(th) / 2) as i32, bx0 + pw, Face::Condensed, fh, Weight::Bold, &label, colour);
            }
            TextKind::Footer => draw_footer(&mut c, text, y0, row_h, content_right, &look, p),
            TextKind::HeadBig => {
                let th = truetype::measure(text, Face::Condensed, big_px, Weight::Bold).map_or(big_px, |(_, h)| h);
                c.text(x as i32, (y0 + row_h.saturating_sub(th) / 2) as i32, right_limit, Face::Condensed, big_px, Weight::Bold, text, colour);
            }
            TextKind::HeadSub => {
                let (tw, th) = truetype::measure(text, Face::Ui, body_px, Weight::SemiBold).unwrap_or((0, body_px));
                let dx = if right_aligned { content_right.saturating_sub(tw) } else { x };
                c.text(dx as i32, y1.saturating_sub(th + look.px(6).max(3)) as i32, right_limit, Face::Ui, body_px, Weight::SemiBold, text, colour);
            }
            TextKind::Section => {
                let upper = text.to_ascii_uppercase();
                let fh = (15.0 * look.scale).round().max(10.0) as u32;
                let (tw, th) = truetype::measure(&upper, Face::Condensed, fh, Weight::Bold).unwrap_or((0, fh));
                let dx = if right_aligned { content_right.saturating_sub(tw) } else { x };
                let dy = y1.saturating_sub(th + look.px(4).max(3));
                let col_out = if raw_tone == Tone::Dim { p.fg } else { colour };
                c.text(dx as i32, dy as i32, right_limit, Face::Condensed, fh, Weight::Bold, &upper, col_out);
            }
            TextKind::Selected => {
                let weight = if raw_tone == Tone::Heading { Weight::SemiBold } else { Weight::Medium };
                let (tw, th) = truetype::measure(text, Face::Ui, body_px, weight).unwrap_or((0, body_px));
                let dx = if right_aligned { content_right.saturating_sub(tw) } else { x };
                let ty = (y0 + row_h.saturating_sub(th) / 2) as i32;
                c.text(dx as i32, ty, right_limit, Face::Ui, body_px, weight, text, dark_ink);
                if raw_tone == Tone::Value
                    && let Some(on) = parse_bool_toggle(text)
                {
                    draw_toggle_switch(&mut c, dx + tw + look.px(8).max(5), y0, row_h, on, true, &look, p);
                }
            }
            TextKind::Card => {
                let th = truetype::measure(text, Face::Ui, small_px, Weight::Regular).map_or(small_px, |(_, h)| h);
                c.text(x as i32, (y0 + row_h.saturating_sub(th) / 2) as i32, content_right, Face::Ui, small_px, Weight::Regular, text, colour);
            }
            TextKind::Normal => {
                let weight = if raw_tone == Tone::Heading { Weight::SemiBold } else { Weight::Regular };
                let (tw, th) = truetype::measure(text, Face::Ui, body_px, weight).unwrap_or((0, body_px));
                let dx = if right_aligned { content_right.saturating_sub(tw) } else { x };
                let ty = (y0 + row_h.saturating_sub(th) / 2) as i32;
                c.text(dx as i32, ty, right_limit, Face::Ui, body_px, weight, text, colour);
                if raw_tone == Tone::Value
                    && let Some(on) = parse_bool_toggle(text)
                {
                    draw_toggle_switch(&mut c, dx + tw + look.px(8).max(5), y0, row_h, on, false, &look, p);
                }
            }
        }
    }

    if look.border {
        mask_rounded_frame(&mut c, &look, p);
    }

    Picture { width, height, pixels: c.pixels }
}

fn classify_span(band: &Band, idx: usize, span: &Span) -> TextKind {
    match band {
        Band::Title => TextKind::Title,
        Band::Section => TextKind::Section,
        Band::Selected => if is_status_pill(&span.text) { TextKind::StatusPill } else { TextKind::Selected },
        Band::Card => TextKind::Card,
        Band::Footer => TextKind::Footer,
        Band::Head => if idx == 0 { TextKind::HeadBig } else { TextKind::HeadSub },
        _ if is_status_pill(&span.text) && matches!(span.tone, Tone::Now | Tone::Later | Tone::Fixed | Tone::Dim) => {
            TextKind::StatusPill
        }
        _ => TextKind::Normal,
    }
}
