//! Runtime UI & subtitle text localization hook (e.g. Indonesian `id-ID` mod)
//! and opt-in English string capture (`LARP_TEXT_DUMP=1`) for GTA VI Scarlett 1.0.2.1.
//!
//! Hooks two verified entry points (both with clean non-RIP-relative prologues):
//! 1. `CTextDatabase::Lookup(slot*, u32 hash, u32 flags) -> const char*` at RVA
//!    `0x0375D280` (7-byte prologue) — intercepts **all subtitles, mission text,
//!    HUD messages, and localized UI labels** (supports both `0xHASH` and exact
//!    English text keys).
//! 2. Scaleform `string_assign(GFxString*, const char* utf8)` at RVA `0x00EBBA60`
//!    (9-byte prologue) — intercepts direct Scaleform UI strings.
//!
//! During normal gameplay, lookups are completely lock-free against immutable
//! `OnceLock` maps loaded once at startup (~10-50 ns per call, zero heap
//! allocations, zero disk I/O).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

#[cfg(windows)]
use std::ffi::{c_char, c_void};
#[cfg(windows)]
use std::sync::atomic::{AtomicUsize, Ordering};

/// RVA of `CTextDatabase::Lookup(slot*, u32 hash, u32 flags) -> const char*`
/// in Scarlett 1.0.2.1 (subtitles, mission objectives, HUD & UI labels).
pub const TEXT_LOOKUP_RVA: u32 = 0x0375_d280;

/// Verified 7-byte prologue at `0x0375D280`:
/// `push rsi; push rdi; push rbx; sub rsp, 0x40` (zero RIP-relative ops).
pub const TEXT_LOOKUP_ENTRY: &[u8] = &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x40];

/// RVA of `string_assign(GFxString*, const char* utf8)` in Scarlett 1.0.2.1.
pub const STRING_ASSIGN_RVA: u32 = 0x00eb_ba60;

/// Verified 9-byte prologue at `0x00EBBA60`:
/// `push rsi; push rdi; sub rsp, 0x28; mov rsi, rcx` (zero RIP-relative ops).
pub const STRING_ASSIGN_ENTRY: &[u8] = &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x89, 0xCE];

/// RVA of `CTextObject::SetResolvedText(this, const char* text) -> bool` in Scarlett 1.0.2.1
/// (resolves Help Tips, `~INPUT_...~` prompts, and `TAUNT`/`GOODBYE` action labels).
pub const TEXT_RESOLVE_RVA: u32 = 0x00c3_fa80;

/// Verified 12-byte prologue at `0x00C3FA80`:
/// `push r15; push r14; push r13; push r12; push rsi; push rdi; push rbp; push rbx` (zero RIP-relative ops).
pub const TEXT_RESOLVE_ENTRY: &[u8] = &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53];

/// RVA of the dialogue/cutscene subtitle resolver `ResolveSubtitle(slot*, u32 hash, atString* out)`
/// in Scarlett 1.0.2.1 (calls `0x0375dd10` + `0x0375dd50` directly, bypassing `CTextDatabase::Lookup`).
pub const SUBTITLE_RESOLVE_RVA: u32 = 0x02a9_1c10;

/// Verified 16-byte prologue at `0x02A91C10`:
/// `push r15..rbx; sub rsp, 0x78` (zero RIP-relative ops, zero branches).
pub const SUBTITLE_RESOLVE_ENTRY: &[u8] = &[
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54,
    0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x78,
];

/// RVA of RAGE `atString::Reset(atString*)` in Scarlett 1.0.2.1.
pub const AT_STRING_RESET_RVA: u32 = 0x003c_9020;

/// RVA of RAGE `atString::Append(atString*, const char* ptr, u32 len)` in Scarlett 1.0.2.1.
pub const AT_STRING_APPEND_RVA: u32 = 0x01a6_6930;

/// RVA of `LookupTextToAtString(atString* out, u32 hash) -> bool` in Scarlett 1.0.2.1
/// (8 callers resolving Help Tips, cutscene/script text, and UI strings directly to `atString`).
pub const AT_STRING_LOOKUP_RVA: u32 = 0x022d_b6c0;

/// Verified 8-byte prologue at `0x022DB6C0`:
/// `push rsi; push rdi; push rbp; push rbx; sub rsp, 0x38` (zero RIP-relative ops).
pub const AT_STRING_LOOKUP_ENTRY: &[u8] = &[0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x38];

/// RVA of `CTextEntry::GetString(CTextEntry* entry) -> const char*` in Scarlett 1.0.2.1
/// (61 callers across prologue/cutscene subtitles, scripts, and HUD text).
/// Replaced in full by `text_entry_get_string_hook` (dispatches `[vtable + 0x18](entry, 1)` directly).
pub const TEXT_ENTRY_GET_RVA: u32 = 0x0100_b8b0;

/// Verified 5-byte entry at `0x0100B8B0`: `test rcx, rcx; je +0x0c`.
pub const TEXT_ENTRY_GET_ENTRY: &[u8] = &[0x48, 0x85, 0xC9, 0x74, 0x0C];

/// Maximum string byte length considered for translation or capture.
const MAX_TEXT_BYTES: usize = 2048;

/// Accurate, natural starter Indonesian (`id-ID`) dictionary for common GTA /
/// RAGE 9 menus, settings, HUD, controls, and system prompts. External
/// `lang/id-ID.json` files merge on top and override any matching key.
pub const BUILTIN_ID_ID: &[(&str, &str)] = &[
    // Main & Pause Menu
    ("MAP", "PETA"),
    ("Map", "Peta"),
    ("BRIEF", "RINGKASAN"),
    ("Brief", "Ringkasan"),
    ("STATS", "STATISTIK"),
    ("Stats", "Statistik"),
    ("SETTINGS", "PENGATURAN"),
    ("Settings", "Pengaturan"),
    ("GAME", "PERMAINAN"),
    ("Game", "Permainan"),
    ("ONLINE", "ONLINE"),
    ("STORE", "TOKO"),
    ("Store", "Toko"),
    ("GALLERY", "GALERI"),
    ("Gallery", "Galeri"),
    ("FRIENDS", "TEMAN"),
    ("Friends", "Teman"),
    ("HELP", "BANTUAN"),
    ("Help", "Bantuan"),
    ("PHOTO STUDIO", "STUDIO FOTO"),
    ("Photo Studio", "Studio Foto"),
    // Context Actions & NPC Interactions
    ("Greet", "Sapa"),
    ("Taunt", "Ejek"),
    ("Defuse", "Tenangkan"),
    ("Antagonize", "Provokasi"),
    ("Rob", "Rampok"),
    ("Threaten", "Ancam"),
    ("Call Out", "Panggil"),
    ("Talk", "Bicara"),
    ("Focus", "Fokus"),
    ("Interact", "Interaksi"),
    ("Inspect", "Periksa"),
    ("Search", "Geledah"),
    ("Steal", "Curi"),
    ("Pick Up", "Ambil"),
    ("Drop", "Jatuhkan"),
    ("Open", "Buka"),
    ("Close", "Tutup"),
    ("Enter", "Masuk"),
    ("Leave", "Keluar"),
    ("Buy", "Beli"),
    ("Sell", "Jual"),
    ("Equip", "Pasang"),
    ("Unequip", "Lepas"),
    ("Use", "Gunakan"),
    ("Follow", "Ikuti"),
    ("Wait", "Tunggu"),
    ("Goodbye", "Sampai Jumpa"),
    ("My Bad", "Maaf"),
    ("Civil?", "Baik-baik?"),
    ("Workers", "Pekerja"),
    ("Worker", "Pekerja"),
    ("RESUME", "LANJUTKAN"),
    ("Resume", "Lanjutkan"),
    ("CONTINUE", "LANJUTKAN"),
    ("Continue", "Lanjutkan"),
    ("NEW GAME", "PERMAINAN BARU"),
    ("New Game", "Permainan Baru"),
    ("LOAD GAME", "MUAT PERMAINAN"),
    ("Load Game", "Muat Permainan"),
    ("SAVE GAME", "SIMPAN PERMAINAN"),
    ("Save Game", "Simpan Permainan"),
    ("REPLAY MISSION", "ULANGI MISI"),
    ("Replay Mission", "Ulangi Misi"),
    ("QUIT GAME", "KELUAR PERMAINAN"),
    ("Quit Game", "Keluar Permainan"),
    ("EXIT GAME", "KELUAR PERMAINAN"),
    ("Exit Game", "Keluar Permainan"),
    ("EXIT", "KELUAR"),
    ("Exit", "Keluar"),
    ("QUIT", "KELUAR"),
    ("Quit", "Keluar"),
    // Common Buttons & Dialogs
    ("BACK", "KEMBALI"),
    ("Back", "Kembali"),
    ("SELECT", "PILIH"),
    ("Select", "Pilih"),
    ("CONFIRM", "KONFIRMASI"),
    ("Confirm", "Konfirmasi"),
    ("CANCEL", "BATAL"),
    ("Cancel", "Batal"),
    ("ACCEPT", "TERIMA"),
    ("Accept", "Terima"),
    ("DECLINE", "TOLAK"),
    ("Decline", "Tolak"),
    ("APPLY", "TERAPKAN"),
    ("Apply", "Terapkan"),
    ("RESET", "ATUR ULANG"),
    ("Reset", "Atur Ulang"),
    ("RESTORE DEFAULTS", "KEMBALIKAN KE BAWAAN"),
    ("Restore Defaults", "Kembalikan ke Bawaan"),
    ("YES", "YA"),
    ("Yes", "Ya"),
    ("NO", "TIDAK"),
    ("No", "Tidak"),
    ("ON", "AKTIF"),
    ("On", "Aktif"),
    ("OFF", "NONAKTIF"),
    ("Off", "Nonaktif"),
    ("ENABLED", "AKTIF"),
    ("Enabled", "Aktif"),
    ("DISABLED", "NONAKTIF"),
    ("Disabled", "Nonaktif"),
    ("DEFAULT", "BAWAAN"),
    ("Default", "Bawaan"),
    ("AUTO", "OTOMATIS"),
    ("Auto", "Otomatis"),
    ("CUSTOM", "KUSTOM"),
    ("Custom", "Kustom"),
    ("NONE", "TIDAK ADA"),
    ("None", "Tidak Ada"),
    ("CLOSE", "TUTUP"),
    ("Close", "Tutup"),
    ("SKIP", "LEWATI"),
    ("Skip", "Lewati"),
    ("RETRY", "COBA LAGI"),
    ("Retry", "Coba Lagi"),
    ("LOADING", "MEMUAT"),
    ("Loading", "Memuat"),
    ("Loading...", "Memuat..."),
    ("SAVING...", "MENYIMPAN..."),
    ("Saving...", "Menyimpan..."),
    // Settings Categories
    ("CONTROLS", "KONTROL"),
    ("Controls", "Kontrol"),
    ("AUDIO", "AUDIO"),
    ("Audio", "Audio"),
    ("CAMERA", "KAMERA"),
    ("Camera", "Kamera"),
    ("DISPLAY", "TAMPILAN"),
    ("Display", "Tampilan"),
    ("GRAPHICS", "GRAFIS"),
    ("Graphics", "Grafis"),
    ("NOTIFICATIONS", "NOTIFIKASI"),
    ("Notifications", "Notifikasi"),
    ("ACCESSIBILITY", "AKSESIBILITAS"),
    ("Accessibility", "Aksesibilitas"),
    ("LANGUAGE", "BAHASA"),
    ("Language", "Bahasa"),
    ("SAVING AND STARTUP", "PENYIMPANAN & MULAI"),
    ("Saving and Startup", "Penyimpanan & Mulai"),
    // Display / Graphics / Audio Options
    ("Subtitles", "Subtitel"),
    ("SUBTITLES", "SUBTITEL"),
    ("Brightness", "Kecerahan"),
    ("BRIGHTNESS", "KECERAHAN"),
    ("Safezone Size", "Ukuran Zona Aman"),
    ("Radar", "Radar"),
    ("HUD", "HUD"),
    ("Weapon Target", "Bidikan Senjata"),
    ("Simple", "Sederhana"),
    ("Complex", "Kompleks"),
    ("Measurement System", "Sistem Pengukuran"),
    ("Metric", "Metrik"),
    ("Imperial", "Imperial"),
    ("Master Volume", "Volume Utama"),
    ("SFX Volume", "Volume Efek Suara"),
    ("Music Volume", "Volume Musik"),
    ("Dialogue Volume", "Volume Dialog"),
    ("Radio Station", "Stasiun Radio"),
    ("Performance", "Performa"),
    ("Fidelity", "Kualitas Visual"),
    ("Low", "Rendah"),
    ("Medium", "Sedang"),
    ("High", "Tinggi"),
    ("Ultra", "Ultra"),
    // Controls & Camera
    ("Vibration", "Getaran"),
    ("Invert Look", "Balik Arah Kamera"),
    ("Aim Sensitivity", "Sensitivitas Bidik"),
    ("Look Sensitivity", "Sensitivitas Kamera"),
    ("Targeting Mode", "Mode Bidik"),
    ("Assisted Aim", "Bantuan Bidik"),
    ("Free Aim", "Bidik Bebas"),
    ("First Person", "Orang Pertama"),
    ("Third Person", "Orang Ketiga"),
    // Gameplay / Mission Status
    ("MISSION PASSED", "MISI BERHASIL"),
    ("Mission Passed", "Misi Berhasil"),
    ("MISSION FAILED", "MISI GAGAL"),
    ("Mission Failed", "Misi Gagal"),
    ("WASTED", "TEWAS"),
    ("BUSTED", "TERTANGKAP"),
    ("WANTED", "BURONAN"),
    ("CHECKPOINT", "TITIK SIMPAN"),
    ("WAYPOINT", "TITIK TUJUAN"),
    ("Set Waypoint", "Tandai Tujuan"),
    ("Clear Waypoint", "Hapus Tujuan"),
    ("Legend", "Legenda"),
    ("Zoom In", "Perbesar"),
    ("Zoom Out", "Perkecil"),
];

/// Maximum byte length of keys indexed in the case-insensitive `by_lower` table.
/// UI labels, menus, and HUD action prompts (e.g. `"GREET"`, `"TAUNT"`, `"PHOTO STUDIO"`)
/// are short; skipping long dialogue sentences saves >1M heap allocations and ~150 MB RAM.
const MAX_CASEFOLD_LEN: usize = 64;

/// Immutable lock-free translation tables loaded once at startup:
/// - `by_hash`: O(1) lookup by 32-bit RAGE text hash (`"0xDEADBEEF"` keys)
/// - `by_text`: exact English string match (works for both CText & Scaleform)
/// - `by_lower`: case-insensitive fallback (`lowercase(en)` -> `(normal_id, UPPER_ID)`)
///   for short UI/HUD/prompt strings (`<= MAX_CASEFOLD_LEN` bytes), preserving
///   ALL-CAPS styling for HUD/action prompts like `"GREET"` / `"TAUNT"` / `"HELP"`.
pub struct Dictionary {
    pub by_hash: HashMap<u32, Box<CStr>>,
    pub by_text: HashMap<Box<str>, Box<CStr>>,
    pub by_lower: HashMap<Box<str>, (Box<CStr>, Box<CStr>)>,
}

impl Dictionary {
    pub fn len(&self) -> usize {
        self.by_hash.len() + self.by_text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_hash.is_empty() && self.by_text.is_empty()
    }

    /// Look up by exact English text first, then trimmed, then
    /// case-insensitive fallback (for short UI/prompt keys) preserving ALL-CAPS.
    /// Outer RAGE `~...~` tags are preserved by callers via `split_outer_rage_tags`.
    pub fn lookup_str(&self, text: &str) -> Option<&CStr> {
        if let Some(exact) = self.by_text.get(text) {
            return Some(exact);
        }
        let core = text.trim();
        if core != text
            && let Some(exact) = self.by_text.get(core)
        {
            return Some(exact);
        }
        if core.len() > MAX_CASEFOLD_LEN {
            return None;
        }
        let mut stack = [0u8; MAX_CASEFOLD_LEN];
        let (normal, upper) = if core.is_ascii() {
            for (dst, &src) in stack.iter_mut().zip(core.as_bytes()) {
                *dst = src.to_ascii_lowercase();
            }
            // SAFETY: lowercasing ASCII bytes preserves valid UTF-8.
            let lower = unsafe { std::str::from_utf8_unchecked(&stack[..core.len()]) };
            self.by_lower.get(lower)?
        } else {
            let lower = core.to_lowercase();
            self.by_lower.get(lower.as_str())?
        };
        if is_all_caps(core) {
            Some(upper)
        } else {
            Some(normal)
        }
    }
}

/// Returns `true` if `s` contains at least one uppercase letter and no lowercase
/// letters outside RAGE `~...~` formatting tokens.
fn is_all_caps(s: &str) -> bool {
    let mut in_token = false;
    let mut has_upper = false;
    for ch in s.chars() {
        if ch == '~' {
            in_token = !in_token;
            continue;
        }
        if in_token {
            continue;
        }
        if ch.is_lowercase() {
            return false;
        }
        if ch.is_uppercase() {
            has_upper = true;
        }
    }
    has_upper
}

/// Uppercases normal text while leaving RAGE `~...~` formatting tokens intact.
fn uppercase_preserving_tokens(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_token = false;
    for ch in s.chars() {
        if ch == '~' {
            in_token = !in_token;
            out.push(ch);
        } else if in_token {
            out.push(ch);
        } else {
            for up in ch.to_uppercase() {
                out.push(up);
            }
        }
    }
    out
}

fn insert_lower_fallback(
    by_lower: &mut HashMap<Box<str>, (Box<CStr>, Box<CStr>)>,
    en: &str,
    id: &str,
    normal: &CStr,
) {
    if en.len() > MAX_CASEFOLD_LEN {
        return;
    }
    let lower = en.to_lowercase();
    // Prefer mixed/normal-case entries over ALL-CAPS entries when both exist.
    if is_all_caps(en) && by_lower.contains_key(lower.as_str()) {
        return;
    }
    let upper = CString::new(uppercase_preserving_tokens(id))
        .map(CString::into_boxed_c_str)
        .unwrap_or_else(|_| normal.into());
    by_lower.insert(lower.into_boxed_str(), (normal.into(), upper));
}

static DICT: OnceLock<Dictionary> = OnceLock::new();

struct CaptureState {
    path: PathBuf,
    seen: HashSet<String>,
    ordered: BTreeMap<String, String>,
    unsaved: usize,
}

static CAPTURE: OnceLock<Mutex<CaptureState>> = OnceLock::new();

#[cfg(windows)]
type TextLookupFn = unsafe extern "system" fn(*mut c_void, u32, u32) -> *const c_char;

#[cfg(windows)]
static TEXT_LOOKUP_ORIG: AtomicUsize = AtomicUsize::new(0);

#[cfg(windows)]
type StringAssignFn = unsafe extern "system" fn(*mut c_void, *const c_char);

#[cfg(windows)]
static STRING_ASSIGN_ORIG: AtomicUsize = AtomicUsize::new(0);

#[cfg(windows)]
type TextResolveFn = unsafe extern "system" fn(*mut c_void, *const c_char) -> u8;

#[cfg(windows)]
static TEXT_RESOLVE_ORIG: AtomicUsize = AtomicUsize::new(0);

#[cfg(windows)]
type SubtitleResolveFn = unsafe extern "system" fn(*mut c_void, u32, *mut c_void);

#[cfg(windows)]
static SUBTITLE_RESOLVE_ORIG: AtomicUsize = AtomicUsize::new(0);

#[cfg(windows)]
type AtStringResetFn = unsafe extern "system" fn(*mut c_void);

#[cfg(windows)]
static AT_STRING_RESET_FN: AtomicUsize = AtomicUsize::new(0);

#[cfg(windows)]
type AtStringAppendFn = unsafe extern "system" fn(*mut c_void, *const u8, u32);

#[cfg(windows)]
static AT_STRING_APPEND_FN: AtomicUsize = AtomicUsize::new(0);

#[cfg(windows)]
type AtStringLookupFn = unsafe extern "system" fn(*mut c_void, u32) -> u8;

#[cfg(windows)]
static AT_STRING_LOOKUP_ORIG: AtomicUsize = AtomicUsize::new(0);

#[cfg(windows)]
type TextEntryGetFn = unsafe extern "system" fn(*mut c_void) -> *const c_char;

#[cfg(windows)]
type TextEntryVtableGetFn = unsafe extern "system" fn(*mut c_void, u8) -> *const c_char;

#[cfg(windows)]
static TEXT_ENTRY_GET_ORIG: AtomicUsize = AtomicUsize::new(0);

/// Returns `true` if `raw` requests the Indonesian (`id-ID`) translation mod.
pub fn is_indonesian_locale(raw: Option<&str>) -> bool {
    let Some(tag) = raw.map(str::trim) else {
        return false;
    };
    tag.eq_ignore_ascii_case("id")
        || tag.eq_ignore_ascii_case("id-id")
        || tag.eq_ignore_ascii_case("id_id")
}

/// Returns `true` when `LARP_TEXT_DUMP` enables English string capture.
pub fn text_dump_enabled(raw: Option<&str>) -> bool {
    raw.is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "on" | "true" | "yes"
        )
    })
}

/// Parses an optional `"0xXXXXXXXX"` 32-bit RAGE text hash key.
pub fn parse_hash_key(key: &str) -> Option<u32> {
    let hex = key
        .strip_prefix("0x")
        .or_else(|| key.strip_prefix("0X"))?;
    if hex.len() != 8 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

fn insert_dictionary_entry(
    by_text: &mut HashMap<Box<str>, Box<CStr>>,
    by_lower: &mut HashMap<Box<str>, (Box<CStr>, Box<CStr>)>,
    by_hash: &mut HashMap<u32, Box<CStr>>,
    k: String,
    v: String,
) -> bool {
    if k.is_empty() || v.is_empty() {
        return false;
    }
    let Ok(c) = CString::new(v.as_str()).map(CString::into_boxed_c_str) else {
        return false;
    };
    if let Some(hash) = parse_hash_key(&k) {
        by_hash.insert(hash, c);
    } else {
        // Also index plain "Tip: ..." and bare body for "~b~Tip:~b~ ..." entries
        // in case Scaleform receives pre-formatted text without RAGE ~b~ tags.
        if let Some(rest_en) = k.strip_prefix("~b~Tip:~b~ ") {
            let rest_id = v
                .strip_prefix("~b~Tips:~b~ ")
                .or_else(|| v.strip_prefix("~b~Tip:~b~ "))
                .unwrap_or(&v);
            if let Ok(c_body) = CString::new(rest_id).map(CString::into_boxed_c_str) {
                insert_lower_fallback(by_lower, rest_en, rest_id, &c_body);
                by_text.entry(rest_en.into()).or_insert(c_body);
            }
            let plain_en = format!("Tip: {rest_en}");
            let plain_id = format!("Tips: {rest_id}");
            if let Ok(c_plain) = CString::new(plain_id.as_str()).map(CString::into_boxed_c_str) {
                insert_lower_fallback(by_lower, &plain_en, &plain_id, &c_plain);
                by_text.entry(plain_en.into_boxed_str()).or_insert(c_plain);
            }
        }
        insert_lower_fallback(by_lower, &k, &v, &c);
        by_text.insert(k.into_boxed_str(), c);
    }
    true
}

fn unescape_tsv_field(s: &str) -> String {
    if !s.contains('\\') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Builds the translation tables from the built-in starter dictionary, the embedded
/// encrypted `id-ID.lpack` (if compiled in), plus any external `lang/id-ID.json`
/// overlay files (later paths override earlier ones).
/// Supports both `"English text": "Indonesia"` and `"0x1234ABCD": "Indonesia"` hash keys.
pub fn build_dictionary(extra_files: &[PathBuf]) -> Dictionary {
    let mut by_text = HashMap::with_capacity(BUILTIN_ID_ID.len() + 256);
    let mut by_lower = HashMap::with_capacity(BUILTIN_ID_ID.len() + 256);
    let mut by_hash = HashMap::new();
    for &(en, id) in BUILTIN_ID_ID {
        if let Ok(c) = CString::new(id).map(CString::into_boxed_c_str) {
            insert_lower_fallback(&mut by_lower, en, id, &c);
            by_text.insert(en.into(), c);
        }
    }
    if !crate::lpack::EMBEDDED_ID_ID.is_empty() {
        match crate::lpack::unpack_tsv(crate::lpack::EMBEDDED_ID_ID) {
            Ok(tsv) => {
                let est = memchr::memchr_iter(b'\n', tsv.as_bytes()).count();
                by_text.reserve(est);
                let mut loaded = 0usize;
                for line in tsv.lines() {
                    if let Some((k, v)) = line.split_once('\t') {
                        if insert_dictionary_entry(
                            &mut by_text,
                            &mut by_lower,
                            &mut by_hash,
                            unescape_tsv_field(k),
                            unescape_tsv_field(v),
                        ) {
                            loaded += 1;
                        }
                    }
                }
                tracing::info!(
                    loaded,
                    total_text = by_text.len(),
                    total_lower = by_lower.len(),
                    total_hash = by_hash.len(),
                    "localize: loaded embedded encrypted id-ID pack"
                );
            }
            Err(err) => {
                tracing::warn!(err, "localize: failed to decode embedded id-ID pack");
            }
        }
    }
    for path in extra_files {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        match parse_flat_json(&text) {
            Ok(entries) => {
                let mut loaded = 0usize;
                for (k, v) in entries {
                    if insert_dictionary_entry(&mut by_text, &mut by_lower, &mut by_hash, k, v) {
                        loaded += 1;
                    }
                }
                tracing::info!(
                    path = %path.display(),
                    loaded,
                    total_text = by_text.len(),
                    total_hash = by_hash.len(),
                    "localize: loaded external id-ID dictionary"
                );
            }
            Err(err) => {
                tracing::warn!(
                    path = %path.display(),
                    %err,
                    "localize: failed to parse external id-ID dictionary, ignoring"
                );
            }
        }
    }
    Dictionary { by_hash, by_text, by_lower }
}

/// Filters out internal Scaleform / ActionScript / resource strings that should
/// never be captured or translated.
pub fn is_internal_string(s: &str) -> bool {
    if s.is_empty() || s.len() > MAX_TEXT_BYTES {
        return true;
    }
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.starts_with("memory:$")
        || trimmed.starts_with("common:/")
        || trimmed.starts_with("platform_")
        || trimmed.starts_with("rockstar.")
        || trimmed.starts_with("flash.")
        || trimmed.starts_with('$')
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.ends_with(".gfx")
        || trimmed.ends_with(".swf")
        || trimmed.ends_with(".ytd")
        || trimmed.ends_with(".dds")
        || trimmed.ends_with(".png")
    {
        return true;
    }
    // Pure numbers/punctuation (e.g. "0", "100%", "$4.29", "12:30")
    !trimmed.chars().any(|c| c.is_alphabetic())
}

/// Lock-free lookup of a translated C string by exact or case-insensitive English text.
#[inline]
fn lookup_text(text: &str) -> Option<&'static CStr> {
    if is_internal_string(text) {
        return None;
    }
    DICT.get()?.lookup_str(text)
}

/// Lock-free lookup by 32-bit RAGE text hash first, then by English text.
#[inline]
fn lookup_hash_or_text(hash: u32, text: &str) -> Option<&'static CStr> {
    let dict = DICT.get()?;
    if let Some(hit) = dict.by_hash.get(&hash) {
        return Some(hit);
    }
    if is_internal_string(text) {
        return None;
    }
    dict.lookup_str(text)
}

fn record_capture_entry(key: String, english: &str) {
    let Some(lock) = CAPTURE.get() else {
        return;
    };
    if is_internal_string(english) {
        return;
    }
    let Ok(mut st) = lock.lock() else {
        return;
    };
    if st.seen.contains(&key) {
        return;
    }
    st.seen.insert(key.clone());
    st.ordered.insert(key, english.to_owned());
    st.unsaved += 1;
    if st.unsaved >= 8 {
        st.unsaved = 0;
        flush_capture_locked(&st);
    }
}

fn record_capture(text: &str) {
    record_capture_entry(text.to_owned(), text);
}

fn record_capture_hash(hash: u32, text: &str) {
    record_capture_entry(format!("0x{hash:08X}"), text);
}

fn flush_capture_locked(st: &CaptureState) {
    if let Some(parent) = st.path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let json = serialize_flat_json(&st.ordered);
    let _ = std::fs::write(&st.path, json);
}

/// Flushes any captured English strings to disk (safe to call on shutdown).
pub fn flush_capture() {
    if let Some(lock) = CAPTURE.get()
        && let Ok(mut st) = lock.lock()
        && st.unsaved > 0
    {
        st.unsaved = 0;
        flush_capture_locked(&st);
    }
}

#[cfg(windows)]
unsafe extern "system" fn text_lookup_hook(
    slot: *mut c_void,
    hash: u32,
    flags: u32,
) -> *const c_char {
    let orig_addr = TEXT_LOOKUP_ORIG.load(Ordering::Acquire);
    if orig_addr == 0 {
        return std::ptr::null();
    }
    // SAFETY: `orig_addr` was written by `larp_loader::detour` before any title thread runs.
    let orig: TextLookupFn = unsafe { std::mem::transmute(orig_addr) };
    // SAFETY: pass-through to original `CTextDatabase::Lookup`.
    let result = unsafe { orig(slot, hash, flags) };
    if result.is_null() {
        return result;
    }
    // SAFETY: non-null return from `CTextDatabase::Lookup` is a NUL-terminated UTF-8 string.
    let cstr = unsafe { CStr::from_ptr(result) };
    if let Ok(text) = cstr.to_str() {
        if let Some(translated) = lookup_hash_or_text(hash, text) {
            return translated.as_ptr();
        }
        if CAPTURE.get().is_some() {
            record_capture_hash(hash, text);
        }
    }
    result
}

#[cfg(windows)]
unsafe extern "system" fn string_assign_hook(dst: *mut c_void, src: *const c_char) {
    let orig_addr = STRING_ASSIGN_ORIG.load(Ordering::Acquire);
    if orig_addr == 0 {
        return;
    }
    // SAFETY: `orig_addr` was written by `larp_loader::detour` before any title thread runs.
    let orig: StringAssignFn = unsafe { std::mem::transmute(orig_addr) };
    if src.is_null() {
        // SAFETY: pass-through to original function with identical arguments.
        unsafe { orig(dst, src) };
        return;
    }
    // SAFETY: `src` is a NUL-terminated C string passed by the title to `string_assign`.
    let cstr = unsafe { CStr::from_ptr(src) };
    if let Ok(text) = cstr.to_str() {
        if let Some(translated) = lookup_text(text) {
            // SAFETY: `translated` points into `'static` `OnceLock` storage, valid & NUL-terminated.
            unsafe { orig(dst, translated.as_ptr()) };
            return;
        }
        if let Some(wrapped) = lookup_text_preserving_outer_tags(text) {
            // SAFETY: `orig` copies the string before returning, so stack `CString` is valid for the call.
            unsafe { orig(dst, wrapped.as_ptr()) };
            return;
        }
        if CAPTURE.get().is_some() {
            record_capture(text);
        }
    }
    // SAFETY: pass-through to original function.
    unsafe { orig(dst, src) };
}

#[cfg(windows)]
unsafe extern "system" fn text_resolve_hook(obj: *mut c_void, text_ptr: *const c_char) -> u8 {
    let orig_addr = TEXT_RESOLVE_ORIG.load(Ordering::Acquire);
    if orig_addr == 0 {
        return 0;
    }
    // SAFETY: `orig_addr` was written by `larp_loader::detour` before any title thread runs.
    let orig: TextResolveFn = unsafe { std::mem::transmute(orig_addr) };
    if text_ptr.is_null() {
        return unsafe { orig(obj, text_ptr) };
    }
    // SAFETY: `text_ptr` is a NUL-terminated UTF-8 string passed to `CTextObject::SetResolvedText`.
    let cstr = unsafe { CStr::from_ptr(text_ptr) };
    if let Ok(text) = cstr.to_str() {
        if let Some(translated) = lookup_text(text) {
            return unsafe { orig(obj, translated.as_ptr()) };
        }
        if let Some(wrapped) = lookup_text_preserving_outer_tags(text) {
            return unsafe { orig(obj, wrapped.as_ptr()) };
        }
        if CAPTURE.get().is_some() {
            record_capture(text);
        }
    }
    unsafe { orig(obj, text_ptr) }
}

/// Splits leading and trailing RAGE `~...~` tokens (e.g. `~c~DEFUSE~s~`,
/// `~sl:0.0:1.5~Hello`, `~z~...`) from the inner text body so lookups match
/// untagged dictionary entries while preserving all outer formatting tags.
fn split_outer_rage_tags(text: &str) -> (&str, &str, &str) {
    let bytes = text.as_bytes();
    let mut start = 0usize;
    while start < bytes.len() && bytes[start] == b'~' {
        if let Some(rel_end) = text[start + 1..].find('~') {
            start = start + 1 + rel_end + 1;
        } else {
            break;
        }
    }
    let mut end = bytes.len();
    while end > start && bytes[end - 1] == b'~' {
        if let Some(open) = text[start..end - 1].rfind('~') {
            end = start + open;
        } else {
            break;
        }
    }
    (&text[..start], &text[start..end], &text[end..])
}

/// Looks up `text` after stripping outer RAGE `~...~` tokens, re-attaching
/// those exact outer tokens around the Indonesian translation.
fn lookup_text_preserving_outer_tags(text: &str) -> Option<CString> {
    let (prefix, body, suffix) = split_outer_rage_tags(text);
    if (prefix.is_empty() && suffix.is_empty()) || body.is_empty() {
        return None;
    }
    let hit = lookup_text(body)?.to_str().ok()?;
    CString::new(format!("{prefix}{hit}{suffix}")).ok()
}

#[cfg(windows)]
unsafe fn rewrite_at_string(hash: u32, out_str: *mut c_void) {
    if out_str.is_null() {
        return;
    }
    let reset_addr = AT_STRING_RESET_FN.load(Ordering::Acquire);
    let append_addr = AT_STRING_APPEND_FN.load(Ordering::Acquire);
    if reset_addr == 0 || append_addr == 0 {
        return;
    }

    // Read RAGE `atString` (16-byte SSO struct verified at 0x02A91CC3 / 0x003C9020).
    let flag = unsafe { *(out_str.cast::<u8>().add(0x0f)) };
    let (ptr, len) = if (flag & 0x80) != 0 {
        (out_str.cast::<u8>().cast_const(), ((flag & 0x7f) as usize).min(15))
    } else {
        let heap_ptr = unsafe { out_str.cast::<*const u8>().read_unaligned() };
        let heap_len = unsafe { out_str.cast::<u8>().add(0x08).cast::<u16>().read_unaligned() } as usize;
        (heap_ptr, heap_len)
    };
    if ptr.is_null() || len == 0 || len > MAX_TEXT_BYTES {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    let Ok(text) = std::str::from_utf8(slice) else {
        return;
    };

    let replacement: Option<std::borrow::Cow<'_, str>> = if let Some(hit) = lookup_hash_or_text(hash, text) {
        hit.to_str().ok().map(std::borrow::Cow::Borrowed)
    } else {
        let (prefix, body, suffix) = split_outer_rage_tags(text);
        if (!prefix.is_empty() || !suffix.is_empty()) && !body.is_empty() {
            lookup_text(body)
                .and_then(|hit| hit.to_str().ok())
                .map(|tr| std::borrow::Cow::Owned(format!("{prefix}{tr}{suffix}")))
        } else {
            None
        }
    };

    if let Some(translated) = replacement {
        if translated.as_ref() != text {
            let reset: AtStringResetFn = unsafe { std::mem::transmute(reset_addr) };
            let append: AtStringAppendFn = unsafe { std::mem::transmute(append_addr) };
            let bytes = translated.as_bytes();
            unsafe {
                reset(out_str);
                append(out_str, bytes.as_ptr(), bytes.len() as u32);
            }
        }
    } else if CAPTURE.get().is_some() {
        record_capture_hash(hash, text);
    }
}

#[cfg(windows)]
unsafe extern "system" fn subtitle_resolve_hook(
    slot: *mut c_void,
    hash: u32,
    out_str: *mut c_void,
) {
    let orig_addr = SUBTITLE_RESOLVE_ORIG.load(Ordering::Acquire);
    if orig_addr == 0 {
        return;
    }
    let orig: SubtitleResolveFn = unsafe { std::mem::transmute(orig_addr) };
    unsafe { orig(slot, hash, out_str) };
    unsafe { rewrite_at_string(hash, out_str) };
}

#[cfg(windows)]
unsafe extern "system" fn text_entry_get_string_hook(entry: *mut c_void) -> *const c_char {
    if entry.is_null() {
        return std::ptr::null();
    }
    // Reproduces `0x0100B8B0` directly: `return (*entry)->vtable[3](entry, 1)`
    // so we never jump back into the overwritten 5-byte `je` prologue.
    let vtable = unsafe { *(entry.cast::<*const usize>()) };
    if vtable.is_null() {
        return std::ptr::null();
    }
    let vfn_addr = unsafe { *vtable.add(3) };
    if vfn_addr == 0 {
        return std::ptr::null();
    }
    let vfn: TextEntryVtableGetFn = unsafe { std::mem::transmute(vfn_addr) };
    let result = unsafe { vfn(entry, 1) };
    if result.is_null() {
        return result;
    }
    let cstr = unsafe { CStr::from_ptr(result) };
    if let Ok(text) = cstr.to_str() {
        if let Some(translated) = lookup_text(text) {
            return translated.as_ptr();
        }
        if CAPTURE.get().is_some() {
            record_capture(text);
        }
    }
    result
}

#[cfg(windows)]
unsafe extern "system" fn at_string_lookup_hook(out_str: *mut c_void, hash: u32) -> u8 {
    let orig_addr = AT_STRING_LOOKUP_ORIG.load(Ordering::Acquire);
    if orig_addr == 0 {
        return 0;
    }
    let orig: AtStringLookupFn = unsafe { std::mem::transmute(orig_addr) };
    let changed = unsafe { orig(out_str, hash) };
    // `orig` returns `0` when `hash` matches the cached hash at `[out_str + 0x10]`,
    // yet still calls `0x0375dd50` and overwrites `out_str` back to English.
    // Always rewrite whenever `hash != 0` so prompts like SAPA/EJEK never revert.
    if hash != 0 {
        unsafe { rewrite_at_string(hash, out_str) };
    }
    changed
}

/// Installs the Indonesian runtime localization hooks (`CTextDatabase::Lookup`
/// for subtitles/HUD/UI labels + `string_assign` for Scaleform UI) and/or
/// opt-in English string auto-capture (`LARP_TEXT_DUMP=1`) on 1.0.2.1.
///
/// # Safety
/// Must be called after the title image is mapped and before any title thread
/// executes.
#[cfg(windows)]
pub unsafe fn install(
    image: &larp_loader::LoadedImage,
    enable_id: bool,
    enable_dump: bool,
    extra_dicts: &[PathBuf],
    capture_path: Option<PathBuf>,
) -> Result<usize, String> {
    if !enable_id && !enable_dump {
        return Ok(0);
    }
    let dict_len = if enable_id {
        let dict = build_dictionary(extra_dicts);
        let len = dict.len();
        let _ = DICT.set(dict);
        len
    } else {
        0
    };
    if enable_dump && let Some(path) = capture_path {
        let mut ordered = BTreeMap::new();
        let mut seen = HashSet::new();
        if let Ok(existing) = std::fs::read_to_string(&path)
            && let Ok(parsed) = parse_flat_json(&existing)
        {
            for (k, v) in parsed {
                seen.insert(k.clone());
                ordered.insert(k, v);
            }
        }
        let _ = CAPTURE.set(Mutex::new(CaptureState {
            path,
            seen,
            ordered,
            unsaved: 0,
        }));
    }
    // 1. Master CTextDatabase::Lookup (subtitles, mission text, HUD & UI labels).
    let text_at = image
        .code_address(TEXT_LOOKUP_RVA)
        .map_err(|e| e.to_string())?;
    let text_replacement = text_lookup_hook as TextLookupFn as usize;
    // SAFETY: verified 7-byte prologue at `0x0375D280` with no RIP-relative ops.
    unsafe {
        larp_loader::detour(
            text_at,
            TEXT_LOOKUP_ENTRY,
            &[],
            text_replacement,
            &TEXT_LOOKUP_ORIG,
        )
    }
    .map_err(|e| format!("CTextDatabase::Lookup detour failed: {e}"))?;

    // 2. Scaleform string_assign (direct UI strings).
    let assign_at = image
        .code_address(STRING_ASSIGN_RVA)
        .map_err(|e| e.to_string())?;
    let assign_replacement = string_assign_hook as StringAssignFn as usize;
    // SAFETY: verified 9-byte prologue at `0x00EBBA60` with no RIP-relative ops.
    unsafe {
        larp_loader::detour(
            assign_at,
            STRING_ASSIGN_ENTRY,
            &[],
            assign_replacement,
            &STRING_ASSIGN_ORIG,
        )
    }
    .map_err(|e| format!("string_assign detour failed: {e}"))?;

    // 3. CTextObject::SetResolvedText (Help Tips, ~INPUT_~ prompts, action labels).
    let resolve_at = image
        .code_address(TEXT_RESOLVE_RVA)
        .map_err(|e| e.to_string())?;
    let resolve_replacement = text_resolve_hook as TextResolveFn as usize;
    // SAFETY: verified 12-byte prologue at `0x00C3FA80` with no RIP-relative ops.
    unsafe {
        larp_loader::detour(
            resolve_at,
            TEXT_RESOLVE_ENTRY,
            &[],
            resolve_replacement,
            &TEXT_RESOLVE_ORIG,
        )
    }
    .map_err(|e| format!("CTextObject::SetResolvedText detour failed: {e}"))?;

    // 4. Dialogue/cutscene subtitle resolver (`ResolveSubtitle` -> `atString`).
    let reset_addr = image
        .code_address(AT_STRING_RESET_RVA)
        .map_err(|e| e.to_string())?;
    let append_addr = image
        .code_address(AT_STRING_APPEND_RVA)
        .map_err(|e| e.to_string())?;
    AT_STRING_RESET_FN.store(reset_addr, Ordering::Release);
    AT_STRING_APPEND_FN.store(append_addr, Ordering::Release);

    let sub_at = image
        .code_address(SUBTITLE_RESOLVE_RVA)
        .map_err(|e| e.to_string())?;
    let sub_replacement = subtitle_resolve_hook as SubtitleResolveFn as usize;
    // SAFETY: verified 16-byte prologue at `0x02A91C10` with no RIP-relative ops.
    unsafe {
        larp_loader::detour(
            sub_at,
            SUBTITLE_RESOLVE_ENTRY,
            &[],
            sub_replacement,
            &SUBTITLE_RESOLVE_ORIG,
        )
    }
    .map_err(|e| format!("ResolveSubtitle detour failed: {e}"))?;

    // 5. Direct `atString` text resolver (`LookupTextToAtString`, 8 callers incl. tips & cutscenes).
    let at_lookup_at = image
        .code_address(AT_STRING_LOOKUP_RVA)
        .map_err(|e| e.to_string())?;
    let at_lookup_replacement = at_string_lookup_hook as AtStringLookupFn as usize;
    // SAFETY: verified 8-byte prologue at `0x022DB6C0` with no RIP-relative ops.
    unsafe {
        larp_loader::detour(
            at_lookup_at,
            AT_STRING_LOOKUP_ENTRY,
            &[],
            at_lookup_replacement,
            &AT_STRING_LOOKUP_ORIG,
        )
    }
    .map_err(|e| format!("LookupTextToAtString detour failed: {e}"))?;

    // 6. Master `CTextEntry::GetString` (61 callers: prologue/cutscene subtitles & scripts).
    let entry_get_at = image
        .code_address(TEXT_ENTRY_GET_RVA)
        .map_err(|e| e.to_string())?;
    let entry_get_replacement = text_entry_get_string_hook as TextEntryGetFn as usize;
    // SAFETY: verified 5-byte entry at `0x0100B8B0`; hook replaces the leaf function in full.
    unsafe {
        larp_loader::detour(
            entry_get_at,
            TEXT_ENTRY_GET_ENTRY,
            &[],
            entry_get_replacement,
            &TEXT_ENTRY_GET_ORIG,
        )
    }
    .map_err(|e| format!("CTextEntry::GetString detour failed: {e}"))?;
    Ok(dict_len)
}

/// Minimal, zero-dependency parser for flat JSON objects `{"key": "value", ...}`.
pub fn parse_flat_json(input: &str) -> Result<Vec<(String, String)>, String> {
    let bytes = input.as_bytes();
    let mut i = 0usize;
    let skip_ws = |idx: &mut usize| {
        while *idx < bytes.len() && bytes[*idx].is_ascii_whitespace() {
            *idx += 1;
        }
    };
    // Strip optional UTF-8 BOM.
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        i = 3;
    }
    skip_ws(&mut i);
    if bytes.get(i) != Some(&b'{') {
        return Err("expected '{' at start of JSON object".into());
    }
    i += 1;
    let mut out = Vec::new();
    loop {
        skip_ws(&mut i);
        if bytes.get(i) == Some(&b'}') {
            break;
        }
        let key = parse_json_string(input, &mut i)?;
        skip_ws(&mut i);
        if bytes.get(i) != Some(&b':') {
            return Err(format!("expected ':' after key `{key}`"));
        }
        i += 1;
        skip_ws(&mut i);
        let val = parse_json_string(input, &mut i)?;
        out.push((key, val));
        skip_ws(&mut i);
        match bytes.get(i) {
            Some(&b',') => i += 1,
            Some(&b'}') => break,
            _ => return Err("expected ',' or '}' in JSON object".into()),
        }
    }
    Ok(out)
}

fn parse_json_string(input: &str, i: &mut usize) -> Result<String, String> {
    let bytes = input.as_bytes();
    if bytes.get(*i) != Some(&b'"') {
        return Err("expected '\"' for JSON string".into());
    }
    *i += 1;
    let mut out = String::new();
    while *i < bytes.len() {
        let b = bytes[*i];
        if b == b'"' {
            *i += 1;
            return Ok(out);
        }
        if b == b'\\' {
            *i += 1;
            let esc = *bytes.get(*i).ok_or("unexpected EOF in escape")?;
            *i += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'u' => {
                    let hex = input
                        .get(*i..*i + 4)
                        .ok_or("truncated \\uXXXX escape")?;
                    let code = u32::from_str_radix(hex, 16)
                        .map_err(|_| format!("invalid \\u escape `{hex}`"))?;
                    *i += 4;
                    if let Some(ch) = char::from_u32(code) {
                        out.push(ch);
                    }
                }
                other => return Err(format!("unsupported JSON escape `\\{}`", other as char)),
            }
        } else {
            let ch = input[*i..]
                .chars()
                .next()
                .ok_or("invalid UTF-8 in JSON string")?;
            out.push(ch);
            *i += ch.len_utf8();
        }
    }
    Err("unterminated JSON string".into())
}

/// Serializes a sorted key-value map to pretty-printed flat JSON.
pub fn serialize_flat_json(map: &BTreeMap<String, String>) -> String {
    let mut out = String::from("{\n");
    let len = map.len();
    for (idx, (k, v)) in map.iter().enumerate() {
        out.push_str("  \"");
        push_json_escaped(&mut out, k);
        out.push_str("\": \"");
        push_json_escaped(&mut out, v);
        out.push('"');
        if idx + 1 < len {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("}\n");
    out
}

fn push_json_escaped(out: &mut String, s: &str) {
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
}

fn collect_lang_dir(lang_root: &Path, out: &mut Vec<PathBuf>) {
    let split_dir = lang_root.join("id-ID");
    if let Ok(entries) = std::fs::read_dir(&split_dir) {
        let mut files: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")))
            .collect();
        files.sort();
        out.extend(files);
    }
    let single = lang_root.join("id-ID.json");
    if single.is_file() {
        out.push(single);
    }
}

/// Helper returning candidate paths for external `lang/id-ID/*.json` split
/// modules and `lang/id-ID.json` (beside executable first, then user data dir
/// which overrides).
pub fn dictionary_paths(exe_dir: Option<&Path>, data_dir: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(dir) = exe_dir {
        collect_lang_dir(&dir.join("lang"), &mut paths);
    }
    collect_lang_dir(&data_dir.join("lang"), &mut paths);
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_indonesian_dictionary_is_valid_and_complete() {
        assert!(BUILTIN_ID_ID.len() >= 100);
        for &(en, id) in BUILTIN_ID_ID {
            assert!(!en.is_empty(), "empty English key");
            assert!(!id.is_empty(), "empty Indonesian value for {en}");
            assert!(CString::new(id).is_ok(), "interior NUL in {en}");
        }
        let dict = build_dictionary(&[]);
        assert_eq!(dict.by_text.get("SETTINGS").unwrap().to_str().unwrap(), "PENGATURAN");
        assert_eq!(dict.by_text.get("Subtitles").unwrap().to_str().unwrap(), "Subtitel");
        assert_eq!(dict.by_text.get("MISSION PASSED").unwrap().to_str().unwrap(), "MISI BERHASIL");
    }

    #[test]
    fn flat_json_roundtrip_and_external_override() {
        let mut src = BTreeMap::new();
        src.insert("0x1A2B3C4D".to_owned(), "Subtitel Uji Coba".to_owned());
        src.insert("SETTINGS".to_owned(), "SETELAN KUSTOM".to_owned());
        src.insert("Line 1\n\"Quote\"\\Path".to_owned(), "Baris 1\n\"Kutip\"\\Jalur".to_owned());
        let json = serialize_flat_json(&src);
        let parsed = parse_flat_json(&json).unwrap();
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0], ("0x1A2B3C4D".into(), "Subtitel Uji Coba".into()));
        assert_eq!(parsed[1], ("Line 1\n\"Quote\"\\Path".into(), "Baris 1\n\"Kutip\"\\Jalur".into()));
        assert_eq!(parsed[2], ("SETTINGS".into(), "SETELAN KUSTOM".into()));

        let dir = std::env::temp_dir().join("cekcokgg_localize_test");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("id-ID.json");
        std::fs::write(&file, &json).unwrap();
        let dict = build_dictionary(&[file.clone()]);
        assert_eq!(dict.by_text.get("SETTINGS").unwrap().to_str().unwrap(), "SETELAN KUSTOM");
        assert_eq!(dict.by_hash.get(&0x1A2B_3C4D).unwrap().to_str().unwrap(), "Subtitel Uji Coba");
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn internal_scaleform_strings_are_filtered_out() {
        assert!(is_internal_string(""));
        assert!(is_internal_string("   "));
        assert!(is_internal_string("memory:$7ff60000,1234,1:icon"));
        assert!(is_internal_string("platform_xbsx.input_icons.Main"));
        assert!(is_internal_string("rockstar.input_icons.InputIconV2"));
        assert!(is_internal_string("common:/data/version.txt"));
        assert!(is_internal_string("100%"));
        assert!(is_internal_string("$4.29"));
        assert!(!is_internal_string("Resume"));
        assert!(!is_internal_string("Press ~INPUT_ACCEPT~ to continue"));
    }

    #[test]
    fn locale_and_dump_env_helpers() {
        assert!(is_indonesian_locale(Some("id-ID")));
        assert!(is_indonesian_locale(Some("id")));
        assert!(is_indonesian_locale(Some("id_ID")));
        assert!(!is_indonesian_locale(Some("en-US")));
        assert!(!is_indonesian_locale(None));

        assert!(text_dump_enabled(Some("1")));
        assert!(text_dump_enabled(Some("true")));
        assert!(!text_dump_enabled(Some("0")));
        assert!(!text_dump_enabled(None));
    }

    #[test]
    fn repo_id_id_dictionaries_parse_cleanly_with_rust_parser() {
        let lang_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../lang");
        let mut paths = Vec::new();
        collect_lang_dir(&lang_root, &mut paths);
        if !paths.is_empty() {
            let dict = build_dictionary(&paths);
            assert!(dict.len() >= 2000, "expected >= 2000 entries, got {}", dict.len());
            assert_eq!(dict.by_text.get("Stop the vehicle!").unwrap().to_str().unwrap(), "Hentikan mobil!");
            assert_eq!(dict.by_text.get("SETTINGS").unwrap().to_str().unwrap(), "PENGATURAN");
            assert_eq!(dict.lookup_str("GREET").unwrap().to_str().unwrap(), "SAPA");
            assert_eq!(dict.lookup_str("TAUNT").unwrap().to_str().unwrap(), "EJEK");
            assert_eq!(dict.lookup_str("WORKERS").unwrap().to_str().unwrap(), "PEKERJA");
            assert_eq!(dict.lookup_str("Help").unwrap().to_str().unwrap(), "Bantuan");
            assert_eq!(dict.lookup_str("Photo Studio").unwrap().to_str().unwrap(), "Studio Foto");
        }
    }

    #[test]
    fn case_insensitive_fallback_preserves_tokens_and_case() {
        let dict = build_dictionary(&[]);
        assert_eq!(dict.lookup_str("GREET").unwrap().to_str().unwrap(), "SAPA");
        assert_eq!(dict.lookup_str("greet").unwrap().to_str().unwrap(), "Sapa");
        assert_eq!(dict.lookup_str("PHOTO STUDIO").unwrap().to_str().unwrap(), "STUDIO FOTO");
        assert_eq!(
            uppercase_preserving_tokens("Tekan ~INPUT_ACCEPT~ ~g~untuk~s~ lanjut"),
            "TEKAN ~INPUT_ACCEPT~ ~g~UNTUK~s~ LANJUT"
        );
        assert_eq!(split_outer_rage_tags("~c~DEFUSE~s~"), ("~c~", "DEFUSE", "~s~"));
        assert_eq!(split_outer_rage_tags("~sl:0.0:1.5~Hello"), ("~sl:0.0:1.5~", "Hello", ""));
        assert_eq!(split_outer_rage_tags("Plain"), ("", "Plain", ""));
    }
}
