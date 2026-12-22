//! LLM Manager: a tray program that owns llama-swap and keeps the GPU free while a game runs.
//! Started without arguments it opens its window; `--tray` (used at logon) does not. `--root DIR` is the folder with
//! server.json, by default the folder of the program.
#![windows_subsystem = "windows"]

mod core;
mod inbox;
mod swap;
mod watcher;
#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "other.rs")]
mod win;

use slint::{CloseRequestResponse, Color, ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use slint::{Timer, TimerMode};
use std::cell::RefCell;
use std::error::Error;
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;
use watcher::{Command, State, View, Watcher};

slint::include_modules!();

const BACKGROUND: (u8, u8, u8) = (0x0B, 0x12, 0x20);
const TITLE: (u8, u8, u8) = (0xA9, 0xB7, 0xCA);

struct Ui {
    commands: Sender<Command>,
    tray: Tray,
    /// Exists only while it is open: closing it frees everything but the watcher.
    window: Option<MainWindow>,
    view: Option<View>,
    /// What the tray shows; it falls behind while its menu is open.
    tray_view: Option<View>,
    retry: Timer,
}

thread_local!(static UI: RefCell<Option<Ui>> = const { RefCell::new(None) });

/// Runs on the thread of the window, whatever thread asks.
fn with_ui(action: impl FnOnce(&mut Ui) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || UI.with_borrow_mut(|ui| ui.as_mut().map(action)).unwrap_or_default());
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let root = args.iter().position(|a| a == "--root").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let root = root.or_else(|| Some(std::env::current_exe().ok()?.parent()?.to_path_buf())).unwrap_or_default();
    if let Err(e) = run(root, args.iter().any(|a| a == "--tray")) {
        win::show_error(&format!("LLM Manager не запустился: {e}"));
        std::process::exit(1);
    }
}

fn run(root: PathBuf, tray_only: bool) -> Result<(), Box<dyn Error>> {
    if !win::single_instance(|| with_ui(Ui::open))? {
        return Ok(()); // the one that already runs opens its window
    }
    for folder in ["run", "logs"] {
        std::fs::create_dir_all(root.join(folder))?;
    }
    let log_root = root.clone();
    std::panic::set_hook(Box::new(move |info| watcher::log_event(&log_root, &format!("panic: {info}"))));
    slint::BackendSelector::new().backend_name("winit".into()).renderer_name("software".into()).select()?;

    let (commands, received) = channel();
    let tray = Tray::new()?;
    tray.set_state_icon(dot(state_color(State::Free)));
    tray.set_hint("LLM Manager".into());
    let send = |command: fn() -> Command| {
        let commands = commands.clone();
        move || drop(commands.send(command()))
    };
    tray.on_open(|| with_ui(Ui::open));
    tray.on_mark_not_game(send(|| Command::MarkNotGame));
    tray.on_quit(send(|| Command::Quit));
    let marks = commands.clone();
    tray.on_mark_game(move |path| drop(marks.send(Command::MarkGame(path.into()))));
    let logs = root.join("logs");
    tray.on_open_logs(move || drop(std::process::Command::new("explorer").arg(&logs).spawn()));
    tray.show()?;
    UI.set(Some(Ui { commands, tray, window: None, view: None, tray_view: None, retry: Timer::default() }));

    let watcher = std::thread::spawn(move || {
        Watcher::new(root).run(received, |view| with_ui(|ui| ui.show_view(view)));
        let _ = slint::quit_event_loop();
    });
    if !tray_only {
        with_ui(Ui::open);
    }
    slint::run_event_loop_until_quit()?;
    UI.set(None); // drops the sender: the watcher ends too, if it has not yet
    let _ = watcher.join();
    Ok(())
}

impl Ui {
    fn open(&mut self) {
        if self.window.is_none() {
            match self.create_window() {
                Ok(window) => self.window = Some(window),
                Err(e) => return win::show_error(&format!("Окно не открылось: {e}")),
            }
            let _ = self.commands.send(Command::WindowOpen(true));
        }
        if let Some(handle) = self.window.as_ref().and_then(handle) {
            win::bring_to_front(handle);
        }
    }

    fn create_window(&self) -> Result<MainWindow, slint::PlatformError> {
        let window = MainWindow::new()?;
        if let Some(view) = &self.view {
            fill(&window, view);
        }
        let commands = self.commands.clone();
        window.on_button_clicked(move || drop(commands.send(Command::MainButton)));
        window.window().on_close_requested(|| {
            with_ui(|ui| {
                ui.window = None;
                let _ = ui.commands.send(Command::WindowOpen(false));
            });
            CloseRequestResponse::HideWindow
        });
        window.show()?;
        Timer::single_shot(Duration::ZERO, || with_ui(|ui| ui.dress(50)));
        Ok(window)
    }

    /// The system window appears some turns of the event loop after `show`.
    fn dress(&mut self, attempts: u32) {
        let Some(window) = &self.window else { return };
        if let Some(handle) = handle(window) {
            win::dress(handle, BACKGROUND, TITLE);
            win::bring_to_front(handle);
        } else if attempts > 0 {
            Timer::single_shot(Duration::from_millis(20), move || with_ui(move |ui| ui.dress(attempts - 1)));
        }
    }

    fn show_view(&mut self, view: View) {
        if let Some(window) = &self.window {
            fill(window, &view);
        }
        self.view = Some(view);
        self.update_tray();
    }

    fn update_tray(&mut self) {
        let Some(view) = &self.view else { return };
        if win::menu_open() {
            // Its entries must stay where they are until the user has chosen one.
            return self.retry.start(TimerMode::SingleShot, Duration::from_millis(300), || with_ui(Ui::update_tray));
        }
        let old = self.tray_view.as_ref();
        if old.map(|o| o.state) != Some(view.state) {
            self.tray.set_state_icon(dot(state_color(view.state)));
            self.tray.set_in_game(view.state == State::Game);
        }
        if old.map(|o| &o.title) != Some(&view.title) {
            self.tray.set_hint(format!("LLM Manager: {}", view.title).into());
        }
        if old.map(|o| &o.programs) != Some(&view.programs) {
            let program = |path: &String| Program { name: core::program_name(path).into(), path: path.into() };
            self.tray.set_programs(model(view.programs.iter().map(program)));
        }
        self.tray_view = self.view.clone();
    }
}

fn fill(window: &MainWindow, view: &View) {
    let (r, g, b) = state_color(view.state);
    window.set_state_color(Color::from_rgb_u8(r, g, b));
    window.set_status_title(view.title.as_str().into());
    window.set_status_text(view.text.as_str().into());
    window.set_button_text(view.button.into());
    window.set_paused(view.state == State::Paused);
    window.set_note(view.note.into());
    window.set_list_title(view.list_title.into());
    window.set_tasks(model(view.rows.iter().map(|r| TaskRow { name: r.name.as_str().into(), status: r.status.as_str().into() })));
}

fn model<T: Clone + 'static>(items: impl Iterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items.collect::<Vec<_>>()))
}

fn state_color(state: State) -> (u8, u8, u8) {
    match state {
        State::Free => (0x64, 0x74, 0x8B),
        State::Ready => (0x22, 0xC5, 0x5E),
        State::Loading | State::Paused => (0xF5, 0x9E, 0x0B),
        State::Game | State::Cooldown => (0xA7, 0x8B, 0xFA),
        State::Fault => (0xEF, 0x44, 0x44),
    }
}

/// The tray icon: a round dot with smooth edges.
fn dot((r, g, b): (u8, u8, u8)) -> Image {
    const SIZE: u32 = 32;
    let mut pixels = SharedPixelBuffer::<Rgba8Pixel>::new(SIZE, SIZE);
    for (i, pixel) in pixels.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i as u32 % SIZE, i as u32 / SIZE);
        let from_centre = |v: u32| v as f32 + 0.5 - SIZE as f32 / 2.0;
        let alpha = (12.5 - from_centre(x).hypot(from_centre(y))).clamp(0.0, 1.0);
        *pixel = Rgba8Pixel { r, g, b, a: (alpha * 255.0) as u8 };
    }
    Image::from_rgba8(pixels)
}

#[cfg(windows)]
fn handle(window: &MainWindow) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window().window_handle().window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

#[cfg(not(windows))]
fn handle(_window: &MainWindow) -> Option<isize> {
    None
}
