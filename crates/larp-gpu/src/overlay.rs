//! Panels of text the layer draws over the frame it presents: the settings
//! menu (`larp_hle::settings`) in the middle, the performance panel
//! ([`perf`]) in the top left corner, and the pipelines' progress
//! (`crate::pipeline`) in the middle of the top, each shown and hidden on
//! its own.
//! Drawn on the host side, at the output size, after the title's frame is
//! copied into the swap chain's buffer.
//!
//! A panel is opaque. It is drawn into pixels on the processor once per
//! change of its content, into an upload buffer of its own, and each
//! present while it shows copies that buffer into the back buffer
//! (`CopyTextureRegion`), on either path a picture reaches the swap chain
//! by (`Host::present`, and frame generation's own presents). With none
//! shown, the present reads one flag and nothing else is done; nothing runs
//! on the recording threads. The performance panel is rasterized and
//! uploaded by its own worker, so a present only records the copy.

mod draw;
mod palette;
pub mod perf;
mod truetype;

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use draw::raster;

/// The colour of a span of text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Heading,
    Text,
    Dim,
    /// A value as it stands.
    Value,
    /// A value fixed elsewhere (by the environment).
    Fixed,
    /// "Takes effect at once".
    Now,
    /// "Takes effect at the next start".
    Later,
    /// A colour of its own (the performance panel's memory pools).
    Rgb([u8; 3]),
}

/// What a row is, which sets its height and its background.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Band {
    Plain,
    /// The panel's title row.
    Title,
    /// A subtle tinted section sub-header strip.
    Section,
    /// The row the cursor is on.
    Selected,
    /// A menu row with an inline track between two grid columns. The mark
    /// is in 65,535ths of the track.
    Slider { selected: bool, start: u16, end: u16, mark: u16 },
    /// A recessed inspector/info card row with a subtle left accent bar.
    Card,
    /// An anchored bottom footer bar for keybind hints.
    Footer,
    /// A thin row with a line across.
    Rule,
    /// A bar graph across the row, oldest bar first, the newest against
    /// the right margin: each bar's height (255 the row's) and colour.
    /// Its spans are not drawn.
    Bars(Vec<(u8, Tone)>),
    /// A row of two lines' height whose first span is drawn at twice the
    /// size (each of its characters takes two columns); the other spans
    /// stand on its baseline.
    Head,
    /// A thin bar across the row, `thick` pixels high before scaling, a
    /// pixel below the row's top: a dim track, the parts laid on it from
    /// the left (each's length in 65,535ths of the track, and its colour),
    /// and a light mark across the row's height at `mark` (the same
    /// scale). The row is three pixels higher than the bar. Its spans are
    /// not drawn.
    Meter { parts: Vec<(u16, [u8; 3])>, mark: Option<u16>, thick: u8 },
}

/// Text at a column of the panel's grid.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub column: u16,
    pub text: String,
    pub tone: Tone,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub band: Band,
    pub spans: Vec<Span>,
}

/// A panel: rows of spans on a grid `columns` characters wide (what is
/// past the edge is cut).
#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    pub columns: u16,
    pub rows: Vec<Row>,
}

/// A place a panel is drawn at, each with a panel of its own: the middle
/// of the output (the menu's, [`show`]), its top left corner
/// ([`show_in_corner`]) and the middle of its top ([`show_at_top`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Middle = 0,
    Corner = 1,
    Top = 2,
}

const PLACES: [Place; 3] = [Place::Middle, Place::Corner, Place::Top];

/// A place's panel: whether it shows, and the panel with its number (one
/// more at each show, over all places).
struct Slot {
    shown: AtomicBool,
    panel: Mutex<Option<(u64, Panel)>>,
}

static SLOTS: [Slot; 3] = [const { Slot { shown: AtomicBool::new(false), panel: Mutex::new(None) } }; 3];
/// Whether any panel shows: the one thing the present reads while none does.
static SHOWN: AtomicBool = AtomicBool::new(false);
/// Held while a place's flag and [`SHOWN`] change together, so that one
/// place hiding does not clear [`SHOWN`] while the other is being shown.
static CHANGING: Mutex<()> = Mutex::new(());
static NUMBER: AtomicU64 = AtomicU64::new(0);

fn put(place: Place, panel: Panel) {
    let slot = &SLOTS[place as usize];
    let number = NUMBER.fetch_add(1, Ordering::Relaxed) + 1;
    *slot.panel.lock().unwrap_or_else(|e| e.into_inner()) = Some((number, panel));
    mark_shown(place);
}

fn mark_shown(place: Place) {
    let slot = &SLOTS[place as usize];
    let _changing = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    slot.shown.store(true, Ordering::Release);
    SHOWN.store(true, Ordering::Release);
}

fn take_away(place: Place) {
    let _changing = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    SLOTS[place as usize].shown.store(false, Ordering::Release);
    SHOWN.store(SLOTS.iter().any(|s| s.shown.load(Ordering::Acquire)), Ordering::Release);
}

/// Shows `panel` in the middle from the next present on, in place of the
/// one shown there.
pub fn show(panel: Panel) {
    put(Place::Middle, panel);
}

/// Shows no panel in the middle from the next present on.
pub fn hide() {
    take_away(Place::Middle);
}

/// Shows `panel` in the top left corner from the next present on, in place
/// of the one shown there.
pub(crate) fn show_in_corner(panel: Panel) {
    put(Place::Corner, panel);
}

/// Shows no panel in the corner from the next present on.
pub(crate) fn hide_corner() {
    take_away(Place::Corner);
}

static PANEL_PERCENT: AtomicU32 = AtomicU32::new(100);

/// Resize the F9 panel on its next drawing, within 75% to 200%.
pub fn ask_panel_scale(percent: u32) {
    PANEL_PERCENT.store(percent.clamp(75, 200), Ordering::Relaxed);
}

/// The requested F9 size before fitting the panel to the output.
pub fn panel_scale() -> u32 {
    PANEL_PERCENT.load(Ordering::Relaxed)
}

/// Shows `panel` in the middle of the top from the next present on, in
/// place of the one shown there.
pub fn show_at_top(panel: Panel) {
    put(Place::Top, panel);
}

/// Shows no panel at the top from the next present on.
pub fn hide_top() {
    take_away(Place::Top);
}

/// Whether a panel is to be drawn.
pub(crate) fn shown() -> bool {
    SHOWN.load(Ordering::Acquire)
}

/// A cell of the grid before scaling: the smoothed glyph (10 x 18) and a
/// pixel of space on either side and below it.
const CELL_W: u32 = 10;
const ROW_H: u32 = 25;
const TITLE_H: u32 = 36;
const RULE_H: u32 = 10;
const MARGIN: u32 = 18;

/// How a panel is drawn: the scale of its pixels, and its spacing before scaling.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    scale: f32,
    margin: u32,
    row: u32,
    border: bool,
}

impl Look {
    fn menu(scale: f32) -> Look {
        Look { scale, margin: MARGIN, row: ROW_H, border: true }
    }

    fn corner(scale: f32) -> Look {
        Look { scale, margin: 16, row: 22, border: true }
    }

    fn px(&self, v: u32) -> u32 {
        (v as f32 * self.scale).round() as u32
    }
}

pub fn accent_rgb() -> [u8; 3] {
    palette::current().accent
}

pub fn secondary_rgb() -> [u8; 3] {
    palette::current().accent_secondary
}

pub fn tertiary_rgb() -> [u8; 3] {
    palette::current().accent_tertiary
}

pub fn ok_rgb() -> [u8; 3] {
    palette::current().ok
}

pub(crate) fn free_rgb() -> [u8; 3] {
    palette::current().border_strong
}

pub(crate) fn other_rgb() -> [u8; 3] {
    palette::current().fg_subtle
}

pub(crate) fn unnamed_rgb() -> [u8; 3] {
    palette::current().surface_hover
}

fn row_height(band: &Band, look: &Look) -> u32 {
    match band {
        Band::Title => TITLE_H,
        Band::Section => look.row + 6,
        Band::Card => look.row.saturating_sub(1).max(20),
        Band::Footer => look.row + 8,
        Band::Rule => RULE_H,
        Band::Bars(_) | Band::Head => 2 * look.row,
        Band::Meter { thick, .. } => u32::from(*thick) + 8,
        Band::Plain | Band::Selected | Band::Slider { .. } => look.row,
    }
}

fn top(panel: &Panel, look: &Look) -> u32 {
    if panel.rows.first().is_some_and(|r| r.band == Band::Title) { 1 } else { look.margin }
}

fn bottom_margin(panel: &Panel, look: &Look) -> u32 {
    if panel.rows.last().is_some_and(|r| r.band == Band::Footer) { 1 } else { look.margin }
}

fn size(panel: &Panel, look: &Look) -> (u32, u32) {
    let width = 2 * look.margin + u32::from(panel.columns) * CELL_W;
    let height = top(panel, look)
        + bottom_margin(panel, look)
        + panel.rows.iter().map(|r| row_height(&r.band, look)).sum::<u32>();
    (width, height)
}

fn menu_scale(panel: &Panel, width: u32, height: u32) -> Option<f32> {
    let (w, h) = size(panel, &Look::menu(1.0));
    let max_w = (width * 9) / 10;
    let max_h = (height * 9) / 10;
    let target = ((height as f32 / 1080.0) * 10.0).round() as u32;
    let mut eighths = target.clamp(4, 32);
    while eighths >= 4 {
        let s = eighths as f32 / 8.0;
        let look = Look::menu(s);
        if look.px(w) <= max_w && look.px(h) <= max_h {
            return Some(s);
        }
        eighths -= 1;
    }
    None
}

/// The pointer's fractional column on the settings slider row. During a
/// drag keep tracking horizontally even if the pointer leaves the row.
/// The cursor is normalized to the client area, which may stretch the output.
pub fn menu_slider_column(output: (u32, u32), cursor: [f32; 2], dragging: bool) -> Option<f32> {
    let slot = &SLOTS[Place::Middle as usize];
    if !slot.shown.load(Ordering::Acquire) {
        return None;
    }
    let guard = slot.panel.lock().unwrap_or_else(|e| e.into_inner());
    slider_column(&guard.as_ref()?.1, output, cursor, dragging)
}

fn slider_column(panel: &Panel, (width, height): (u32, u32), [x, y]: [f32; 2], dragging: bool) -> Option<f32> {
    let s = menu_scale(panel, width, height)?;
    let look = Look::menu(s);
    let (w, h) = size(panel, &look);
    let (img_w, img_h) = (look.px(w).max(1), look.px(h).max(1));
    let local = |v: f32, output: u32, extent: u32| {
        (v * output as f32 - (output.saturating_sub(extent) / 2) as f32) / look.scale
    };
    let y = local(y, height, img_h);
    let mut at = top(panel, &look);
    for row in &panel.rows {
        let bottom = at + row_height(&row.band, &look);
        if matches!(row.band, Band::Slider { .. }) && (dragging || (at as f32..bottom as f32).contains(&y)) {
            return Some((local(x, width, img_w) - look.margin as f32) / CELL_W as f32);
        }
        at = bottom;
    }
    None
}

/// A panel drawn: `width` x `height` pixels, RGB, rows top to bottom.
pub(crate) struct Picture {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<[u8; 3]>,
}


/// How a back buffer's texel is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Texel {
    Rgba8,
    Bgra8,
    Rgb10a2,
    /// Four half floats; the colours are made linear.
    Rgba16f,
}

impl Texel {
    pub(crate) fn bytes(self) -> usize {
        if self == Texel::Rgba16f { 8 } else { 4 }
    }
}

/// An f32 in [0, 1] as an IEEE half (normal values and zero only).
fn half(v: f32) -> u16 {
    if v <= 0.0 {
        return 0;
    }
    let bits = v.to_bits();
    let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
    if exp <= 0 {
        return 0;
    }
    ((exp as u16) << 10) | ((bits >> 13) & 0x3FF) as u16
}

/// Writes `picture` into `to`, rows `pitch` bytes apart, as `texel`s.
/// The colours are display values: stored as they are in the eight- and
/// ten-bit formats (which the title's frame fills with display values),
/// made linear for the float one.
///
/// # Safety
/// `to` must be writable for `pitch * picture.height` bytes, and `pitch`
/// at least `picture.width * texel.bytes()`.
pub(crate) unsafe fn encode(picture: &Picture, texel: Texel, to: *mut u8, pitch: usize) {
    let pq = (texel == Texel::Rgb10a2 && crate::hdr::hdr_active()).then(crate::hdr::paper_white);
    let mut pq_cache: std::collections::HashMap<[u8; 3], u32> = std::collections::HashMap::new();
    let linear = |v: u8| {
        let c = f32::from(v) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    for y in 0..picture.height as usize {
        let row = &picture.pixels[y * picture.width as usize..(y + 1) * picture.width as usize];
        // SAFETY: inside the caller's rows.
        let out = unsafe { to.add(y * pitch) };
        for (x, &[r, g, b]) in row.iter().enumerate() {
            // SAFETY: as above; `x` is below the width.
            unsafe {
                match texel {
                    Texel::Rgba8 => out
                        .add(4 * x)
                        .cast::<[u8; 4]>()
                        .write_unaligned([r, g, b, 255]),
                    Texel::Bgra8 => out
                        .add(4 * x)
                        .cast::<[u8; 4]>()
                        .write_unaligned([b, g, r, 255]),
                    Texel::Rgb10a2 => {
                        let ten = |v: u8| u32::from(v) * 1023 / 255;
                        let v = match pq {
                            Some(white) => *pq_cache
                                .entry([r, g, b])
                                .or_insert_with(|| crate::hdr::pq_word([r, g, b], white)),
                            None => ten(r) | ten(g) << 10 | ten(b) << 20 | 3 << 30,
                        };
                        out.add(4 * x).cast::<u32>().write_unaligned(v);
                    }
                    Texel::Rgba16f => {
                        let v = [half(linear(r)), half(linear(g)), half(linear(b)), half(1.0)];
                        out.add(8 * x).cast::<[u16; 4]>().write_unaligned(v);
                    }
                }
            }
        }
    }
}

fn changed_panel(place: Place, drawn: u64) -> Option<(u64, Panel)> {
    let panel = SLOTS[place as usize].panel.lock().unwrap_or_else(|e| e.into_inner());
    let (number, panel) = panel.as_ref()?;
    (*number != drawn).then(|| (*number, panel.clone()))
}

/// The panel to draw at `place`: its number, its picture and the look it
/// was drawn with (`look_of` gives it, or none if the panel does not fit),
/// unless it is the one numbered `drawn`. Drawn outside the place's lock,
/// which [`show`] takes.
fn picture(place: Place, drawn: u64, look_of: impl FnOnce(&Panel) -> Option<Look>) -> Option<(u64, Picture, Look)> {
    let (number, panel) = changed_panel(place, drawn)?;
    let look = look_of(&panel)?;
    Some((number, raster(&panel, look), look))
}

pub(crate) use copy::record;
use copy::{Output as CornerOutput, Prepared, prepare_corner};

/// The copy of the drawn panel into the back buffer (D3D12).
mod copy {
    use std::sync::Mutex;

    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;

    use super::{
        Look, PLACES, Panel, Picture, Place, SLOTS, Texel, changed_panel, encode, menu_scale, panel_scale, perf,
        raster, size,
    };

    /// The output geometry and scale key for a drawn panel upload.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct Output {
        pub(super) width: u32,
        pub(super) height: u32,
        pub(super) format: DXGI_FORMAT,
        pub(super) panel_percent: Option<u32>,
    }

    impl Output {
        pub(super) fn new(place: Place, width: u32, height: u32, format: DXGI_FORMAT) -> Self {
            Self {
                width,
                height,
                format,
                panel_percent: (place == Place::Corner).then(panel_scale),
            }
        }
    }

    /// A place's drawn panel: an upload buffer laid out as a texture of the
    /// back buffer's format, for one output, and the number of the panel in
    /// it. A changed panel is drawn into a new buffer; the one before lives
    /// on with the lists that copy from it.
    struct Drawn {
        output: Output,
        panel: Option<Prepared>,
        number: u64,
    }

    #[derive(Clone)]
    pub(super) struct Prepared {
        buffer: ID3D12Resource,
        footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
        inset: u32,
    }

    /// Between the corner's panel and the output's edges, before scaling.
    const CORNER_INSET: u32 = 16;

    fn scale_for(dpi: u32, client_height: u32, back_height: u32, percent: u32) -> f32 {
        const AT_96_DPI: f32 = 0.625;
        let stretch = if client_height > 0 { back_height as f32 / client_height as f32 } else { 1.0 };
        let base = dpi as f32 / 96.0 * AT_96_DPI * stretch * (percent as f32 / 100.0);
        ((base * 16.0).round() / 16.0).clamp(0.5, 4.0)
    }

    fn fit_corner(panel: &Panel, output: Output, dpi: u32, client_height: u32) -> Option<Look> {
        let percent = output.panel_percent.unwrap_or(100);
        let fits = |look: Look| {
            let (w, h) = size(panel, &look);
            look.px(w + 2 * CORNER_INSET) <= output.width && look.px(h + 2 * CORNER_INSET) <= output.height
        };
        let requested = scale_for(dpi, client_height, output.height, percent);
        let look = Look::corner(requested);
        if fits(look) {
            return Some(look);
        }
        // Shrink in 1/16th steps down to 0.5 so a large F9 panel still fits.
        let mut steps = (requested * 16.0).round() as u32;
        while steps > 8 {
            steps -= 1;
            let candidate = Look::corner(steps as f32 / 16.0);
            if fits(candidate) {
                return Some(candidate);
            }
        }
        None
    }

    static DRAWN: [Mutex<Option<Drawn>>; 3] = [const { Mutex::new(None) }; 3];

    fn texel(format: DXGI_FORMAT) -> Option<Texel> {
        Some(match format {
            DXGI_FORMAT_R8G8B8A8_UNORM => Texel::Rgba8,
            DXGI_FORMAT_B8G8R8A8_UNORM => Texel::Bgra8,
            DXGI_FORMAT_R10G10B10A2_UNORM => Texel::Rgb10a2,
            DXGI_FORMAT_R16G16B16A16_FLOAT => Texel::Rgba16f,
            _ => return None,
        })
    }

    fn corner_look(panel: &Panel, output: Output) -> Option<Look> {
        let (dpi, client_height) = crate::host::shown_dpi().unwrap_or((96, output.height));
        fit_corner(panel, output, dpi, client_height)
    }

    fn prepare(
        host: &crate::host::Host,
        picture: &Picture,
        format: DXGI_FORMAT,
        texel: Texel,
        inset: u32,
    ) -> Option<Prepared> {
        let pitch = (u64::from(picture.width) * texel.bytes() as u64)
            .next_multiple_of(u64::from(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT));
        let (buffer, data) = host.upload_buffer(crate::hostmem::Pool::Upload, pitch * u64::from(picture.height))?;
        let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
            Offset: 0,
            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                Format: format,
                Width: picture.width,
                Height: picture.height,
                Depth: 1,
                RowPitch: pitch as u32,
            },
        };
        // SAFETY: the new mapped buffer holds pitch bytes for each row.
        unsafe { encode(picture, texel, data, pitch as usize) };
        Some(Prepared { buffer, footprint, inset })
    }

    pub(super) fn prepare_corner(panel: &Panel, output: Output) -> Option<Prepared> {
        let host = crate::host::host()?;
        let look = corner_look(panel, output)?;
        let picture = raster(panel, look);
        prepare(host, &picture, output.format, texel(output.format)?, look.px(CORNER_INSET))
    }

    /// Records into `list` the copies of the panels shown into `back` (in
    /// the copy-destination state, `width` x `height` of `format`), drawing
    /// a panel first if it changed. Returns the buffers copied from, which
    /// the caller keeps until the list has run; `None` if nothing was
    /// recorded.
    pub(crate) fn record(
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        format: DXGI_FORMAT,
        width: u32,
        height: u32,
    ) -> Option<Vec<ID3D12Resource>> {
        let texel = texel(format)?;
        let buffers: Vec<ID3D12Resource> = PLACES
            .iter()
            .filter(|&&place| SLOTS[place as usize].shown.load(std::sync::atomic::Ordering::Acquire))
            .filter_map(|&place| record_one(host, list, back, format, texel, width, height, place))
            .collect();
        (!buffers.is_empty()).then_some(buffers)
    }

    /// [`record`] for the panel at `place`.
    #[allow(clippy::too_many_arguments)]
    fn record_one(
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        format: DXGI_FORMAT,
        texel: Texel,
        width: u32,
        height: u32,
        place: Place,
    ) -> Option<ID3D12Resource> {
        let output = Output::new(place, width, height, format);
        if place == Place::Corner && perf::off_present() {
            let ready = perf::drawn(output)?;
            return record_prepared(list, back, width, height, place, &ready);
        }
        let mut drawn = DRAWN[place as usize].lock().unwrap_or_else(|e| e.into_inner());
        if drawn.as_ref().is_some_and(|d| d.output != output) {
            *drawn = None;
        }
        let d = drawn.get_or_insert_with(|| Drawn { output, panel: None, number: 0 });
        let look_of = |panel: &Panel| match place {
            Place::Middle => menu_scale(panel, width, height).map(Look::menu),
            Place::Corner | Place::Top => corner_look(panel, output),
        };
        if let Some((number, panel)) = changed_panel(place, d.number) {
            // An unrenderable replacement must not freeze the old panel.
            d.panel = None;
            let look = look_of(&panel)?;
            let picture = raster(&panel, look);
            let inset = if place == Place::Middle { 0 } else { look.px(CORNER_INSET) };
            d.panel = Some(prepare(host, &picture, format, texel, inset)?);
            d.number = number;
        }
        record_prepared(list, back, width, height, place, d.panel.as_ref()?)
    }

    fn record_prepared(
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        width: u32,
        height: u32,
        place: Place,
        panel: &Prepared,
    ) -> Option<ID3D12Resource> {
        let Prepared { buffer, footprint, inset } = panel;
        let inset = *inset;
        let f = footprint.Footprint;
        if f.Width + inset > width || f.Height + inset > height {
            return None;
        }
        let (x, y) = match place {
            Place::Middle => ((width - f.Width) / 2, (height - f.Height) / 2),
            Place::Corner => (inset, inset),
            Place::Top => ((width - f.Width) / 2, inset),
        };
        let from = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: a borrowed pointer the location never releases.
            pResource: unsafe { std::mem::transmute_copy(buffer) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: *footprint },
        };
        let to = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: as above.
            pResource: unsafe { std::mem::transmute_copy(back) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        // SAFETY: an open list; the back buffer is a copy destination and
        // holds the footprint at (x, y); the caller keeps the buffer until
        // the list has run.
        unsafe { list.CopyTextureRegion(&to, x, y, 0, &from, None) };
        Some(buffer.clone())
    }
}

/// A rasterized overlay panel ready for external viewers (e.g. the web UI previewer).
pub struct PreviewPanel {
    pub place: &'static str,
    pub number: u64,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Rasterizes every currently shown overlay panel (`Middle`, `Corner`, `Top`)
/// for an output of `width` x `height` pixels at `dpi` (e.g. 96), using the
/// exact same scaling, layout, and placement as the D3D12 present path.
pub fn render_preview(width: u32, height: u32, dpi: u32) -> Vec<PreviewPanel> {
    const CORNER_INSET: u32 = 16;
    let corner_scale = ((dpi as f32 / 96.0 * 0.625 * 8.0).round() / 8.0).clamp(0.5, 4.0);
    let mut out = Vec::new();
    for &place in &PLACES {
        if !SLOTS[place as usize].shown.load(Ordering::Acquire) {
            continue;
        }
        let look_of = |panel: &Panel| match place {
            Place::Middle => menu_scale(panel, width, height).map(Look::menu),
            Place::Corner | Place::Top => {
                let look = Look::corner(corner_scale);
                let (w, h) = size(panel, &look);
                (look.px(w + 2 * CORNER_INSET) <= width && look.px(h + 2 * CORNER_INSET) <= height).then_some(look)
            }
        };
        let Some((number, pic, look)) = picture(place, 0, look_of) else {
            continue;
        };
        let inset = if place == Place::Middle { 0 } else { look.px(CORNER_INSET) };
        if pic.width + inset > width || pic.height + inset > height {
            continue;
        }
        let (x, y) = match place {
            Place::Middle => ((width - pic.width) / 2, (height - pic.height) / 2),
            Place::Corner => (inset, inset),
            Place::Top => ((width - pic.width) / 2, inset),
        };
        let mut rgba = Vec::with_capacity(pic.pixels.len() * 4);
        for [r, g, b] in pic.pixels {
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
        let place_name = match place {
            Place::Middle => "middle",
            Place::Corner => "corner",
            Place::Top => "top",
        };
        out.push(PreviewPanel {
            place: place_name,
            number,
            x,
            y,
            width: pic.width,
            height: pic.height,
            rgba,
        });
    }
    out
}
