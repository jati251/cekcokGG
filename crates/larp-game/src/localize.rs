//! Runtime UI text localization hook (e.g. Indonesian `id-ID` mod) and opt-in
//! English string capture (`LARP_TEXT_DUMP=1`) for GTA VI Scarlett 1.0.2.1.
//!
//! Hooks Scaleform's `string_assign(GFxString*, const char* utf8)` at RVA
//! `0x00EBBA60` (9-byte prologue, zero RIP-relative operands). During normal
//! gameplay, lookups are completely lock-free against an immutable `OnceLock`
//! `HashMap<String, CString>` loaded once at startup (~20-50 ns per call,
//! zero heap allocations, zero disk I/O).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

#[cfg(windows)]
use std::ffi::{c_char, c_void};
#[cfg(windows)]
use std::sync::atomic::{AtomicUsize, Ordering};

/// RVA of `string_assign(GFxString*, const char* utf8)` in Scarlett 1.0.2.1.
pub const STRING_ASSIGN_RVA: u32 = 0x00eb_ba60;

/// Verified 9-byte prologue at `0x00EBBA60`:
/// `push rsi; push rdi; sub rsp, 0x28; mov rsi, rcx` (zero RIP-relative ops).
pub const STRING_ASSIGN_ENTRY: &[u8] = &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x89, 0xCE];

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

/// Immutable lock-free translation table loaded once at startup.
static DICT: OnceLock<HashMap<String, CString>> = OnceLock::new();

struct CaptureState {
    path: PathBuf,
    seen: HashSet<String>,
    ordered: BTreeMap<String, String>,
    unsaved: usize,
}

static CAPTURE: OnceLock<Mutex<CaptureState>> = OnceLock::new();

#[cfg(windows)]
type StringAssignFn = unsafe extern "system" fn(*mut c_void, *const c_char);

#[cfg(windows)]
static STRING_ASSIGN_ORIG: AtomicUsize = AtomicUsize::new(0);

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

/// Builds the translation table from the built-in starter dictionary plus any
/// external `lang/id-ID.json` overlay files (later paths override earlier ones).
pub fn build_dictionary(extra_files: &[PathBuf]) -> HashMap<String, CString> {
    let mut map = HashMap::with_capacity(BUILTIN_ID_ID.len() + 256);
    for &(en, id) in BUILTIN_ID_ID {
        if let Ok(c) = CString::new(id) {
            map.insert(en.to_owned(), c);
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
                    if k.is_empty() || v.is_empty() {
                        continue;
                    }
                    if let Ok(c) = CString::new(v) {
                        map.insert(k, c);
                        loaded += 1;
                    }
                }
                tracing::info!(
                    path = %path.display(),
                    loaded,
                    total = map.len(),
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
    map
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
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.ends_with(".gfx")
        || trimmed.ends_with(".swf")
        || trimmed.ends_with(".ytd")
        || trimmed.ends_with(".png")
    {
        return true;
    }
    // Pure numbers/punctuation (e.g. "0", "100%", "$4.29", "12:30")
    !trimmed.chars().any(|c| c.is_alphabetic())
}

/// Lock-free lookup of a translated C string for `text`.
#[inline]
fn lookup(text: &str) -> Option<&'static CStr> {
    if is_internal_string(text) {
        return None;
    }
    DICT.get()?.get(text).map(CString::as_c_str)
}

fn record_capture(text: &str) {
    let Some(lock) = CAPTURE.get() else {
        return;
    };
    if is_internal_string(text) {
        return;
    }
    let Ok(mut st) = lock.lock() else {
        return;
    };
    if st.seen.contains(text) {
        return;
    }
    let owned = text.to_owned();
    st.seen.insert(owned.clone());
    st.ordered.insert(owned.clone(), owned);
    st.unsaved += 1;
    if st.unsaved >= 32 {
        st.unsaved = 0;
        flush_capture_locked(&st);
    }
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
        if CAPTURE.get().is_some() {
            record_capture(text);
        }
        if let Some(translated) = lookup(text) {
            // SAFETY: `translated` points into `'static` `OnceLock` storage, valid & NUL-terminated.
            unsafe { orig(dst, translated.as_ptr()) };
            return;
        }
    }
    // SAFETY: pass-through to original function.
    unsafe { orig(dst, src) };
}

/// Installs the Indonesian runtime localization hook and/or English string
/// auto-capture (`LARP_TEXT_DUMP=1`) on `game_scarlett_master.exe` 1.0.2.1.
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
    let at = image
        .code_address(STRING_ASSIGN_RVA)
        .map_err(|e| e.to_string())?;
    let replacement = string_assign_hook as StringAssignFn as usize;
    // SAFETY: verified 9-byte prologue at `0x00EBBA60` with no RIP-relative
    // operands; caller guarantees no title threads are running yet.
    unsafe {
        larp_loader::detour(
            at,
            STRING_ASSIGN_ENTRY,
            &[],
            replacement,
            &STRING_ASSIGN_ORIG,
        )
    }
    .map_err(|e| e.to_string())?;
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

/// Helper returning candidate paths for external `lang/id-ID.json` dictionaries
/// (beside executable first, then user data dir which overrides).
pub fn dictionary_paths(exe_dir: Option<&Path>, data_dir: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(dir) = exe_dir {
        paths.push(dir.join("lang").join("id-ID.json"));
    }
    paths.push(data_dir.join("lang").join("id-ID.json"));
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
        assert_eq!(dict.get("SETTINGS").unwrap().to_str().unwrap(), "PENGATURAN");
        assert_eq!(dict.get("Subtitles").unwrap().to_str().unwrap(), "Subtitel");
        assert_eq!(dict.get("MISSION PASSED").unwrap().to_str().unwrap(), "MISI BERHASIL");
    }

    #[test]
    fn flat_json_roundtrip_and_external_override() {
        let mut src = BTreeMap::new();
        src.insert("SETTINGS".to_owned(), "SETELAN KUSTOM".to_owned());
        src.insert("Line 1\n\"Quote\"\\Path".to_owned(), "Baris 1\n\"Kutip\"\\Jalur".to_owned());
        let json = serialize_flat_json(&src);
        let parsed = parse_flat_json(&json).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0], ("Line 1\n\"Quote\"\\Path".into(), "Baris 1\n\"Kutip\"\\Jalur".into()));
        assert_eq!(parsed[1], ("SETTINGS".into(), "SETELAN KUSTOM".into()));

        let dir = std::env::temp_dir().join("cekcokgg_localize_test");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("id-ID.json");
        std::fs::write(&file, &json).unwrap();
        let dict = build_dictionary(&[file.clone()]);
        assert_eq!(dict.get("SETTINGS").unwrap().to_str().unwrap(), "SETELAN KUSTOM");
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
}
