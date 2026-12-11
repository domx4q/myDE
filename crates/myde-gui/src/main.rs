//! myde-gui (Spec 11.3): myDE in its own window. The same App and render as in the terminal,
//! drawn as a cell grid; keys and mouse arrive as the crossterm events the app knows.

mod deco;
mod grid;
mod keys;
mod lines;
mod paint;

use grid::GridBackend;
use myde::app::{App, Options};
use myde::runtime::{guarded, install_panic_hook};
use myde_core::paths;
use myde_tui::shapes::{self, Shape};
use paint::Painter;
use ratatui::Terminal;
use ratatui::crossterm::event::Event;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalPosition;
use winit::event::{MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState};
use winit::window::{Window, WindowId};

/// How often the app ticks without input (autosave, journal sync, server timeouts).
const TICK: Duration = Duration::from_millis(100);

const HELP: &str = "myde-gui – myDE im eigenen Fenster

Aufruf: myde-gui [DATEI…]
       myde-gui -- DATEI…   auch Dateien, deren Name mit - beginnt
       myde-gui --version
Schrift: MYDE_GUI_FONT=/pfad/schrift.ttf, Größe: MYDE_GUI_SIZE=18 (Pixel bei 100 % Skalierung)
         oder in config.toml: [gui] font = \"…\", size = 18
";

struct View {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    /// Size the surface was last resized to (asking the window can fail once it is gone).
    size: (u32, u32),
}

struct Gui {
    app: App,
    term: Terminal<GridBackend>,
    painter: Painter,
    /// Font file and size in logical pixels; the painter uses them times the display scale.
    font: Vec<u8>,
    px: f32,
    view: Option<View>,
    mods: ModifiersState,
    pointer: (u16, u16),
    held: Option<MouseButton>,
    /// Wheel movement below one line, kept for the next wheel event.
    wheel: f64,
    stop: Arc<AtomicBool>,
    error: Option<String>,
    /// When the app ticks next (autosave, journal sync), also during continuous input.
    next_tick: Instant,
    /// Where the last frame put dialogs, popups, tabs, fields and selected rows (Spec 11.3a).
    shapes: Vec<Shape>,
}

impl Gui {
    fn cell_at(&self, p: PhysicalPosition<f64>) -> (u16, u16) {
        let g = self.term.backend();
        let col = (p.x.max(0.0) as usize / self.painter.cell_w).min(usize::from(g.cols) - 1);
        let row = (p.y.max(0.0) as usize / self.painter.cell_h).min(usize::from(g.rows) - 1);
        (col as u16, row as u16)
    }

    fn send(&mut self, ev: Event) {
        guarded(&mut self.app, |a| a.handle_event(ev));
        guarded(&mut self.app, App::after_event);
        self.redraw();
    }

    fn redraw(&self) {
        if let Some(v) = &self.view {
            v.window.request_redraw();
        }
    }

    /// HiDPI: the font follows the display scale (200 % → twice the pixels).
    fn rescale(&mut self, scale: f64) {
        if let Ok(p) = Painter::new(&self.font, self.px * scale as f32) {
            self.painter = p;
        }
        if let Some(size) = self.view.as_ref().map(|v| v.window.inner_size()) {
            self.resize(size.width, size.height);
        }
    }

    fn resize(&mut self, w: u32, h: u32) {
        let (cols, rows) = self.painter.grid_size(w, h);
        grid::resize_term(&mut self.term, cols, rows);
        if let Some(v) = &mut self.view {
            if let (Some(nw), Some(nh)) = (NonZeroU32::new(w), NonZeroU32::new(h)) {
                if v.surface.resize(nw, nh).is_ok() {
                    v.size = (w, h);
                }
            }
        }
        self.redraw();
    }

    /// Lays the app out on the grid; true when the window has to be painted again.
    fn layout(&mut self) -> bool {
        let Gui { app, term, .. } = self;
        let drawn =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| term.draw(|f| app.render_safe(f)).map(|_| ())));
        if drawn.is_err() {
            self.app.set_error("Darstellungsfehler – Details im crash.log");
            let _ = self.term.clear();
        }
        // Equal cells with moved shapes (a dialog over the same text) still need a new picture.
        let shapes = shapes::take();
        if shapes != self.shapes {
            self.shapes = shapes;
            self.term.backend_mut().dirty = true;
        }
        self.term.backend().dirty
    }

    /// Autosave, journal sync, server timeouts; repaints only what changed.
    fn tick(&mut self) {
        guarded(&mut self.app, |a| {
            a.isolate(myde::health::Part::Lsp, App::poll_lsp);
        });
        guarded(&mut self.app, |a| a.tick(Instant::now()));
        guarded(&mut self.app, App::after_event);
        if self.layout() {
            self.redraw();
        }
    }

    fn paint(&mut self) {
        self.layout();
        let Some(v) = &mut self.view else { return };
        let (w, h) = (v.size.0 as usize, v.size.1 as usize);
        if w == 0 || h == 0 {
            return;
        }
        let painter = &mut self.painter;
        painter.set_theme(&self.app.theme);
        let grid = self.term.backend();
        let shapes = &self.shapes;
        let painted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let Ok(mut buf) = v.surface.buffer_mut() else { return false };
            if buf.len() < w * h {
                return false;
            }
            painter.paint(grid, shapes, &mut buf, w, h);
            buf.present().is_ok()
        }));
        match painted {
            Ok(true) => self.term.backend_mut().dirty = false,
            Ok(false) => {}
            Err(_) => self.app.set_error("Zeichenfehler – Details im crash.log"),
        }
    }
}

impl ApplicationHandler<()> for Gui {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.view.is_some() {
            return;
        }
        let (cw, ch) = (self.painter.cell_w as u32, self.painter.cell_h as u32);
        let attrs = Window::default_attributes()
            .with_title("myDE")
            .with_inner_size(winit::dpi::LogicalSize::new(cw * 120, ch * 36));
        let window = match el.create_window(attrs) {
            Ok(w) => Rc::new(w),
            Err(e) => {
                self.error = Some(format!("Fenster lässt sich nicht öffnen: {e}"));
                return el.exit();
            }
        };
        let surface =
            softbuffer::Context::new(window.clone()).and_then(|ctx| softbuffer::Surface::new(&ctx, window.clone()));
        match surface {
            Ok(surface) => {
                let size = window.inner_size();
                let scale = window.scale_factor();
                self.view = Some(View { window, surface, size: (0, 0) });
                if scale == 1.0 {
                    self.resize(size.width, size.height);
                } else {
                    self.rescale(scale);
                }
            }
            Err(e) => {
                self.error = Some(format!("Zeichenfläche lässt sich nicht anlegen: {e}"));
                el.exit();
            }
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, _wake: ()) {
        // Background threads wake once per message (terminal output: once per read); the tick
        // in `about_to_wait` handles all of them after the queue is empty, like the terminal loop.
        self.next_tick = Instant::now();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, ev: WindowEvent) {
        match ev {
            WindowEvent::CloseRequested => {
                // Like Ctrl+Shift+Q: saves; if that fails the window stays with the message.
                guarded(&mut self.app, App::request_quit);
                if self.app.should_exit() {
                    el.exit();
                } else {
                    self.redraw();
                }
            }
            WindowEvent::Resized(size) => self.resize(size.width, size.height),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => self.rescale(scale_factor),
            // Destroyed from outside (window manager, xkill): save what we can and leave.
            WindowEvent::Destroyed => {
                self.app.force_quit();
                el.exit();
            }
            WindowEvent::Focused(false) => {
                // A button released in another window sends no release here.
                self.held = None;
                self.send(Event::FocusLost);
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => {
                let text = event.text.as_deref();
                // Used as a shortcut, a dead key must not change the next letter.
                if matches!(event.logical_key, Key::Dead(_)) && (self.mods.control_key() || self.mods.alt_key()) {
                    if let Some(v) = &self.view {
                        v.window.reset_dead_keys();
                    }
                }
                for k in keys::key_events(&event.logical_key, event.location, event.state, self.mods, text) {
                    self.send(Event::Key(k));
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let cell = self.cell_at(position);
                if cell != self.pointer {
                    self.pointer = cell;
                    if self.held.is_some() {
                        self.send(Event::Mouse(keys::mouse_move(self.held, cell.0, cell.1, self.mods)));
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.held = keys::held_after(self.held, button, state);
                let (c, r) = self.pointer;
                if let Some(m) = keys::mouse_button(button, state, c, r, self.mods) {
                    self.send(Event::Mouse(m));
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let delta = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(y),
                    MouseScrollDelta::PixelDelta(p) => p.y / self.painter.cell_h as f64,
                };
                let lines = keys::wheel_lines(&mut self.wheel, delta);
                let (c, r) = self.pointer;
                for m in keys::wheel(lines, c, r, self.mods) {
                    self.send(Event::Mouse(m));
                }
            }
            WindowEvent::RedrawRequested => self.paint(),
            _ => {}
        }
        if self.app.should_exit() {
            el.exit();
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.stop.load(Ordering::Relaxed) {
            self.app.force_quit();
        }
        if self.app.should_exit() {
            return el.exit();
        }
        // A fixed schedule: continuous input (mouse motion, key repeat) must not delay autosave.
        let now = Instant::now();
        if now >= self.next_tick {
            self.tick();
            self.next_tick = now + TICK;
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.next_tick));
    }
}

/// Wakes the event loop from background threads (language servers, Run, search).
fn waker(proxy: EventLoopProxy<()>) -> myde::app::Waker {
    let proxy = Mutex::new(proxy);
    Arc::new(move || {
        if let Ok(p) = proxy.lock() {
            let _ = p.send_event(());
        }
    })
}

fn main() -> ExitCode {
    // File names need not be UTF-8. `--` ends the options, as in myde.
    let (args, after_dashes) = myde::runtime::split_at_dashes(std::env::args_os().skip(1).collect());
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    // Options as in myde: answered before font and window, never taken for a file name
    // (`--check` would open a new file).
    if matches!(args.first().and_then(|a| a.to_str()), Some("--version" | "-V")) {
        println!(
            "myde-gui {}\nCopyright (C) 2026 {}\n\
             Lizenz: GPL-3.0-or-later – freie Software ohne jede Gewähr (LICENSE, Quellcode beiliegend)\n\
             Quellcode und Fehler melden: {}",
            env!("CARGO_PKG_VERSION"),
            env!("CARGO_PKG_AUTHORS"),
            env!("CARGO_PKG_REPOSITORY")
        );
        return ExitCode::SUCCESS;
    }
    if let Some(a) = args.iter().find(|a| a.as_encoded_bytes().starts_with(b"--")) {
        eprint!(
            "Unbekannte Option {} (myde-gui kennt nur Dateien, --help und --version)\n\n{HELP}",
            a.to_string_lossy()
        );
        return ExitCode::FAILURE;
    }
    let files = match myde::runtime::files_to_open(args, after_dashes) {
        Ok(files) => files,
        Err(e) => {
            eprintln!("myde-gui: {e}");
            return ExitCode::FAILURE;
        }
    };
    // Font and size: MYDE_GUI_FONT / MYDE_GUI_SIZE, else [gui] of config.toml, else built in.
    let config_dir = paths::config_dir();
    let gui_cfg = myde::config::Config::load(&config_dir).0.gui;
    let px = std::env::var("MYDE_GUI_SIZE")
        .ok()
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|s| !s.is_nan())
        .or(gui_cfg.font_size())
        .unwrap_or(16.0)
        .clamp(*myde::config::GUI_SIZES.start() as f32, *myde::config::GUI_SIZES.end() as f32);
    let chosen = [
        ("MYDE_GUI_FONT", std::env::var_os("MYDE_GUI_FONT").filter(|f| !f.is_empty()).map(PathBuf::from)),
        ("config.toml [gui] font", gui_cfg.font_file(&config_dir)),
    ];
    let (font, painter, font_notes) = match paint::load_font(&chosen, px) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("myde-gui: {e}");
            return ExitCode::FAILURE;
        }
    };
    for n in &font_notes {
        eprintln!("myde-gui: {n}");
    }
    let event_loop = match EventLoop::<()>::with_user_event().build() {
        Ok(el) => el,
        Err(e) => {
            eprintln!("myde-gui: keine grafische Sitzung ({e}) – im Terminal: myde");
            return ExitCode::FAILURE;
        }
    };
    shapes::enable();
    let mut app = App::new(Options { files, state_dir: paths::state_dir(), config_dir, system_clipboard: true });
    // A config.toml mistake already in the status bar stays there (it names the font too).
    if app.status().is_none() && !font_notes.is_empty() {
        app.set_error(font_notes.join("; "));
    }
    install_panic_hook(app.crash_log.clone());
    let wake = waker(event_loop.create_proxy());
    app.lsp.set_waker(wake.clone());
    app.waker = Some(wake);
    app.graphics = false;
    let stop = Arc::new(AtomicBool::new(false));
    // Ctrl+C in the terminal that started the window saves too.
    for sig in [
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGHUP,
        signal_hook::consts::SIGINT,
        signal_hook::consts::SIGQUIT,
    ] {
        let _ = signal_hook::flag::register(sig, Arc::clone(&stop));
    }
    // GridBackend never fails; ratatui 0.29 still types it as io::Result.
    let term = Terminal::new(GridBackend::new(80, 24)).expect("GridBackend");
    let mut gui = Gui {
        app,
        term,
        painter,
        font,
        px,
        view: None,
        mods: ModifiersState::empty(),
        pointer: (0, 0),
        held: None,
        wheel: 0.0,
        stop,
        error: None,
        next_tick: Instant::now(),
        shapes: Vec::new(),
    };
    // A panic outside the guarded handlers (inside winit) still ends with everything saved.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| event_loop.run_app(&mut gui)));
    // Whatever ended the loop: nothing unsaved stays behind.
    if !gui.app.should_exit() {
        gui.app.force_quit();
    }
    myde::cleanup_media();
    if let Some(e) = gui.error {
        eprintln!("myde-gui: {e}");
        return ExitCode::FAILURE;
    }
    match result {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            eprintln!("myde-gui: {e}");
            return ExitCode::FAILURE;
        }
        Err(_) => {
            eprintln!("myde-gui: interner Fehler – alles gespeichert, Details in {}", gui.app.crash_log.display());
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod qa7_tests {
    use super::*;
    use myde::health::{Part, RenderFault};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    /// A window-less Gui on a fresh project; `None` without any font on this machine.
    fn gui(name: &str) -> Option<(PathBuf, Gui)> {
        let (font, painter, _) = paint::load_font(&[], 16.0).ok()?;
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-gui-qa7-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(d.join("config")).unwrap();
        std::fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
        std::fs::write(d.join("a.c"), "int main() {}\n").unwrap();
        let app = App::new(Options {
            files: vec![d.join("a.c")],
            state_dir: d.join("state"),
            config_dir: d.join("config"),
            system_clipboard: false,
        });
        let gui = Gui {
            app,
            term: Terminal::new(GridBackend::new(80, 24)).unwrap(),
            painter,
            font,
            px: 16.0,
            view: None,
            mods: ModifiersState::empty(),
            pointer: (0, 0),
            held: None,
            wheel: 0.0,
            stop: Arc::new(AtomicBool::new(false)),
            error: None,
            next_tick: Instant::now(),
            shapes: Vec::new(),
        };
        Some((d, gui))
    }

    fn row(g: &Gui, y: u16) -> String {
        let grid = g.term.backend();
        (0..grid.cols).filter_map(|x| grid.cell(x, y)).map(|c| c.symbol()).collect::<String>().trim_end().to_string()
    }

    #[test]
    fn the_window_keeps_working_through_a_failing_part_and_a_broken_render() {
        let Some((d, mut g)) = gui("softfail") else { return };
        // A part that fails in the window's tick is reset; the tick goes on.
        g.app.health.inject(Part::Lsp, 1);
        g.tick();
        assert!(g.app.status().unwrap_or_default().starts_with("Sprachserver: interner Fehler"));
        // Every frame panics: after the second one the emergency screen is on the grid.
        g.app.health.inject_render(Some(RenderFault::Frames(u32::MAX)));
        g.tick();
        g.tick();
        assert!(g.app.health.emergency());
        assert_eq!(row(&g, 0), "myDE: Darstellungsfehler.");
        // Saving and quitting stay reachable.
        g.send(Event::Key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE)));
        g.send(Event::Key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL)));
        assert_eq!(std::fs::read_to_string(d.join("a.c")).unwrap(), "xint main() {}\n");
        g.tick();
        assert_eq!(row(&g, 0), "myDE: Darstellungsfehler.");
        g.send(Event::Key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL | KeyModifiers::SHIFT)));
        assert!(g.app.should_exit());
    }
}
