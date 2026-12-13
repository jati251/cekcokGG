//! Standalone web UI viewer for cekcokGG's in-game overlays (`larp_gpu::overlay`).
//!
//! Renders the real F10 settings menu, F9 performance HUD, and top pipeline
//! compilation banner over a pure black screen in any web browser, without
//! needing a game binary or D3D12 device.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use clap::Parser;
use larp_gpu::overlay;
use larp_hle::settings;

#[path = "../agility.rs"]
mod agility;

const HTML: &str = include_str!("ui_viewer.html");

#[derive(Parser, Debug)]
#[command(name = "ui-viewer", about = "Web viewer for cekcokGG in-game UI overlays (black screen)")]
struct Args {
    /// Host address to bind the HTTP server to.
    #[arg(long, default_value = "127.0.0.1")]
    host: String,

    /// Port to listen on.
    #[arg(long, default_value_t = 4173)]
    port: u16,

    /// Overlay theme preset or override (cekcok, vice, ember, obsidian, paper, ink).
    #[arg(long)]
    theme: Option<String>,

    /// Open the viewer automatically in the default browser.
    #[arg(long)]
    open: bool,
}

struct ViewerState {
    input_lock: Mutex<()>,
    pipeline_shown: AtomicBool,
    pipeline_made: AtomicU64,
    settings_path: PathBuf,
}

impl ViewerState {
    fn tap(&self, bits: u32) {
        let _guard = self.input_lock.lock().unwrap_or_else(|e| e.into_inner());
        let _ = settings::input(bits, true);
        let _ = settings::input(0, false);
    }

    fn handle_action(&self, action: &str) -> &'static str {
        match action.trim() {
            "toggle_menu" => self.tap(settings::TOGGLE),
            "up" => self.tap(settings::UP),
            "down" => self.tap(settings::DOWN),
            "left" => self.tap(settings::LEFT),
            "right" => self.tap(settings::RIGHT),
            "confirm" => self.tap(settings::CONFIRM),
            "back" => self.tap(settings::BACK),
            "prev_page" => self.tap(settings::PREV_PAGE),
            "next_page" => self.tap(settings::NEXT_PAGE),
            "first_person" => self.tap(settings::FIRST_PERSON),
            "toggle_perf" => {
                overlay::perf::toggle();
                overlay::perf::preview_tick(62.4, 14.2);
            }
            "toggle_pipeline" => {
                let was = self.pipeline_shown.fetch_xor(true, Ordering::AcqRel);
                if was {
                    overlay::hide_top();
                } else {
                    let made = self.pipeline_made.load(Ordering::Relaxed);
                    overlay::show_at_top(larp_gpu::pipeline::progress_panel(made, 256));
                }
            }
            "reset_settings" => {
                let _ = std::fs::remove_file(&self.settings_path);
                settings::load(self.settings_path.clone());
                self.tap(settings::TOGGLE);
            }
            _ => return "unknown",
        }
        "ok"
    }
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    if let Some(theme) = &args.theme {
        // SAFETY: set once at startup before any overlay palette is initialized.
        unsafe { std::env::set_var("LARP_OVERLAY_THEME", theme) };
    }

    let settings_path = std::env::temp_dir().join("cekcokgg-ui-viewer-settings.ini");
    settings::load(settings_path.clone());
    settings::enable_preview_dummy();

    let state = Arc::new(ViewerState {
        input_lock: Mutex::new(()),
        pipeline_shown: AtomicBool::new(false),
        pipeline_made: AtomicU64::new(96),
        settings_path,
    });

    // Open the F10 settings menu and F9 Full performance HUD by default so all
    // primary UI elements are visible immediately on startup.
    state.tap(settings::TOGGLE);
    overlay::perf::toggle(); // Off -> Simple
    overlay::perf::toggle(); // Simple -> Full
    overlay::perf::preview_tick(62.4, 14.2);

    // Background ticker for simulated F9 perf HUD & optional pipeline progress animation.
    let ticker_state = Arc::clone(&state);
    std::thread::Builder::new()
        .name("ui-viewer-ticker".into())
        .spawn(move || {
            let start = Instant::now();
            let mut last_pipeline = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(16));
                let t = start.elapsed().as_secs_f64();
                let busy = 58.0 + (t * 1.3).sin() * 14.0;
                let copied = 12.5 + (t * 0.9).cos() * 3.2;
                overlay::perf::preview_tick(busy, copied);

                if ticker_state.pipeline_shown.load(Ordering::Acquire)
                    && last_pipeline.elapsed() >= Duration::from_millis(80)
                {
                    last_pipeline = Instant::now();
                    let next = (ticker_state.pipeline_made.load(Ordering::Relaxed) + 3) % 257;
                    ticker_state.pipeline_made.store(next, Ordering::Relaxed);
                    overlay::show_at_top(larp_gpu::pipeline::progress_panel(next, 256));
                }
            }
        })?;

    let addr = format!("{}:{}", args.host, args.port);
    let listener = TcpListener::bind(&addr)?;
    let url = format!("http://{addr}/");
    println!("cekcokGG In-Game UI Web Viewer");
    println!("  URL:   {url}");
    println!("  Keys:  F10 Menu | F9 Perf HUD | F8 Pipeline Banner | Arrows/Enter/Esc/PgUp/PgDn | H Hide Controls");

    if args.open {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", &url])
            .spawn();
    }

    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let state = Arc::clone(&state);
        std::thread::spawn(move || {
            let _ = handle_connection(stream, &state);
        });
    }

    Ok(())
}

fn handle_connection(mut stream: TcpStream, state: &ViewerState) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");

    let mut content_length = 0usize;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header == "\r\n" || header == "\n" {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            content_length = value.trim().parse().unwrap_or(0).min(4096);
        }
    }

    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body)?;
    }

    let (path, query) = target.split_once('?').unwrap_or((target, ""));

    match (method, path) {
        ("GET", "/") | ("GET", "/index.html") => {
            write_response(&mut stream, "200 OK", "text/html; charset=utf-8", HTML.as_bytes())
        }
        ("GET", "/api/frame") => {
            let (mut width, mut height, mut dpi) = (1920u32, 1080u32, 96u32);
            for pair in query.split('&') {
                if let Some((k, v)) = pair.split_once('=') {
                    match k {
                        "w" => width = v.parse().unwrap_or(1920).clamp(320, 7680),
                        "h" => height = v.parse().unwrap_or(1080).clamp(240, 4320),
                        "dpi" => dpi = v.parse().unwrap_or(96).clamp(72, 384),
                        _ => {}
                    }
                }
            }
            let panels = overlay::render_preview(width, height, dpi);
            let total_rgba: usize = panels.iter().map(|p| p.rgba.len()).sum();
            let mut buf = Vec::with_capacity(4 + panels.len() * 25 + total_rgba);
            buf.extend_from_slice(&(panels.len() as u32).to_le_bytes());
            for p in panels {
                let place_id: u8 = match p.place {
                    "middle" => 0,
                    "corner" => 1,
                    _ => 2,
                };
                buf.push(place_id);
                buf.extend_from_slice(&p.x.to_le_bytes());
                buf.extend_from_slice(&p.y.to_le_bytes());
                buf.extend_from_slice(&p.width.to_le_bytes());
                buf.extend_from_slice(&p.height.to_le_bytes());
                buf.extend_from_slice(&p.number.to_le_bytes());
                buf.extend_from_slice(&p.rgba);
            }
            write_response(&mut stream, "200 OK", "application/octet-stream", &buf)
        }
        ("POST", "/api/action") => {
            let action = String::from_utf8_lossy(&body);
            let status = state.handle_action(&action);
            write_response(&mut stream, "200 OK", "text/plain; charset=utf-8", status.as_bytes())
        }
        _ => write_response(&mut stream, "404 Not Found", "text/plain; charset=utf-8", b"Not Found"),
    }
}

fn write_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}
