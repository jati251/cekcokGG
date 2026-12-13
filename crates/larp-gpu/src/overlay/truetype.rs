//! Lightweight, cached Windows GDI TrueType text rasterizer supporting two
//! paired modern faces:
//! - [`Face::Condensed`] (`Bahnschrift Condensed`): tall uppercase headings, tabs, hero FPS.
//! - [`Face::Ui`] (`Segoe UI`): clean, airy body labels, values, and descriptions.

use std::sync::Mutex;

use windows::Win32::Foundation::{COLORREF, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLIP_DEFAULT_PRECIS,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH,
    DIB_RGB_COLORS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_TOP, DeleteDC, DeleteObject,
    DrawTextW, FF_SWISS, FW_BOLD, FW_MEDIUM, FW_NORMAL, FW_SEMIBOLD, GetTextExtentPoint32W,
    HBITMAP, HDC, HFONT, HGDIOBJ, OUT_TT_PRECIS, SelectObject, SetBkMode, SetTextColor,
    TRANSPARENT,
};
use windows::core::PCWSTR;

const FACE_CONDENSED: &[u16] = &[
    b'B' as u16, b'a' as u16, b'h' as u16, b'n' as u16, b's' as u16, b'c' as u16,
    b'h' as u16, b'r' as u16, b'i' as u16, b'f' as u16, b't' as u16, b' ' as u16,
    b'C' as u16, b'o' as u16, b'n' as u16, b'd' as u16, b'e' as u16, b'n' as u16,
    b's' as u16, b'e' as u16, b'd' as u16, 0,
];

const FACE_SEGOE_UI: &[u16] = &[
    b'S' as u16, b'e' as u16, b'g' as u16, b'o' as u16, b'e' as u16, b' ' as u16,
    b'U' as u16, b'I' as u16, 0,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Face {
    Condensed,
    Ui,
}

impl Face {
    fn ptr(self) -> *const u16 {
        match self {
            Face::Condensed => FACE_CONDENSED.as_ptr(),
            Face::Ui => FACE_SEGOE_UI.as_ptr(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Weight {
    Regular,
    Medium,
    SemiBold,
    Bold,
}

impl Weight {
    fn gdi(self) -> i32 {
        match self {
            Weight::Regular => FW_NORMAL.0 as i32,
            Weight::Medium => FW_MEDIUM.0 as i32,
            Weight::SemiBold => FW_SEMIBOLD.0 as i32,
            Weight::Bold => FW_BOLD.0 as i32,
        }
    }
}

struct Scratch {
    hdc: HDC,
    bmp: HBITMAP,
    bits: *mut u32,
    w: i32,
    h: i32,
    fonts: Vec<((Face, i32, Weight), HFONT)>,
}

// SAFETY: `Scratch` is exclusively accessed while holding `SCRATCH`'s `Mutex`.
unsafe impl Send for Scratch {}

impl Scratch {
    fn new(w: i32, h: i32) -> Option<Self> {
        unsafe {
            let hdc = CreateCompatibleDC(None);
            if hdc.is_invalid() {
                return None;
            }
            let (bmp, bits) = Self::make_dib(hdc, w, h)?;
            SelectObject(hdc, HGDIOBJ(bmp.0));
            let _ = SetBkMode(hdc, TRANSPARENT);
            let _ = SetTextColor(hdc, COLORREF(0x00FF_FFFF));
            Some(Self { hdc, bmp, bits, w, h, fonts: Vec::new() })
        }
    }

    unsafe fn make_dib(hdc: HDC, w: i32, h: i32) -> Option<(HBITMAP, *mut u32)> {
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bmp = unsafe { CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }.ok()?;
        if bits.is_null() {
            unsafe { let _ = DeleteObject(HGDIOBJ(bmp.0)); }
            return None;
        }
        Some((bmp, bits.cast::<u32>()))
    }

    fn ensure(&mut self, w: i32, h: i32) -> bool {
        if w <= self.w && h <= self.h {
            return true;
        }
        let nw = (w.max(self.w).max(256) as u32).next_power_of_two() as i32;
        let nh = (h.max(self.h).max(64) as u32).next_power_of_two() as i32;
        unsafe {
            let Some((bmp, bits)) = Self::make_dib(self.hdc, nw, nh) else { return false };
            SelectObject(self.hdc, HGDIOBJ(bmp.0));
            let _ = DeleteObject(HGDIOBJ(self.bmp.0));
            self.bmp = bmp;
            self.bits = bits;
            self.w = nw;
            self.h = nh;
            true
        }
    }

    fn font(&mut self, face: Face, height_px: u32, weight: Weight) -> Option<HFONT> {
        let key = (face, height_px.max(8) as i32, weight);
        if let Some(&(_, font)) = self.fonts.iter().find(|&&(k, _)| k == key) {
            return Some(font);
        }
        let font = unsafe {
            CreateFontW(
                -key.1,
                0,
                0,
                0,
                weight.gdi(),
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_TT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
                PCWSTR(face.ptr()),
            )
        };
        if font.is_invalid() {
            return None;
        }
        self.fonts.push((key, font));
        Some(font)
    }

    fn measure_wide(&mut self, wide: &[u16], face: Face, height_px: u32, weight: Weight) -> Option<(i32, i32)> {
        let font = self.font(face, height_px, weight)?;
        let mut sz = SIZE::default();
        let ok = unsafe {
            SelectObject(self.hdc, HGDIOBJ(font.0));
            GetTextExtentPoint32W(self.hdc, wide, &mut sz).as_bool()
        };
        ok.then_some((sz.cx.max(0), sz.cy.max(0)))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        unsafe {
            for &(_, font) in &self.fonts {
                let _ = DeleteObject(HGDIOBJ(font.0));
            }
            let _ = DeleteObject(HGDIOBJ(self.bmp.0));
            let _ = DeleteDC(self.hdc);
        }
    }
}

static SCRATCH: Mutex<Option<Scratch>> = Mutex::new(None);

fn with_scratch<R>(f: impl FnOnce(&mut Scratch) -> Option<R>) -> Option<R> {
    let mut guard = SCRATCH.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Scratch::new(512, 96);
    }
    f(guard.as_mut()?)
}

/// Measures `text` width and height in pixels for `(face, height_px, weight)`.
pub(super) fn measure(text: &str, face: Face, height_px: u32, weight: Weight) -> Option<(u32, u32)> {
    if text.is_empty() {
        return Some((0, height_px));
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    with_scratch(|s| s.measure_wide(&wide, face, height_px, weight).map(|(w, h)| (w as u32, h as u32)))
}

/// Draws anti-aliased TrueType `text` onto `pixels` (`buf_w` x `buf_h` RGB).
#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    pixels: &mut [[u8; 3]],
    buf_w: u32,
    buf_h: u32,
    x: i32,
    y: i32,
    max_x: u32,
    face: Face,
    height_px: u32,
    weight: Weight,
    text: &str,
    colour: [u8; 3],
) -> Option<u32> {
    if text.is_empty() {
        return Some(0);
    }
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    with_scratch(|s| {
        let (cx, cy) = s.measure_wide(&wide, face, height_px, weight)?;
        if cx <= 0 || cy <= 0 {
            return Some(0);
        }
        let (tw, th) = (cx + 4, cy + 4);
        if !s.ensure(tw, th) {
            return None;
        }
        unsafe {
            for row in 0..th {
                std::ptr::write_bytes(s.bits.add((row * s.w) as usize), 0, tw as usize);
            }
            let mut rc = RECT { left: 0, top: 0, right: tw, bottom: th };
            let _ = DrawTextW(s.hdc, &mut wide, &mut rc, DT_LEFT | DT_TOP | DT_SINGLELINE | DT_NOPREFIX);

            let x_limit = max_x.min(buf_w) as i32;
            for gy in 0..th {
                let py = y + gy;
                if py < 0 || py >= buf_h as i32 {
                    continue;
                }
                let src_row = s.bits.add((gy * s.w) as usize);
                let dst_row = (py as u32 * buf_w) as usize;
                for gx in 0..tw {
                    let px_x = x + gx;
                    if px_x < 0 || px_x >= x_limit {
                        continue;
                    }
                    let cov = ((*src_row.add(gx as usize) >> 8) & 0xFF) as u32;
                    if cov == 0 {
                        continue;
                    }
                    let dst = &mut pixels[dst_row + px_x as usize];
                    if cov == 255 {
                        *dst = colour;
                    } else {
                        let inv = 255 - cov;
                        for i in 0..3 {
                            dst[i] = ((u32::from(dst[i]) * inv + u32::from(colour[i]) * cov + 127) / 255) as u8;
                        }
                    }
                }
            }
        }
        Some(cx as u32)
    })
}
