//! LLM Manager: a tray program that owns llama-swap and keeps the GPU free while a game runs.
//! Started without arguments it opens its window; `--tray` (used at logon) does not. `--root DIR` is the folder with
//! server.json, by default the folder of the program. `--client` (from the shortcuts of a client) shows the state of
//! another computer. Without either and without a server.json it asks what this computer is: see setup.rs.
//!
//! On macOS it is the laptop's side: the same window under an icon in the menu bar, with the state of the desktop.
#![windows_subsystem = "windows"]

mod answer;
mod chat;
mod client;
mod core;
mod files;
mod history;
mod inbox;
mod media;
#[cfg_attr(target_os = "macos", path = "mac.rs")]
#[cfg_attr(windows, path = "win_laptop.rs")]
#[cfg_attr(not(any(windows, target_os = "macos")), path = "other_laptop.rs")]
mod laptop;
mod picture;
mod setup;
mod sync;
mod swap;
mod watcher;
#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "other.rs")]
mod win;

#[cfg(target_os = "macos")]
use laptop as shell;
#[cfg(not(target_os = "macos"))]
use win as shell;

use slint::{CloseRequestResponse, Color, ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
use slint::{Timer, TimerMode};
use chat::{Chat, Source};
use std::cell::RefCell;
use std::error::Error;
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use setup::Role;
use std::time::{Duration, Instant};
use watcher::{Command, State, View, Watcher};

slint::include_modules!();

const BACKGROUND: (u8, u8, u8) = (0x0B, 0x12, 0x20);
const TITLE: (u8, u8, u8) = (0xA9, 0xB7, 0xCA);

struct Ui {
    commands: Sender<Command>,
    tray: Icon,
    /// Exists only while it is open: closing it frees everything but the watcher.
    window: Option<MainWindow>,
    view: Option<View>,
    /// What the tray shows; it falls behind while its menu is open.
    tray_view: Option<View>,
    retry: Timer,
    /// Since when the question about a laptop is shown.
    asked: Option<Instant>,
    chat: Chat,
    chat_window: Option<ChatWindow>,
    /// Where the chat was when it was closed.
    chat_place: Option<(slint::PhysicalPosition, slint::PhysicalSize)>,
}

enum Icon {
    Tray(Tray),
    #[cfg_attr(windows, allow(dead_code))]
    MenuBar(MenuBarIcon),
}

thread_local!(static UI: RefCell<Option<Ui>> = const { RefCell::new(None) });

/// Runs on the thread of the window, whatever thread asks.
fn with_ui(action: impl FnOnce(&mut Ui) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || UI.with_borrow_mut(|ui| ui.as_mut().map(action)).unwrap_or_default());
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let has = |name: &str| args.iter().any(|a| a == name);
    let given = args.iter().position(|a| a == "--root").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let tray_only = has("--tray");
    let result = if cfg!(target_os = "macos") || (cfg!(not(windows)) && has("--client")) {
        #[cfg(not(windows))]
        let result = run_client(tray_only);
        #[cfg(windows)]
        let result = Ok(());
        result
    } else if has("--client") {
        run(Some(Role::Client), PathBuf::new(), tray_only)
    } else {
        let own = given.clone().or_else(|| Some(std::env::current_exe().ok()?.parent()?.to_path_buf())).unwrap_or_default();
        if given.is_some() || own.join("server.json").exists() {
            run(Some(Role::Server(own.clone())), own, tray_only)
        } else {
            let root = PathBuf::from(format!(r"{}\llm", std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into())));
            // A copy from a download folder, started where everything is installed.
            let installed = root.join("llm-manager.exe");
            if installed.exists() && root.join("server.json").exists() {
                std::process::Command::new(installed).spawn().map(drop).map_err(Into::into)
            } else {
                run(None, root, false)
            }
        }
    };
    if let Err(e) = result {
        win::show_error(&format!("LLM Manager не запустился: {e}"));
        std::process::exit(1);
    }
}

/// `role`: None asks the user.
fn run(role: Option<Role>, root: PathBuf, tray_only: bool) -> Result<(), Box<dyn Error>> {
    if !win::single_instance(|| with_ui(Ui::open))? {
        return Ok(()); // the one that already runs opens its window
    }
    if let Some(Role::Server(root)) = &role {
        for folder in ["run", "logs"] {
            std::fs::create_dir_all(root.join(folder))?;
        }
    }
    let log_root = root.clone();
    std::panic::set_hook(Box::new(move |info| watcher::log_event(&log_root, &format!("panic: {info}"))));
    slint::BackendSelector::new().backend_name("winit".into()).renderer_name("software".into()).select()?;

    let (commands, received) = channel();
    let tray = Tray::new()?;
    tray.set_state_icon(dot(state_color(State::Free)));
    tray.set_hint("LLM Manager".into());
    tray.set_server(matches!(role, Some(Role::Server(_))));
    let send = |command: fn() -> Command| {
        let commands = commands.clone();
        move || drop(commands.send(command()))
    };
    tray.on_open(|| with_ui(Ui::open));
    tray.on_chat(|| with_ui(Ui::open_chat));
    tray.on_mark_not_game(send(|| Command::MarkNotGame));
    tray.on_quit(send(|| Command::Quit));
    let marks = commands.clone();
    tray.on_mark_game(move |path| drop(marks.send(Command::MarkGame(path.into()))));
    let logs = root.join("logs");
    tray.on_open_logs(move || drop(std::process::Command::new("explorer").arg(&logs).spawn()));
    tray.show()?;
    let mut ui = Ui::new(commands, Icon::Tray(tray));
    ui.chat.source = match &role {
        Some(Role::Server(root)) => Some(Source::Server(root.clone())),
        Some(Role::Client) => Some(Source::Client),
        _ => None,
    };
    UI.set(Some(ui));

    let watcher = std::thread::spawn(move || {
        let publish = |view| with_ui(|ui| ui.show_view(view));
        let asked = role.is_none();
        match role.unwrap_or_else(|| setup::choose(&root, &received, &publish)) {
            Role::Server(root) => {
                let own = root.clone();
                with_ui(|ui| ui.set_server(own));
                Watcher::new(root, asked).run(received, publish);
            }
            Role::Client => {
                with_ui(|ui| ui.chat.source = Some(Source::Client));
                let harness = laptop::harness();
                let refreshed = files::refresh(&harness).and_then(|new| if new { win::install_client(harness.parent().unwrap()) } else { Ok(()) });
                if let Err(e) = refreshed {
                    client::log(&format!("could not refresh the installation: {e}"));
                }
                client::Client::new(asked).run(received, publish);
            }
            Role::None => {}
        }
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

/// The laptop's side.
#[cfg(not(windows))]
fn run_client(tray_only: bool) -> Result<(), Box<dyn Error>> {
    laptop::prepare_windows(slint::BackendSelector::new().backend_name("winit".into()).renderer_name("software".into())).select()?;
    let (commands, received) = channel();
    laptop::place_icon();
    let icon = MenuBarIcon::new()?;
    icon.set_state_icon(chip(state_color(State::Free)));
    icon.set_hint("LLM Manager".into());
    icon.on_open(|| with_ui(Ui::toggle));
    icon.show()?;
    let mut ui = Ui::new(commands, Icon::MenuBar(icon));
    ui.chat.source = Some(Source::Client);
    UI.set(Some(ui));
    laptop::allow_notifications();
    laptop::refresh_at_login();
    laptop::listen_to_keys();
    let first = client::home().join("app.json");
    if !first.exists() {
        let _ = std::fs::create_dir_all(client::home()).and_then(|()| std::fs::write(first, "{}\n"));
        laptop::set_at_login(true);
    }
    let watcher = std::thread::spawn(move || {
        client::Client::new(false).run(received, |view| with_ui(|ui| ui.show_view(view)));
        let _ = slint::quit_event_loop();
    });
    if !tray_only || !client::Client::configured() {
        with_ui(Ui::open);
    }
    // Opening the application again opens its window, also where the notch or another program hides the icon.
    Timer::single_shot(Duration::ZERO, || laptop::on_reopen(|| with_ui(Ui::open)));
    Timer::single_shot(Duration::from_secs(3), laptop::log_icon);
    slint::run_event_loop_until_quit()?;
    UI.set(None);
    let _ = watcher.join();
    Ok(())
}

impl Ui {
    fn new(commands: Sender<Command>, tray: Icon) -> Self {
        Self {
            commands,
            tray,
            window: None,
            view: None,
            tray_view: None,
            retry: Timer::default(),
            asked: None,
            chat: Chat::new(history::History::new(client::home().join("chats"))),
            chat_window: None,
            chat_place: None,
        }
    }

    fn set_server(&mut self, root: PathBuf) {
        self.chat.source = Some(Source::Server(root));
        if let Icon::Tray(tray) = &self.tray {
            tray.set_server(true);
        }
    }

    /// A click on the icon in the menu bar: puts the window away, unless another program covers it.
    #[cfg(not(windows))]
    fn toggle(&mut self) {
        if self.window.as_ref().and_then(handle).is_some_and(laptop::in_front) { self.close() } else { self.open() }
    }

    fn close(&mut self) {
        if let Some(window) = self.window.take() {
            let _ = window.hide(); // a shown window keeps itself alive
            self.tell_open();
        }
    }

    fn open(&mut self) {
        if self.window.is_none() {
            match self.create_window() {
                Ok(window) => self.window = Some(window),
                Err(e) => return win::show_error(&format!("Окно не открылось: {e}")),
            }
            self.tell_open();
        }
        if let Some(handle) = self.window.as_ref().and_then(handle) {
            shell::bring_to_front(handle);
        }
    }

    /// The state is read more often while somebody looks at it.
    fn tell_open(&self) {
        let _ = self.commands.send(Command::WindowOpen(self.window.is_some() || self.chat_window.is_some()));
    }

    /// Is there a model to talk to?
    fn can_chat(&self) -> bool {
        let installing = self.view.as_ref().is_none_or(|v| !v.choices.is_empty() || v.progress.is_some());
        !installing && self.chat.source.as_ref().is_some_and(|s| s.model().is_some())
    }

    fn open_chat(&mut self) {
        if self.chat_window.is_none() {
            match self.create_chat() {
                Ok(window) => self.chat_window = Some(window),
                Err(e) => return win::show_error(&format!("Окно не открылось: {e}")),
            }
            self.tell_open();
        }
        if let Some(handle) = self.chat_window.as_ref().and_then(handle) {
            shell::bring_to_front(handle);
        }
    }

    fn create_chat(&self) -> Result<ChatWindow, slint::PlatformError> {
        #[cfg(not(windows))]
        laptop::next_window(laptop::CHAT);
        let window = ChatWindow::new()?;
        let name = self.chat.source.as_ref().and_then(Source::model).unwrap_or_default();
        window.set_model(chat::short_name(&name).into());
        window.set_rows(ModelRc::from(self.chat.rows.clone()));
        window.set_busy(self.chat.busy());
        window.set_pictures(model(self.chat.draft()));
        fill_settings(&window, self.chat.settings);
        if let Some(view) = &self.view {
            fill_chat(&window, view);
        }
        #[cfg(not(windows))]
        if matches!(self.tray, Icon::MenuBar(_)) {
            window.set_font("".into());
            window.set_code_font("Menlo".into());
        }
        window.on_send(|text| {
            with_ui(move |ui| {
                ui.chat.send(&text);
                ui.update_chat(true);
                ui.chat_window.iter().for_each(|w| w.set_draft("".into()));
            })
        });
        window.on_paste_pictures(|| {
            let Some(pictures) = picture::clipboard() else { return false };
            with_ui(move |ui| ui.attach(pictures));
            true
        });
        window.window().on_winit_window_event(|_, event| {
            if let WindowEvent::DroppedFile(path) = event {
                let picture = picture::Picture::file(path);
                with_ui(move |ui| ui.attach(vec![picture]));
            }
            EventResult::Propagate
        });
        window.on_remove_picture(|index| {
            with_ui(move |ui| {
                ui.chat.detach(index as usize);
                ui.update_chat(false);
            })
        });
        window.on_stop(|| {
            with_ui(|ui| {
                let question = ui.chat.stop();
                ui.update_chat(false);
                // Not answered yet: it can be changed and sent again.
                if let (Some(question), Some(window)) = (question, &ui.chat_window)
                    && window.get_draft().is_empty()
                {
                    window.set_draft(question.into());
                }
            })
        });
        window.on_retry(|| {
            with_ui(|ui| {
                ui.chat.retry();
                ui.update_chat(true);
            })
        });
        window.on_clear(|| {
            with_ui(|ui| {
                ui.chat.clear();
                ui.update_chat(true);
            })
        });
        window.on_change_thinking(|| with_ui(|ui| ui.change_chat(|s| s.thinking = !s.thinking)));
        window.on_change_web(|| with_ui(|ui| ui.change_chat(|s| s.web = !s.web)));
        window.on_read_history(|| with_ui(|ui| ui.show_history()));
        window.on_open_conversation(|id| {
            with_ui(move |ui| {
                id.parse().into_iter().for_each(|id| ui.chat.open(id));
                ui.update_chat(true);
            })
        });
        window.on_delete_conversation(|id| {
            with_ui(move |ui| {
                id.parse().into_iter().for_each(|id| ui.chat.delete(id));
                ui.show_history();
                ui.update_chat(false);
            })
        });
        window.on_open_link(|url| {
            if url.starts_with("https://") || url.starts_with("http://") {
                laptop::open(&url);
            }
        });
        window.on_open_file(|file| laptop::open_file(file.as_str().into()));
        window.on_fetch_file(|file| {
            with_ui(move |ui| {
                ui.chat.fetch(&file);
                ui.update_chat(false);
            })
        });
        window.on_save_file(|file| save_copy(file.as_str().into()));
        window.window().on_close_requested(|| {
            with_ui(Ui::close_chat);
            CloseRequestResponse::HideWindow
        });
        if let Some((position, size)) = self.chat_place {
            window.window().set_position(position);
            window.window().set_size(size);
        } else {
            // The preferred size in chat.slint, to the left of the main window.
            #[cfg(windows)]
            if let Some((x, y)) = win::first_place(560.0 + 416.0, 680.0) {
                window.window().set_position(slint::PhysicalPosition::new(x, y));
            }
        }
        #[cfg(not(windows))]
        if let Some(size) = laptop::last_size(laptop::CHAT) {
            window.window().set_size(size);
        }
        window.show()?;
        window.invoke_show_end();
        Timer::single_shot(Duration::ZERO, || with_ui(|ui| ui.dress_chat(50)));
        Ok(window)
    }

    fn close_chat(&mut self) {
        if let Some(window) = self.chat_window.take() {
            if cfg!(windows) && !window.window().is_maximized() && !window.window().is_minimized() {
                self.chat_place = Some((window.window().position(), window.window().size()));
            }
            let _ = window.hide();
            self.tell_open();
        }
    }

    fn dress_chat(&mut self, attempts: u32) {
        let Some(window) = &self.chat_window else { return };
        if let Some(handle) = handle(window) {
            shell::dress_chat(handle, BACKGROUND, TITLE);
            shell::bring_to_front(handle);
        } else if attempts > 0 {
            Timer::single_shot(Duration::from_millis(20), move || with_ui(move |ui| ui.dress_chat(attempts - 1)));
        }
    }

    fn attach(&mut self, pictures: Vec<Result<picture::Picture, String>>) {
        self.chat.attach(pictures);
        self.update_chat(true);
    }

    fn chat_event(&mut self, id: u64, event: chat::Event) {
        self.chat.event(id, event);
        self.update_chat(false);
    }

    /// From the next question on.
    fn change_chat(&mut self, change: impl FnOnce(&mut answer::Settings)) {
        change(&mut self.chat.settings);
        self.chat.settings.save();
        if let Some(window) = &self.chat_window {
            fill_settings(window, self.chat.settings);
        }
    }

    /// Another computer has changed the conversations.
    fn chats_changed(&mut self) {
        self.chat.refresh();
        self.show_history();
        self.update_chat(false);
    }

    fn show_history(&self) {
        let Some(window) = &self.chat_window else { return };
        let rows = self.chat.list().into_iter().map(|e| HistoryRow { id: e.id.to_string().into(), title: e.title.into(), when: history::ago(e.updated).into() });
        window.set_history(model(rows));
    }

    fn update_chat(&self, show_end: bool) {
        let Some(window) = &self.chat_window else { return };
        window.set_busy(self.chat.busy());
        window.set_pictures(model(self.chat.draft()));
        if show_end {
            window.invoke_show_end();
        }
    }

    fn create_window(&self) -> Result<MainWindow, slint::PlatformError> {
        #[cfg(not(windows))]
        laptop::next_window(laptop::MAIN);
        let window = MainWindow::new()?;
        window.on_chat(|| with_ui(Ui::open_chat));
        window.set_can_chat(self.can_chat());
        if let Some(view) = &self.view {
            fill(&window, view);
        }
        window.on_button_clicked(|| with_ui(|ui| ui.press(true)));
        window.on_second_button_clicked(|| with_ui(|ui| ui.press(false)));
        let commands = self.commands.clone();
        window.on_choose(move |i| drop(commands.send(Command::Choose(i as usize))));
        window.window().on_close_requested(|| {
            with_ui(Ui::close);
            CloseRequestResponse::HideWindow
        });
        #[cfg(not(windows))]
        if matches!(self.tray, Icon::MenuBar(_)) {
            window.set_laptop(true);
            window.set_font("".into());
            window.set_at_login(laptop::at_login());
            window.on_toggle_at_login(|| {
                laptop::set_at_login(!laptop::at_login());
                with_ui(|ui| ui.window.iter().for_each(|w| w.set_at_login(laptop::at_login())));
            });
            let commands = self.commands.clone();
            window.on_quit(move || drop(commands.send(Command::Quit)));
        }
        #[cfg(windows)]
        // The preferred size in app.slint.
        if let Some((x, y)) = win::first_place(400.0, window.get_content_height()) {
            window.window().set_position(slint::PhysicalPosition::new(x, y));
        }
        window.show()?;
        Timer::single_shot(Duration::ZERO, || with_ui(|ui| ui.dress(50)));
        Ok(window)
    }

    /// The system window appears some turns of the event loop after `show`.
    fn dress(&mut self, attempts: u32) {
        let Some(window) = &self.window else { return };
        if let Some(handle) = handle(window) {
            shell::dress(handle, BACKGROUND, TITLE);
            shell::bring_to_front(handle);
        } else if attempts > 0 {
            Timer::single_shot(Duration::from_millis(20), move || with_ui(move |ui| ui.dress(attempts - 1)));
        }
    }

    /// One of the two buttons.
    fn press(&mut self, main: bool) {
        let Some(view) = &self.view else { return };
        let command = match &view.pairing {
            // The question may have replaced another button just before the click.
            Some(_) if self.asked.is_none_or(|at| at.elapsed() < Duration::from_secs(1)) => return,
            Some((_, code)) => Command::Pair(code.clone(), main),
            None if main => Command::MainButton,
            None => Command::SecondButton,
        };
        let _ = self.commands.send(command);
    }

    fn show_view(&mut self, view: View) {
        let asks = view.pairing.is_some();
        if asks && self.view.as_ref().is_none_or(|old| old.pairing != view.pairing) {
            self.asked = Some(Instant::now());
            self.view = Some(view.clone());
            self.open();
        }
        if let Some(window) = &self.window {
            fill(window, &view);
        }
        if let Some(window) = &self.chat_window {
            fill_chat(window, &view);
        }
        self.chat.set_state(view.state);
        self.update_chat(false);
        self.view = Some(view);
        let can_chat = self.can_chat();
        if let Some(window) = &self.window {
            window.set_can_chat(can_chat);
        }
        if let Icon::Tray(tray) = &self.tray
            && tray.get_can_chat() != can_chat
            && !win::menu_open()
        {
            tray.set_can_chat(can_chat);
        }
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
            match &self.tray {
                Icon::Tray(tray) => {
                    tray.set_state_icon(dot(state_color(view.state)));
                    tray.set_in_game(view.state == State::Game);
                }
                Icon::MenuBar(icon) => icon.set_state_icon(chip(state_color(view.state))),
            }
        }
        if old.map(|o| &o.title) != Some(&view.title) {
            let hint = format!("LLM Manager: {}", view.title).into();
            match &self.tray {
                Icon::Tray(tray) => tray.set_hint(hint),
                Icon::MenuBar(icon) => icon.set_hint(hint),
            }
        }
        if let Icon::Tray(tray) = &self.tray
            && old.map(|o| &o.programs) != Some(&view.programs)
        {
            let program = |path: &String| Program { name: core::program_name(path).into(), path: path.into() };
            tray.set_programs(model(view.programs.iter().map(program)));
        }
        self.tray_view = self.view.clone();
    }
}

/// Puts a copy of a file from the chat into the downloads and shows it there.
fn save_copy(file: PathBuf) {
    std::thread::spawn(move || {
        let target = client::user_home().join("Downloads");
        let copy = media::copy_name(&file).map(|name| target.join(name)).filter(|copy| copy.exists() || std::fs::copy(&file, copy).is_ok());
        laptop::show_file(&copy.unwrap_or(file));
    });
}

fn fill_settings(window: &ChatWindow, settings: answer::Settings) {
    window.set_thinking(settings.thinking);
    window.set_web(settings.web);
}

fn fill_chat(window: &ChatWindow, view: &View) {
    let (r, g, b) = state_color(view.state);
    window.set_state_color(Color::from_rgb_u8(r, g, b));
    window.set_state_title(view.title.as_str().into());
}

fn fill(window: &MainWindow, view: &View) {
    if let Some((name, code)) = &view.pairing {
        window.set_state_color(Color::from_rgb_u8(0x22, 0xC5, 0x5E));
        window.set_status_title(format!("Подключить {name}?").into());
        window.set_status_text(format!("Он сможет пользоваться моделями и видеть очередь задач.\nКод на нём должен быть {code}.").into());
        window.set_button_text("Подключить".into());
        window.set_second_button_text("Отклонить".into());
        window.set_paused(true);
        window.set_tasks(ModelRc::default());
        window.set_choices(ModelRc::default());
        window.set_progress(-1.0);
        return;
    }
    window.set_second_button_text(view.second_button.as_str().into());
    let choice = |c: &watcher::Choice| Choice { title: c.title.as_str().into(), text: c.text.as_str().into(), hint: c.hint.as_str().into() };
    window.set_choices(model(view.choices.iter().map(choice)));
    window.set_selected(view.selected as i32);
    window.set_progress(view.progress.map_or(-1.0, |p| p as f32 / 100.0));
    let (r, g, b) = state_color(view.state);
    window.set_state_color(Color::from_rgb_u8(r, g, b));
    window.set_status_title(view.title.as_str().into());
    window.set_status_text(view.text.as_str().into());
    window.set_button_text(view.button.as_str().into());
    window.set_paused(view.state == State::Paused);
    window.set_note(view.note.as_str().into());
    window.set_list_title(view.list_title.as_str().into());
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
fn dot(color: (u8, u8, u8)) -> Image {
    draw(|x, y| (color, 12.5 - x.hypot(y)))
}

/// The icon in the menu bar: the dot in a frame, grey enough for a light and a dark bar.
fn chip(color: (u8, u8, u8)) -> Image {
    draw(|x, y| {
        let (dx, dy) = ((x.abs() - 8.0).max(0.0), (y.abs() - 8.0).max(0.0));
        let frame = 1.3 - (dx.hypot(dy) - 5.0 + (x.abs().max(y.abs()) - 8.0).min(0.0)).abs();
        let dot = 6.5 - x.hypot(y);
        if dot > frame { (color, dot) } else { ((0x8E, 0x8E, 0x93), frame) }
    })
}

/// `pixel` gets the distance from the centre and gives a colour and how far inside the shape it is.
fn draw(pixel: impl Fn(f32, f32) -> ((u8, u8, u8), f32)) -> Image {
    const SIZE: u32 = 32;
    let mut pixels = SharedPixelBuffer::<Rgba8Pixel>::new(SIZE, SIZE);
    for (i, target) in pixels.make_mut_slice().iter_mut().enumerate() {
        let from_centre = |v: u32| v as f32 + 0.5 - SIZE as f32 / 2.0;
        let ((r, g, b), inside) = pixel(from_centre(i as u32 % SIZE), from_centre(i as u32 / SIZE));
        *target = Rgba8Pixel { r, g, b, a: (inside.clamp(0.0, 1.0) * 255.0) as u8 };
    }
    Image::from_rgba8(pixels)
}

#[cfg(windows)]
fn handle(window: &impl ComponentHandle) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window().window_handle().window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn handle(window: &impl ComponentHandle) -> Option<isize> {
    use slint::winit_030::{WinitWindowAccessor, winit::raw_window_handle::HasWindowHandle, winit::raw_window_handle::RawWindowHandle};
    window.window().with_winit_window(|w| match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::AppKit(handle) => Some(handle.ns_view.as_ptr() as isize),
        _ => None,
    })?
}

#[cfg(not(any(windows, target_os = "macos")))]
fn handle(_window: &impl ComponentHandle) -> Option<isize> {
    None
}
