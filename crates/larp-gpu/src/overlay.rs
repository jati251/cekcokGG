//! Panels of text the layer draws over the frame it presents: the settings
//! menu (`larp_hle::settings`) in the middle, the performance panel
//! ([`perf`]) in the top left corner, the pipelines' progress
//! (`crate::pipeline`) in the middle of the top, and the performance
//! advisor's alert or limiter bar ([`advisor`]) under it, each shown and
//! hidden on its own.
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

pub mod advisor;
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
/// ([`show_in_corner`]), the middle of its top ([`show_at_top`]) and,
/// under that, the advisor's ([`show_alert`]): never over the F9 panel,
/// made smaller to fit, and not drawn while the settings menu shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Middle = 0,
    Corner = 1,
    Top = 2,
    /// In the middle of the top too, below the panel at [`Place::Top`]
    /// while that one shows (the startup progress bar is never covered).
    Alert = 3,
}

const PLACES: [Place; 4] = [Place::Middle, Place::Corner, Place::Top, Place::Alert];

/// A place's panel: whether it shows, and the panel with its number (one
/// more at each show, over all places).
struct Slot {
    shown: AtomicBool,
    panel: Mutex<Option<(u64, Panel)>>,
}

static SLOTS: [Slot; 4] = [const { Slot { shown: AtomicBool::new(false), panel: Mutex::new(None) } }; 4];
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

/// Shows the advisor's `panel` under the top's from the next present on.
pub(crate) fn show_alert(panel: Panel) {
    put(Place::Alert, panel);
}

/// Shows no advisor panel from the next present on.
pub(crate) fn hide_alert() {
    take_away(Place::Alert);
}

/// Whether the settings menu shows (its panel in the middle).
pub(crate) fn menu_shown() -> bool {
    SLOTS[Place::Middle as usize].shown.load(Ordering::Acquire)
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

pub(crate) fn warn_rgb() -> [u8; 3] {
    palette::current().warn
}

pub(crate) fn danger_rgb() -> [u8; 3] {
    palette::current().danger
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
/// made linear for the float one. HDR10 uploads use the paper white bits
/// captured with the output, including when a worker draws the panel later.
///
/// # Safety
/// `to` must be writable for `pitch * picture.height` bytes, and `pitch`
/// at least `picture.width * texel.bytes()`.
pub(crate) unsafe fn encode_with_white(picture: &Picture, texel: Texel, to: *mut u8, pitch: usize, pq_white: Option<u32>) {
    let pq = pq_white.map(f32::from_bits);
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
        Look, PLACES, Panel, Picture, Place, SLOTS, Texel, changed_panel, encode_with_white, menu_scale,
        panel_scale, perf, raster, size,
    };

    /// The output geometry, scale, and HDR paper white key for a drawn panel upload.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct Output {
        pub(super) width: u32,
        pub(super) height: u32,
        pub(super) format: DXGI_FORMAT,
        pub(super) panel_percent: Option<u32>,
        pq_white: Option<u32>,
    }

    impl Output {
        /// An existing HDR upload can stay visible while F9 redraws at a new
        /// brightness. A resize, scale change or SDR transition must discard it.
        pub(super) fn only_white_changed(self, next: Self) -> bool {
            self.pq_white.is_some()
                && next.pq_white.is_some()
                && self != next
                && Self { pq_white: next.pq_white, ..self } == next
        }

        pub(super) fn new(place: Place, width: u32, height: u32, format: DXGI_FORMAT, hdr_white: Option<f32>) -> Self {
            let panel_percent = (place == Place::Corner).then(panel_scale);
            let pq_white = if format == DXGI_FORMAT_R10G10B10A2_UNORM { hdr_white.map(f32::to_bits) } else { None };
            Self {
                width,
                height,
                format,
                panel_percent,
                pq_white,
            }
        }
    }

    /// What the advisor's panel keeps clear of, in the output's pixels,
    /// from the panels recorded before it in the same present: the F9
    /// panel's right and bottom edges, and the bottom of the top's panel
    /// (0 for a panel not drawn).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    struct Room {
        reserve_alert: bool,
        corner_right: u32,
        corner_bottom: u32,
        top_bottom: u32,
    }

    /// A place's drawn panel: an upload buffer laid out as a texture of the
    /// back buffer's format, for one output, and the number of the panel in
    /// it. A changed panel is drawn into a new buffer; the one before lives
    /// on with the lists that copy from it.
    struct Drawn {
        output: Output,
        panel: Option<Prepared>,
        number: u64,
        /// The panel of `number`, kept to fit it again when the room
        /// around it changes (the advisor's, [`Place::Alert`]).
        source: Panel,
        /// The room `look` was fitted to; [`Room::default`] but for the
        /// advisor's.
        room: Room,
        /// The look `panel` is drawn at; `None` when `source` fits nowhere.
        /// Kept, so a panel that fits nowhere costs nothing at each present
        /// until it, the output or its room changes.
        look: Option<Look>,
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

    static DRAWN: [Mutex<Option<Drawn>>; 4] = [const { Mutex::new(None) }; 4];

    /// Where the advisor's panel goes, in the order tried.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Spot {
        /// In the middle under the top's panel, moved right of the F9 panel
        /// it would cover.
        Beside,
        /// Below the F9 panel.
        Under,
    }

    const SPOTS: [Spot; 2] = [Spot::Beside, Spot::Under];

    /// If even the smallest three-line alert cannot fit beside F9, borrow
    /// just enough of F9's top inset to fit it underneath. Keep F9's text
    /// size and upload unchanged, including on the off-present worker path.
    fn corner_y(width: u32, height: u32, _w: u32, h: u32, inset: u32, reserve_alert: bool) -> u32 {
        if !reserve_alert {
            return inset;
        }
        let small = Look::corner(0.5);
        let pad = small.px(CORNER_INSET);
        let alert_w = small.px(2 * small.margin + u32::from(super::advisor::ALERT_COLUMNS) * super::CELL_W);
        if inset + _w + alert_w + 2 * pad <= width {
            return inset;
        }
        let alert_h = small.px(2 * small.margin + 3 * small.row);
        inset.min(height.saturating_sub(h + alert_h + pad))
    }

    /// The advisor's look: the top's own size (100% of the desktop's text
    /// scale), else smaller down to the glyph floor, at the first of
    /// [`SPOTS`] it fits at some size. `None` if it fits nowhere.
    fn fit_alert(panel: &Panel, output: Output, room: Room, dpi: u32, client_height: u32) -> Option<Look> {
        let start = Look::corner(scale_for(dpi, client_height, output.height, 100));
        let (w, h) = size(panel, &start);
        for spot in SPOTS {
            let mut look = start;
            loop {
                let (pw, ph, pad) = (look.px(w), look.px(h), look.px(CORNER_INSET));
                if place_alert(output.width, output.height, room, spot, pw, ph, pad).is_some() {
                    return Some(look);
                }
                if look.scale <= 0.5 {
                    break;
                }
                look.scale = (look.scale - 1.0 / 16.0).max(0.5);
            }
        }
        None
    }

    /// Where the advisor's panel of `w` x `h` pixels goes in a `width` x
    /// `height` output at `spot`, `pad` from its edges; `None` if it does
    /// not fit there.
    fn place_alert(width: u32, height: u32, room: Room, spot: Spot, w: u32, h: u32, pad: u32) -> Option<(u32, u32)> {
        let mut y = if room.top_bottom > 0 { room.top_bottom + pad / 2 } else { pad };
        let mut left = pad;
        let right = width.checked_sub(pad)?;
        if room.corner_bottom > y {
            match spot {
                Spot::Beside => left = room.corner_right + pad,
                Spot::Under => y = room.corner_bottom + pad / 2,
            }
        }
        if left + w > right || y + h + pad / 2 > height {
            return None;
        }
        Some((((width - w) / 2).clamp(left, right - w), y))
    }

    /// The first of [`SPOTS`] where the advisor's panel fits, and its place.
    fn alert_at(width: u32, height: u32, room: Room, w: u32, h: u32, pad: u32) -> Option<(Spot, u32, u32)> {
        SPOTS.into_iter().find_map(|spot| place_alert(width, height, room, spot, w, h, pad).map(|(x, y)| (spot, x, y)))
    }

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
        output: Output,
        texel: Texel,
        inset: u32,
    ) -> Option<Prepared> {
        let pitch = (u64::from(picture.width) * texel.bytes() as u64)
            .next_multiple_of(u64::from(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT));
        let (buffer, data) = host.upload_buffer(crate::hostmem::Pool::Upload, pitch * u64::from(picture.height))?;
        let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
            Offset: 0,
            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                Format: output.format,
                Width: picture.width,
                Height: picture.height,
                Depth: 1,
                RowPitch: pitch as u32,
            },
        };
        // SAFETY: the new mapped buffer holds pitch bytes for each row.
        unsafe { encode_with_white(picture, texel, data, pitch as usize, output.pq_white) };
        Some(Prepared { buffer, footprint, inset })
    }

    pub(super) fn prepare_corner(panel: &Panel, output: Output) -> Option<Prepared> {
        let host = crate::host::host()?;
        let look = corner_look(panel, output)?;
        let picture = raster(panel, look);
        prepare(host, &picture, output, texel(output.format)?, look.px(CORNER_INSET))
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
        let shown = |place: Place| SLOTS[place as usize].shown.load(std::sync::atomic::Ordering::Acquire);
        // The settings menu has the advisor's `Limiter:` row itself: no
        // alert or bar over the game while it shows.
        let menu = shown(Place::Middle);
        let mut room = Room { reserve_alert: !menu && shown(Place::Alert), ..Room::default() };
        let mut buffers = Vec::new();
        // All visible panels share one snapshot, even during a live adjustment.
        let hdr_white = crate::hdr::hdr_active().then(crate::hdr::paper_white);
        // In `PLACES`' order: the advisor's panel after those it avoids.
        for place in PLACES {
            let visible = match place {
                Place::Middle => menu,
                Place::Alert => room.reserve_alert,
                _ => shown(place),
            };
            if !visible {
                continue;
            }
            let output = Output::new(place, width, height, format, hdr_white);
            let Some((buffer, [x, y, w, h])) = record_one(host, list, back, output, texel, place, room) else {
                continue;
            };
            match place {
                Place::Corner => (room.corner_right, room.corner_bottom) = (x + w, y + h),
                Place::Top => room.top_bottom = y + h,
                Place::Middle | Place::Alert => {}
            }
            buffers.push(buffer);
        }
        (!buffers.is_empty()).then_some(buffers)
    }

    /// [`record`] for the panel at `place`.
    fn record_one(
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        output: Output,
        texel: Texel,
        place: Place,
        room: Room,
    ) -> Option<(ID3D12Resource, [u32; 4])> {
        let Output { width, height, .. } = output;
        if place == Place::Corner && perf::off_present() {
            let ready = perf::drawn(output)?;
            return record_prepared(list, back, width, height, place, room, &ready);
        }
        let mut drawn = DRAWN[place as usize].lock().unwrap_or_else(|e| e.into_inner());
        let d = fit_panel(&mut drawn, place, output, room, |number| changed_panel(place, number))?;
        if d.panel.is_none() {
            // A panel that fits nowhere returns here until it, the output
            // or its room changes. A failed upload is tried again at the
            // next present.
            let look = d.look?;
            let picture = raster(&d.source, look);
            let inset = if place == Place::Middle { 0 } else { look.px(CORNER_INSET) };
            d.panel = Some(prepare(host, &picture, output, texel, inset)?);
        }
        record_prepared(list, back, width, height, place, room, d.panel.as_ref()?)
    }

    /// Cache the generation even when it cannot fit. Changing output or
    /// available space refits the retained source without cloning it again.
    fn fit_panel(
        drawn: &mut Option<Drawn>,
        place: Place,
        output: Output,
        room: Room,
        changed: impl FnOnce(u64) -> Option<(u64, Panel)>,
    ) -> Option<&mut Drawn> {
        let room = if place == Place::Alert { room } else { Room::default() };
        let number = drawn.as_ref().map_or(0, |d| d.number);
        if let Some((number, source)) = changed(number) {
            // Even an unrenderable replacement invalidates the old upload.
            *drawn = Some(Drawn { output, panel: None, number, source, room, look: None });
        } else if drawn.as_ref().is_some_and(|d| d.output == output && d.room == room) {
            return drawn.as_mut();
        }
        let d = drawn.as_mut()?;
        let look = match place {
            Place::Middle => menu_scale(&d.source, output.width, output.height).map(Look::menu),
            Place::Corner | Place::Top => corner_look(&d.source, output),
            Place::Alert => {
                let (dpi, client_height) = crate::host::shown_dpi().unwrap_or((96, output.height));
                fit_alert(&d.source, output, room, dpi, client_height)
            }
        };
        // Moving an unchanged picture does not require another upload.
        if d.output != output || d.look != look {
            d.panel = None;
        }
        d.output = output;
        d.room = room;
        d.look = look;
        Some(d)
    }

    /// Records the copy of `panel` at `place`; the buffer copied from, and
    /// where it went: x, y, width and height.
    fn record_prepared(
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        width: u32,
        height: u32,
        place: Place,
        room: Room,
        panel: &Prepared,
    ) -> Option<(ID3D12Resource, [u32; 4])> {
        let Prepared { buffer, footprint, inset } = panel;
        let inset = *inset;
        let f = footprint.Footprint;
        if f.Width + inset > width || f.Height + inset > height {
            return None;
        }
        let (x, y) = match place {
            Place::Middle => ((width - f.Width) / 2, (height - f.Height) / 2),
            Place::Corner => (inset, corner_y(width, height, f.Width, f.Height, inset, room.reserve_alert)),
            Place::Top => ((width - f.Width) / 2, inset),
            Place::Alert => alert_at(width, height, room, f.Width, f.Height, inset).map(|(_, x, y)| (x, y))?,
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
        Some((buffer.clone(), [x, y, f.Width, f.Height]))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use super::super::{Band, Row, Span, Tone, ask_panel_scale, panel_scale};

        #[test]
        fn only_f9_uploads_are_invalidated_by_a_panel_scale_change() {
            let output = |place| Output::new(place, 1920, 1080, DXGI_FORMAT_R8G8B8A8_UNORM, None);
            let original = PLACES.map(output);
            assert_eq!(panel_scale(), 100);
            for (asked, kept) in [(50, 75), (75, 75), (125, 125), (200, 200), (900, 200), (100, 100)] {
                ask_panel_scale(asked);
                let [menu, corner, banner, alert] = PLACES.map(output);
                assert_eq!(corner.panel_percent, Some(kept));
                assert_eq!(corner == original[1], kept == 100);
                assert_eq!(menu, original[0]);
                assert_eq!(banner, original[2]);
                assert_eq!(alert, original[3]);
            }
        }

        #[test]
        fn sdr_ten_bit_overlay_uses_display_values_without_a_pq_snapshot() {
            let picture = Picture { width: 1, height: 1, pixels: vec![[255, 128, 0]] };
            let mut word = 0u32;
            // SAFETY: one writable R10G10B10A2 texel.
            unsafe { encode_with_white(&picture, Texel::Rgb10a2, std::ptr::from_mut(&mut word).cast(), 4, None) };
            assert_eq!(word, 1023 | (513 << 10) | (3 << 30));
        }

        #[test]
        fn paper_white_rekeys_all_hdr10_panels_only() {
            for place in PLACES {
                let output = |format, white| Output::new(place, 1920, 1080, format, white);
                let hdr = |white| output(DXGI_FORMAT_R10G10B10A2_UNORM, white);
                let old = hdr(Some(150.0));
                let new = hdr(Some(203.0));
                assert_ne!(old, new);
                assert_eq!(old.pq_white, Some(150.0f32.to_bits()));
                assert_eq!(new.pq_white, Some(203.0f32.to_bits()));
                assert_eq!(hdr(None).pq_white, None);
                for format in [DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT] {
                    assert_eq!(output(format, Some(203.0)).pq_white, None);
                }
            }
        }

        #[test]
        fn delayed_corner_upload_uses_the_captured_white() {
            let picture = Picture { width: 1, height: 1, pixels: vec![[255; 3]] };
            let snapshot = |white| Output::new(Place::Corner, 1920, 1080, DXGI_FORMAT_R10G10B10A2_UNORM, white);
            let old = snapshot(Some(150.0));
            // The panel-scale test can change the global scale concurrently.
            let new = Output { panel_percent: old.panel_percent, ..snapshot(Some(203.0)) };
            assert!(old.only_white_changed(new));
            assert!(!old.only_white_changed(snapshot(None)));
            assert!(!old.only_white_changed(Output { width: 1280, ..new }));
            assert!(!old.only_white_changed(Output { panel_percent: None, ..new }));
            let pixel = |output: Output| {
                let mut word = 0u32;
                // SAFETY: the single pixel occupies the entire four-byte destination.
                unsafe { encode_with_white(&picture, Texel::Rgb10a2, std::ptr::from_mut(&mut word).cast(), 4, output.pq_white) };
                word
            };
            assert_eq!(pixel(new), crate::hdr::pq_word([255; 3], 203.0));
            assert_eq!(pixel(old), crate::hdr::pq_word([255; 3], 150.0));
            assert_eq!(pixel(snapshot(None)), u32::MAX);
        }

        struct Laid {
            look: Look,
            spot: Spot,
            rect: [u32; 4],
            f9: Option<[u32; 4]>,
            top: Option<[u32; 4]>,
        }

        fn lay_out_alert(
            alert: &Panel,
            (width, height, dpi): (u32, u32, u32),
            f9: Option<(&Panel, u32)>,
            top: Option<&Panel>,
        ) -> Laid {
            let format = DXGI_FORMAT_R8G8B8A8_UNORM;
            let mut room = Room::default();
            let f9 = f9.map(|(panel, percent)| {
                let output = Output { width, height, format, panel_percent: Some(percent), pq_white: None };
                let look = fit_corner(panel, output, dpi, height).expect("F9 fits");
                let (w, h) = size(panel, &look);
                let inset = look.px(CORNER_INSET);
                let y = corner_y(width, height, look.px(w), look.px(h), inset, true);
                let rect = [inset, y, look.px(w), look.px(h)];
                (room.corner_right, room.corner_bottom) = (rect[0] + rect[2], rect[1] + rect[3]);
                rect
            });
            let top = top.map(|panel| {
                let output = Output { width, height, format, panel_percent: None, pq_white: None };
                let look = fit_corner(panel, output, dpi, height).expect("the top fits");
                let (w, h) = size(panel, &look);
                let rect = [(width - look.px(w)) / 2, look.px(CORNER_INSET), look.px(w), look.px(h)];
                room.top_bottom = rect[1] + rect[3];
                rect
            });
            let output = Output { width, height, format, panel_percent: None, pq_white: None };
            let look = fit_alert(alert, output, room, dpi, height)
                .unwrap_or_else(|| panic!("the alert fits {width}x{height} {dpi} DPI {room:?}"));
            let (w, h) = size(alert, &look);
            let (w, h, pad) = (look.px(w), look.px(h), look.px(CORNER_INSET));
            let (spot, x, y) = alert_at(width, height, room, w, h, pad).expect("the fitted look has a place");
            Laid { look, spot, rect: [x, y, w, h], f9, top }
        }

        #[test]
        fn the_advisor_panel_shrinks_to_fit_and_never_covers_f9_or_the_top() {
            use super::super::advisor::{Cause, alert_panel};
            let alert = alert_panel(Cause::Shaders { left: 999_999 });
            let row = Row { spans: vec![Span { column: 0, text: "x".repeat(30), tone: Tone::Text }], band: Band::Plain };
            let simple = Panel { columns: 30, rows: vec![row.clone(); 4] };
            let medium = Panel { columns: 30, rows: vec![row.clone(); 12] };
            let full = Panel { columns: 30, rows: vec![row; 40] };
            let progress = Panel { columns: 40, rows: vec![Row { band: Band::Plain, spans: Vec::new() }; 3] };
            let apart = |a: [u32; 4], b: [u32; 4]| {
                a[0] + a[2] <= b[0] || b[0] + b[2] <= a[0] || a[1] + a[3] <= b[1] || b[1] + b[3] <= a[1]
            };
            for (width, height) in [(1280, 720), (1920, 1080), (2560, 1440), (3840, 2160)] {
                for dpi in [96, 168, 192] {
                    for f9 in [None, Some(&simple), Some(&medium), Some(&full)] {
                        for percent in 100..=200 {
                            for top in [None, Some(&progress)] {
                                let at = (width, height, dpi);
                                let laid = lay_out_alert(&alert, at, f9.map(|p| (p, percent)), top);
                                let Laid { look, spot, rect, .. } = laid;
                                let case = format!("{width}x{height} {dpi} DPI F9 {percent}% {spot:?} {look:?} {rect:?}");
                                assert!(look.scale >= 0.5, "{case}");
                                assert!(rect[0] + rect[2] <= width && rect[1] + rect[3] <= height, "{case}");
                                // The startup progress bar is never covered.
                                assert!(laid.top.is_none_or(|t| apart(rect, t)), "{case} covers the top");
                                assert!(laid.f9.is_none_or(|f| apart(rect, f)), "{case} covers F9");
                            }
                        }
                    }
                }
            }
            // 1080p at 96 DPI alone: the top's own size, in the middle.
            let laid = lay_out_alert(&alert, (1920, 1080, 96), None, None);
            assert_eq!((laid.look.scale, laid.spot), (scale_for(96, 1080, 1080, 100), Spot::Beside));
            assert_eq!(laid.rect[0], (1920 - laid.rect[2]) / 2);
            // At 720p with a wide F9 panel the middle would cover F9: moved right beside F9.
            let wide_row = Row { spans: vec![Span { column: 0, text: "x".repeat(44), tone: Tone::Text }], band: Band::Plain };
            let wide = Panel { columns: 44, rows: vec![wide_row; 12] };
            let laid = lay_out_alert(&alert, (1280, 720, 96), Some((&wide, 200)), None);
            let f9 = laid.f9.unwrap();
            assert_eq!((laid.look.scale, laid.spot), (scale_for(96, 720, 720, 100), Spot::Beside));
            assert!(laid.rect[0] > (1280 - laid.rect[2]) / 2 && laid.rect[0] >= f9[0] + f9[2]);
            // At 200% desktop DPI and a 200% wide F9 it gets smaller beside it.
            let laid = lay_out_alert(&alert, (1920, 1080, 192), Some((&wide, 200)), None);
            assert!(laid.look.scale < scale_for(192, 1080, 1080, 100), "{:?}", laid.look);
            assert_eq!(laid.spot, Spot::Beside);
        }

        #[test]
        fn failed_geometry_keeps_the_generation_until_it_can_fit() {
            use super::super::advisor::{Cause, alert_panel};
            let tiny = Output { width: 320, height: 200, format: DXGI_FORMAT_R8G8B8A8_UNORM, panel_percent: None, pq_white: None };
            let normal = Output { width: 1280, height: 720, ..tiny };
            let mut drawn = None;
            let mut snapshots = 0;
            let mut fit = |generation, output, room| {
                let d = fit_panel(&mut drawn, Place::Alert, output, room, |seen| {
                    (seen != generation).then(|| {
                        snapshots += 1;
                        (generation, alert_panel(Cause::Shaders { left: 20 }))
                    })
                });
                d.unwrap().look
            };
            for _ in 0..100 {
                assert_eq!(fit(1, tiny, Room::default()), None);
            }
            assert!(fit(1, normal, Room::default()).is_some());
            let blocked = Room { corner_right: 1200, corner_bottom: 720, ..Room::default() };
            assert_eq!(fit(1, normal, blocked), None);
            assert!(fit(1, normal, Room::default()).is_some());
            assert!(fit(2, normal, Room::default()).is_some());
            assert_eq!(snapshots, 2);
        }

        #[test]
        fn the_advisor_panel_goes_under_f9_only_when_it_fits_nowhere_beside() {
            let alert = Panel { columns: 84, rows: vec![Row { band: Band::Plain, spans: Vec::new() }; 3] };
            let room = Room { corner_right: 900, corner_bottom: 300, ..Room::default() };
            let output = Output { width: 1280, height: 720, format: DXGI_FORMAT_R8G8B8A8_UNORM, panel_percent: None, pq_white: None };
            let look = fit_alert(&alert, output, room, 96, 720).unwrap();
            // Under F9 it keeps the top's own size.
            assert_eq!(look.scale, scale_for(96, 720, 720, 100));
            let (w, h) = size(&alert, &look);
            let (w, h, pad) = (look.px(w), look.px(h), look.px(CORNER_INSET));
            assert_eq!(place_alert(1280, 720, room, Spot::Beside, w, h, pad), None);
            let (spot, _, y) = alert_at(1280, 720, room, w, h, pad).unwrap();
            assert_eq!(spot, Spot::Under);
            assert!(y >= room.corner_bottom);
            // When neither direction fits, never paint over another panel.
            let room = Room { corner_bottom: 700, ..room };
            assert_eq!(fit_alert(&alert, output, room, 96, 720), None);
            // The same F9 upload leaves enough space by moving up 21 px.
            assert_eq!(corner_y(1280, 720, 864, 648, 36, false), 36);
            assert_eq!(corner_y(1280, 720, 864, 648, 36, true), 15);
            // Too small an output fits it nowhere.
            let tiny = Output { width: 320, height: 200, ..output };
            assert_eq!(fit_alert(&alert, tiny, Room::default(), 96, 200), None);
        }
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
            Place::Corner | Place::Top | Place::Alert => {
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
            Place::Top | Place::Alert => ((width - pic.width) / 2, inset),
        };
        let mut rgba = Vec::with_capacity(pic.pixels.len() * 4);
        for [r, g, b] in pic.pixels {
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
        let place_name = match place {
            Place::Middle => "middle",
            Place::Corner => "corner",
            Place::Top => "top",
            Place::Alert => "alert",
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
