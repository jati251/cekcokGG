//! Bink2Scarlett video hook for skipping unskippable startup intro movies.
//!
//! Intercepts `bink2scarlett.dll` imports via [`module`] and forwards every
//! call cleanly to the real title DLL exports attached by [`attach`]. When
//! `Skip intro` (`skip_intro = on` in `settings.ini` or `LARP_SKIP_INTRO=1`)
//! is active, non-looping pre-world intro Bink movies are muted and fast-
//! forwarded on their first [`BinkNextFrame`] to their final frame so the
//! title closes them cleanly without audio pops or black-buffer hangs.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::{HleModule, hle_export};

/// Bink2 `BINK` struct prefix (verified against `Bink2Scarlett.dll` 2.x).
#[repr(C)]
struct BinkHeader {
    width: u32,      // +0x00
    height: u32,     // +0x04
    frames: u32,     // +0x08
    frame_num: u32,  // +0x0C
    _unk: [u32; 4],  // +0x10..+0x20
    open_flags: u32, // +0x20 (bit 0x80 = BINKWILLLOOP)
}

const BINK_WILL_LOOP_FLAG: u32 = 0x80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum SkipMode {
    Off = 0,
    IntroOnly = 1,
    All = 2,
}

impl SkipMode {
    fn parse_env(raw: Option<&str>) -> Option<Self> {
        let value = raw?.trim();
        if value.is_empty() {
            return None;
        }
        match value.to_ascii_lowercase().as_str() {
            "0" | "off" | "false" | "no" => Some(Self::Off),
            "1" | "on" | "true" | "yes" => Some(Self::IntroOnly),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

static ASKED_SKIP: AtomicU8 = AtomicU8::new(SkipMode::Off as u8);

fn env_override() -> Option<SkipMode> {
    static OVERRIDE: OnceLock<Option<SkipMode>> = OnceLock::new();
    *OVERRIDE.get_or_init(|| {
        SkipMode::parse_env(std::env::var("LARP_SKIP_INTRO").ok().as_deref())
            .or_else(|| SkipMode::parse_env(std::env::var("LARP_SKIP_BINK").ok().as_deref()))
    })
}

fn current_mode() -> SkipMode {
    if let Some(mode) = env_override() {
        return mode;
    }
    match ASKED_SKIP.load(Ordering::Relaxed) {
        1 => SkipMode::IntroOnly,
        2 => SkipMode::All,
        _ => SkipMode::Off,
    }
}

/// Updates the `skip_intro` preference from `settings.ini` / F10.
pub fn ask_skip(on: bool) {
    let mode = if on {
        SkipMode::IntroOnly
    } else {
        SkipMode::Off
    };
    ASKED_SKIP.store(mode as u8, Ordering::Relaxed);
}

#[derive(Clone, Copy, Debug)]
struct TrackedMovie {
    width: u32,
    height: u32,
    frames: u32,
    looping: bool,
    in_world: bool,
    muted: bool,
    advanced_to_end: bool,
}

static MOVIES: OnceLock<Mutex<HashMap<usize, TrackedMovie>>> = OnceLock::new();

fn movies() -> &'static Mutex<HashMap<usize, TrackedMovie>> {
    MOVIES.get_or_init(|| Mutex::new(HashMap::new()))
}

static REAL_BINK_OPEN: AtomicUsize = AtomicUsize::new(0);
static REAL_BINK_OPEN_WITH_OPTIONS: AtomicUsize = AtomicUsize::new(0);
static REAL_BINK_SET_WILL_LOOP: AtomicUsize = AtomicUsize::new(0);
static REAL_BINK_WAIT: AtomicUsize = AtomicUsize::new(0);
static REAL_BINK_SHOULD_SKIP: AtomicUsize = AtomicUsize::new(0);
static REAL_BINK_NEXT_FRAME: AtomicUsize = AtomicUsize::new(0);
static REAL_BINK_CLOSE: AtomicUsize = AtomicUsize::new(0);
static REAL_BINK_SET_SOUND_ON_OFF: AtomicUsize = AtomicUsize::new(0);

/// Captures the real function addresses from the loaded `bink2scarlett.dll` image
/// before `game_scarlett_master.exe` imports are bound.
pub fn attach<'a>(resolve: impl Fn(&str) -> Option<usize> + 'a) {
    let store = |slot: &AtomicUsize, name: &str| {
        if let Some(addr) = resolve(name) {
            slot.store(addr, Ordering::Relaxed);
        }
    };
    store(&REAL_BINK_OPEN, "BinkOpen");
    store(&REAL_BINK_OPEN_WITH_OPTIONS, "BinkOpenWithOptions");
    store(&REAL_BINK_SET_WILL_LOOP, "BinkSetWillLoop");
    store(&REAL_BINK_WAIT, "BinkWait");
    store(&REAL_BINK_SHOULD_SKIP, "BinkShouldSkip");
    store(&REAL_BINK_NEXT_FRAME, "BinkNextFrame");
    store(&REAL_BINK_CLOSE, "BinkClose");
    store(&REAL_BINK_SET_SOUND_ON_OFF, "BinkSetSoundOnOff");
}

fn should_skip_movie(mode: SkipMode, looping: bool, in_world: bool, frames: u32) -> bool {
    match mode {
        SkipMode::Off => false,
        SkipMode::IntroOnly => !looping && !in_world && frames > 1,
        SkipMode::All => !looping && frames > 1,
    }
}

fn validate_header(bink: *const c_void) -> Option<(u32, u32, u32, u32, bool)> {
    if bink.is_null() {
        return None;
    }
    // SAFETY: Caller passes a freshly opened or active Bink handle from `BinkOpen*`.
    let hdr = unsafe { (bink as *const BinkHeader).read_unaligned() };
    let valid = (16..=8192).contains(&hdr.width)
        && (16..=8192).contains(&hdr.height)
        && (1..=1_000_000).contains(&hdr.frames)
        && hdr.frame_num <= hdr.frames;
    if !valid {
        return None;
    }
    Some((
        hdr.width,
        hdr.height,
        hdr.frames,
        hdr.frame_num,
        (hdr.open_flags & BINK_WILL_LOOP_FLAG) != 0,
    ))
}

fn on_opened(bink: *mut c_void) {
    if bink.is_null() {
        return;
    }
    let Some((width, height, frames, _frame_num, looping)) = validate_header(bink) else {
        tracing::warn!(
            "Bink: a Bink movie whose structure is not the known layout (not skipped)"
        );
        return;
    };
    let in_world = crate::mouselook::in_world();
    let mode = current_mode();
    let skip = should_skip_movie(mode, looping, in_world, frames);
    tracing::debug!(
        width,
        height,
        frames,
        looping,
        in_world,
        skip,
        "Bink: movie opened"
    );
    let mut map = movies().lock().unwrap_or_else(|e| e.into_inner());
    map.insert(
        bink as usize,
        TrackedMovie {
            width,
            height,
            frames,
            looping,
            in_world,
            muted: false,
            advanced_to_end: false,
        },
    );
}

fn mute_once(bink: *mut c_void) {
    let addr = REAL_BINK_SET_SOUND_ON_OFF.load(Ordering::Relaxed);
    if addr == 0 || bink.is_null() {
        return;
    }
    let should_mute = {
        let mut map = movies().lock().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = map.get_mut(&(bink as usize)) else {
            return;
        };
        if entry.muted {
            false
        } else {
            entry.muted = true;
            true
        }
    };
    if should_mute {
        // SAFETY: Valid attached export in `bink2scarlett.dll` taking `(HBINK, i32)`.
        let f: extern "system" fn(*mut c_void, i32) -> i32 = unsafe { std::mem::transmute(addr) };
        f(bink, 0);
    }
}

fn is_skipping(bink: *mut c_void) -> bool {
    let mode = current_mode();
    if mode == SkipMode::Off || bink.is_null() {
        return false;
    }
    let map = movies().lock().unwrap_or_else(|e| e.into_inner());
    let Some(entry) = map.get(&(bink as usize)) else {
        return false;
    };
    should_skip_movie(mode, entry.looping, entry.in_world, entry.frames)
}

#[allow(non_snake_case)]
pub extern "system" fn BinkOpen(name: *const c_void, flags: u32) -> *mut c_void {
    let addr = REAL_BINK_OPEN.load(Ordering::Relaxed);
    if addr == 0 {
        return std::ptr::null_mut();
    }
    // SAFETY: Valid attached `BinkOpen` export in `bink2scarlett.dll`.
    let f: extern "system" fn(*const c_void, u32) -> *mut c_void =
        unsafe { std::mem::transmute(addr) };
    let bink = f(name, flags);
    on_opened(bink);
    bink
}

#[allow(non_snake_case)]
pub extern "system" fn BinkOpenWithOptions(name: *const c_void, options: *const c_void) -> *mut c_void {
    let addr = REAL_BINK_OPEN_WITH_OPTIONS.load(Ordering::Relaxed);
    if addr == 0 {
        return std::ptr::null_mut();
    }
    // SAFETY: Valid attached `BinkOpenWithOptions` export in `bink2scarlett.dll`.
    let f: extern "system" fn(*const c_void, *const c_void) -> *mut c_void =
        unsafe { std::mem::transmute(addr) };
    let bink = f(name, options);
    on_opened(bink);
    bink
}

#[allow(non_snake_case)]
pub extern "system" fn BinkSetWillLoop(bink: *mut c_void, will_loop: i32) -> i32 {
    if !bink.is_null() {
        let mut map = movies().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = map.get_mut(&(bink as usize)) {
            entry.looping = will_loop != 0;
        }
    }
    let addr = REAL_BINK_SET_WILL_LOOP.load(Ordering::Relaxed);
    if addr == 0 {
        return 0;
    }
    // SAFETY: Valid attached `BinkSetWillLoop` export in `bink2scarlett.dll`.
    let f: extern "system" fn(*mut c_void, i32) -> i32 = unsafe { std::mem::transmute(addr) };
    f(bink, will_loop)
}

#[allow(non_snake_case)]
pub extern "system" fn BinkWait(bink: *mut c_void) -> i32 {
    if is_skipping(bink) {
        mute_once(bink);
        return 0;
    }
    let addr = REAL_BINK_WAIT.load(Ordering::Relaxed);
    if addr == 0 {
        return 0;
    }
    // SAFETY: Valid attached `BinkWait` export in `bink2scarlett.dll`.
    let f: extern "system" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(addr) };
    f(bink)
}

#[allow(non_snake_case)]
pub extern "system" fn BinkShouldSkip(bink: *mut c_void) -> i32 {
    if is_skipping(bink) {
        return 1;
    }
    let addr = REAL_BINK_SHOULD_SKIP.load(Ordering::Relaxed);
    if addr == 0 {
        return 0;
    }
    // SAFETY: Valid attached `BinkShouldSkip` export in `bink2scarlett.dll`.
    let f: extern "system" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(addr) };
    f(bink)
}

#[allow(non_snake_case)]
pub extern "system" fn BinkNextFrame(bink: *mut c_void) {
    let mode = current_mode();
    if mode != SkipMode::Off && !bink.is_null() {
        let info = {
            let mut map = movies().lock().unwrap_or_else(|e| e.into_inner());
            map.get_mut(&(bink as usize)).and_then(|entry| {
                let skip = should_skip_movie(mode, entry.looping, entry.in_world, entry.frames);
                if skip && !entry.advanced_to_end {
                    entry.advanced_to_end = true;
                    Some((entry.width, entry.height, entry.frames))
                } else {
                    None
                }
            })
        };
        if let Some((width, height, frames)) = info {
            mute_once(bink);
            // SAFETY: Validated `BinkHeader` layout at `bink`; setting `frame_num`
            // to `frames - 1` makes the real `BinkNextFrame` advance cleanly to
            // the final frame (`frames`), causing the title to exit on completion.
            unsafe {
                let hdr_ptr = bink as *mut BinkHeader;
                let mut hdr = hdr_ptr.read_unaligned();
                if hdr.frames > 1 && hdr.frame_num < hdr.frames {
                    hdr.frame_num = hdr.frames - 1;
                    hdr_ptr.write_unaligned(hdr);
                    tracing::info!(
                        width,
                        height,
                        frames,
                        "Bink: skipped startup intro movie"
                    );
                }
            }
        }
    }
    let addr = REAL_BINK_NEXT_FRAME.load(Ordering::Relaxed);
    if addr != 0 {
        // SAFETY: Valid attached `BinkNextFrame` export in `bink2scarlett.dll`.
        let f: extern "system" fn(*mut c_void) = unsafe { std::mem::transmute(addr) };
        f(bink);
    }
}

#[allow(non_snake_case)]
pub extern "system" fn BinkClose(bink: *mut c_void) {
    if !bink.is_null() {
        let mut map = movies().lock().unwrap_or_else(|e| e.into_inner());
        map.remove(&(bink as usize));
    }
    let addr = REAL_BINK_CLOSE.load(Ordering::Relaxed);
    if addr != 0 {
        // SAFETY: Valid attached `BinkClose` export in `bink2scarlett.dll`.
        let f: extern "system" fn(*mut c_void) = unsafe { std::mem::transmute(addr) };
        f(bink);
    }
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "bink",
        dlls: &["bink2scarlett.dll"],
        exports: vec![
            hle_export!(BinkOpen),
            hle_export!(BinkOpenWithOptions),
            hle_export!(BinkSetWillLoop),
            hle_export!(BinkWait),
            hle_export!(BinkShouldSkip),
            hle_export!(BinkNextFrame),
            hle_export!(BinkClose),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skip_movie_policy_skips_only_preworld_non_looping_movies_in_intro_mode() {
        assert!(!should_skip_movie(SkipMode::Off, false, false, 300));
        assert!(should_skip_movie(SkipMode::IntroOnly, false, false, 300));
        assert!(!should_skip_movie(SkipMode::IntroOnly, true, false, 300));
        assert!(!should_skip_movie(SkipMode::IntroOnly, false, true, 300));
        assert!(!should_skip_movie(SkipMode::IntroOnly, false, false, 1));
        assert!(should_skip_movie(SkipMode::All, false, true, 300));
        assert!(!should_skip_movie(SkipMode::All, true, false, 300));
    }

    #[test]
    fn header_validation_rejects_corrupt_or_implausible_layouts() {
        assert!(validate_header(std::ptr::null()).is_none());

        let valid = BinkHeader {
            width: 1920,
            height: 1080,
            frames: 360,
            frame_num: 1,
            _unk: [0; 4],
            open_flags: BINK_WILL_LOOP_FLAG,
        };
        assert_eq!(
            validate_header(&raw const valid as *const c_void),
            Some((1920, 1080, 360, 1, true))
        );

        let bad_frames = BinkHeader {
            frame_num: 400,
            ..valid
        };
        assert!(validate_header(&raw const bad_frames as *const c_void).is_none());
    }

    #[test]
    fn env_parser_handles_on_off_and_all() {
        assert_eq!(SkipMode::parse_env(None), None);
        assert_eq!(SkipMode::parse_env(Some("")), None);
        assert_eq!(SkipMode::parse_env(Some("off")), Some(SkipMode::Off));
        assert_eq!(SkipMode::parse_env(Some("0")), Some(SkipMode::Off));
        assert_eq!(SkipMode::parse_env(Some("on")), Some(SkipMode::IntroOnly));
        assert_eq!(SkipMode::parse_env(Some("1")), Some(SkipMode::IntroOnly));
        assert_eq!(SkipMode::parse_env(Some("all")), Some(SkipMode::All));
        assert_eq!(SkipMode::parse_env(Some("bogus")), None);
    }
}
