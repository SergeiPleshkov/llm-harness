//! Keeps the GPU free while a game runs. Lives on its own thread, so nothing in the window can delay it.
//!   - Models load on request and unload when idle (llama-swap); nothing is started by hand.
//!   - A game pauses llama-swap: the model is unloaded at once and requests are refused until the game closes.
//!   - Fail safe: llama-swap runs inside this process's job object, so without this watcher no model can load.
//!   - While a game runs only the game's own process is checked: no GPU queries, no list of programs.

use crate::core::{self, Game, GameFolder, Marks, Mode, Phase, Row, Tasks};
use crate::history::History;
use crate::inbox::{Inbox, Post};
use crate::setup::{self, Install, Steps};
use crate::swap::{Job, SwapClient};
use crate::win::{self, OwnedProcess, ProcessWatch, VideoMemory};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// Percent of the 3D engine that makes a full-screen program a game, and for how long.
const SUSPECT_LOAD: f64 = 30.0;
const SUSPECT_TIME: Duration = Duration::from_secs(5);
const SUSPECT_RETRY: Duration = Duration::from_secs(30);
/// After that llama-swap is killed together with the model.
const PAUSE_TIMEOUT: Duration = Duration::from_secs(5);
const START_TIMEOUT: Duration = Duration::from_secs(20);

pub enum Command {
    MainButton,
    SecondButton,
    MarkGame(String),
    MarkNotGame,
    WindowOpen(bool),
    /// A card was clicked.
    Choose(usize),
    /// The answer to the laptop that showed this code.
    Pair(String, bool),
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Free,
    Loading,
    Ready,
    Game,
    Cooldown,
    Paused,
    Fault,
}

/// One of the answers to a question, a card in the window.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub title: String,
    pub text: String,
    pub hint: String,
}

/// Everything the window and the tray show.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub state: State,
    pub title: String,
    pub text: String,
    pub button: String,
    pub second_button: String,
    pub note: String,
    pub list_title: String,
    pub rows: Vec<Row>,
    /// Paths of programs that can be marked as games.
    pub programs: Vec<String>,
    /// A laptop that asks for the key: its name and code.
    pub pairing: Option<(String, String)>,
    pub choices: Vec<Choice>,
    pub selected: usize,
    /// Percent of a download.
    pub progress: Option<u8>,
}

impl State {
    pub const ALL: [(State, &str); 7] = [
        (State::Free, "free"),
        (State::Loading, "loading"),
        (State::Ready, "ready"),
        (State::Game, "game"),
        (State::Cooldown, "cooldown"),
        (State::Paused, "paused"),
        (State::Fault, "fault"),
    ];
}

impl View {
    pub fn new(state: State, title: &str, text: &str, button: &str, note: &str) -> Self {
        Self {
            state,
            title: title.into(),
            text: text.into(),
            button: button.into(),
            second_button: String::new(),
            note: note.into(),
            list_title: String::new(),
            rows: Vec::new(),
            programs: Vec::new(),
            pairing: None,
            choices: Vec::new(),
            selected: 0,
            progress: None,
        }
    }

    /// For the window on a laptop.
    fn to_json(&self) -> String {
        let state = State::ALL.iter().find(|(state, _)| *state == self.state).map(|(_, name)| *name);
        let rows: Vec<_> = self.rows.iter().map(|r| json!([r.name, r.status])).collect();
        json!({ "state": state, "title": self.title, "text": self.text, "button": self.button, "note": self.note, "listTitle": self.list_title, "rows": rows }).to_string()
    }
}

struct Suspect {
    id: u32,
    path: String,
    load: Job<Result<f64, String>>,
}

struct Swap {
    process: OwnedProcess,
    client: SwapClient,
    started: Instant,
    /// Last confirmed "pause" or "resume".
    applied: &'static str,
    request: Option<(&'static str, Job<Result<String, String>>)>,
    models: Vec<Value>,
    inflight: Vec<(String, Instant)>,
    speed: f64,
    speed_request: Option<Job<Result<String, String>>>,
}

pub struct Watcher {
    root: PathBuf,
    mode: Mode,
    marks: Marks,
    folders: Vec<GameFolder>,
    processes: ProcessWatch,
    suspect: Option<Suspect>,
    suspect_retry: HashMap<u32, Instant>,
    cooldown: Duration,
    swap: Option<Swap>,
    fault: Option<String>,
    inbox: Option<Inbox>,
    tasks: Tasks,
    window_open: bool,
    memory: Option<VideoMemory>,
    memory_text: String,
    programs: Vec<String>,
    ticks: u64,
    /// The download of the engine and the model on a new server.
    install: Option<Install>,
    /// A new server: how the installation went, and the first answer of the model.
    installed: Option<Installed>,
}

struct Installed {
    name: String,
    steps: Steps,
    /// None once the model has answered or failed.
    check: Option<Check>,
}

enum Check {
    /// llama-swap is not up yet, or a game runs.
    Wait,
    Asked(Job<Result<String, String>>),
}

impl Watcher {
    /// `window_open`: the window has asked its questions before the watcher started.
    pub fn new(root: PathBuf, window_open: bool) -> Self {
        let saved = root.join("run").join("manager.json");
        let saved = saved.exists().then(|| core::read_json(&saved));
        if let Some(Err(e)) = &saved {
            log_event(&root, &format!("manager.json is unreadable, ignored: {e}"));
        }
        let saved = saved.and_then(Result::ok).unwrap_or_default();
        Self {
            mode: Mode { phase: Phase::Free, manual: saved["paused"] == json!(true) },
            marks: Marks { games: core::strings(&saved["games"]), not_games: core::strings(&saved["notGames"]) },
            root,
            folders: Vec::new(),
            processes: ProcessWatch::default(),
            suspect: None,
            suspect_retry: HashMap::new(),
            cooldown: Duration::from_secs(120), // a game that restarts must not meet a loading model
            swap: None,
            fault: None,
            inbox: None,
            tasks: Tasks::default(),
            window_open,
            memory: None,
            memory_text: String::new(),
            programs: Vec::new(),
            ticks: 0,
            install: None,
            installed: None,
        }
    }

    /// Returns after `Command::Quit`, with llama-swap stopped.
    pub fn run(mut self, commands: Receiver<Command>, publish: impl Fn(View)) {
        if let Err(e) = crate::files::refresh(&self.root.join("harness")) {
            self.log(&format!("could not refresh the scripts: {e}"));
        }
        self.install = Install::resume(&self.root);
        self.read_game_folders();
        // A game may already be running: the models have to wait, but the task list and the timer after the game do not.
        // Problems with the file are shown when llama-swap is about to start.
        if let Ok(cfg) = core::read_config(&self.root) {
            self.apply_settings(&cfg);
        }
        self.log(&format!("started, {} game folders", self.folders.len()));
        let mut shown = None;
        loop {
            // A watcher that cannot tell whether a game runs must not leave models running.
            let result = catch_unwind(AssertUnwindSafe(|| self.tick())).unwrap_or_else(|_| Err("сбой, подробности в журнале".into()));
            if let Err(e) = result {
                self.stop_swap();
                self.set_fault(format!("Сторож остановил модели из-за ошибки: {e}"));
            }
            let view = self.view(Instant::now());
            if let Some(inbox) = &self.inbox {
                inbox.publish(view.to_json());
            }
            if shown.as_ref() != Some(&view) {
                publish(view.clone());
                shown = Some(view);
            }
            let pause = Duration::from_secs(if matches!(self.mode.phase, Phase::Game(_)) { 2 } else { 1 });
            match commands.recv_timeout(pause) {
                Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(command) => self.execute(command),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        self.stop_swap();
        self.log("closed");
    }

    fn tick(&mut self) -> Result<(), String> {
        let now = Instant::now();
        self.ticks += 1;
        if self.ticks % 300 == 0 && self.mode.phase == Phase::Free {
            self.read_game_folders(); // newly installed games
        }
        let before = phase_name(&self.mode.phase);
        let game = self.find_running_game(now)?;
        self.mode.update(game, now, self.cooldown);
        let after = phase_name(&self.mode.phase);
        if before != after {
            let path = if let Phase::Game(g) = &self.mode.phase { format!(" ({})", g.path) } else { String::new() };
            self.log(&format!("mode: {before} -> {after}{path}"));
        }
        self.follow_install();
        self.sync_swap(now);
        self.read_swap_events(now);
        self.check_model();
        for post in self.inbox.iter().flat_map(|i| i.posts.try_iter()).collect::<Vec<_>>() {
            match post {
                Post::Task(task) => self.tasks.post(&task, now),
                Post::Pause(paused) => self.set_manual(paused),
                Post::Retry if self.fault.is_some() => self.execute(Command::MainButton),
                _ => {}
            }
        }
        self.tasks.drop_silent(now);
        self.update_memory();
        if self.ticks % 3 == 1 && self.mode.phase == Phase::Free {
            self.programs = win::windowed_programs();
        }
        Ok(())
    }

    fn execute(&mut self, command: Command) {
        match command {
            Command::MainButton if self.fault.is_some() => {
                if let Some(id) = self.old_server() {
                    win::kill(id);
                }
                self.fault = None;
                self.installed = None;
                self.install = Install::resume(&self.root);
            }
            Command::MainButton if self.installed.is_some() => {
                // Something did not work: once more. What is there already is not downloaded again.
                let repeat = self.installed.take().filter(|i| setup::first_error(&i.steps).is_some());
                if repeat.is_some() {
                    self.stop_swap();
                    self.install = Install::resume(&self.root);
                } else {
                    setup::finish(&self.root);
                }
            }
            Command::MainButton => self.set_manual(!self.mode.manual),
            Command::MarkGame(path) => {
                self.log(&format!("marked as a game: {path}"));
                self.marks.set(&path, true);
                self.save_user();
            }
            Command::MarkNotGame => {
                let Phase::Game(game) = &self.mode.phase else { return };
                let path = game.path.clone();
                self.log(&format!("marked as not a game: {path}"));
                self.marks.set(&path, false);
                self.mode.phase = Phase::Free;
                self.save_user();
            }
            Command::WindowOpen(open) => {
                self.window_open = open;
                self.memory_text.clear();
            }
            Command::Pair(code, accept) => {
                self.log(&format!("a laptop asked for the key: {}", if accept { "accepted" } else { "refused" }));
                if let Some(inbox) = &self.inbox {
                    inbox.answer_pairing(&code, accept);
                }
            }
            // The server works, only something around it does not.
            Command::SecondButton if self.installed.take().is_some() => setup::finish(&self.root),
            Command::SecondButton | Command::Choose(_) | Command::Quit => {}
        }
    }

    fn set_manual(&mut self, paused: bool) {
        if self.mode.manual != paused {
            self.mode.manual = paused;
            self.log(&format!("manual pause: {paused}"));
            self.save_user();
        }
    }

    // --- games ------------------------------------------------------------------------------------------------------

    fn read_game_folders(&mut self) {
        self.folders = win::steam_folder().map(|steam| core::steam_games(&steam)).unwrap_or_default();
        if let Some(data) = std::env::var_os("ProgramData") {
            self.folders.extend(core::epic_games(&Path::new(&data).join(r"Epic\EpicGamesLauncher\Data\Manifests")));
        }
        if let Ok(drive) = std::env::var("SystemDrive") {
            self.folders.extend(core::riot_games(Path::new(&format!(r"{drive}\Riot Games"))));
        }
    }

    fn find_running_game(&mut self, now: Instant) -> Result<Option<Game>, String> {
        if let Phase::Game(game) = &self.mode.phase
            && win::path_of(game.id).as_ref() == Some(&game.path)
        {
            return Ok(Some(game.clone()));
        }
        if let Some(game) = core::find_game(&self.processes.scan()?, &self.folders, &self.marks) {
            self.suspect = None;
            return Ok(Some(game));
        }
        if let Some(suspect) = &self.suspect {
            let Some(load) = suspect.load.poll() else { return Ok(None) };
            let Suspect { id, path, .. } = self.suspect.take().unwrap();
            self.suspect_retry.retain(|_, until| *until > now);
            self.suspect_retry.insert(id, now + SUSPECT_RETRY);
            match load {
                Some(Ok(load)) if load >= SUSPECT_LOAD && win::path_of(id).as_ref() == Some(&path) => {
                    let name = core::program_name(&path).to_owned();
                    return Ok(Some(Game { id, path, name }));
                }
                Some(Err(e)) => self.log(&format!("could not measure the 3D load of {path}: {e}")),
                _ => {}
            }
            return Ok(None);
        }
        if let Some(id) = win::fullscreen_process()
            && self.suspect_retry.get(&id).is_none_or(|until| *until <= now)
            && let Some(path) = win::path_of(id)
            && core::is_fullscreen_suspect(&path, &self.marks)
        {
            self.suspect = Some(Suspect { id, path, load: Job::start(move || win::measure_3d(id, SUSPECT_TIME)) });
        }
        Ok(None)
    }

    // --- a new server -----------------------------------------------------------------------------------------------

    fn follow_install(&mut self) {
        let Some(install) = &self.install else { return };
        install.pause(!self.mode.models_allowed());
        let Some(result) = install.poll() else { return };
        let name = install.name.clone();
        self.install = None;
        match result {
            Ok(steps) => {
                self.log("installed, asking the model");
                self.installed = Some(Installed { name, steps, check: Some(Check::Wait) });
            }
            Err(e) => self.set_fault(e),
        }
    }

    /// The model has to answer once before the window says that the server works.
    fn check_model(&mut self) {
        let allowed = self.mode.models_allowed();
        let Some(installed) = &mut self.installed else { return };
        match &installed.check {
            Some(Check::Wait) => {
                if allowed && let Some(swap) = self.swap.as_ref().filter(|s| s.applied == "resume") {
                    let question = json!({ "model": "heavy", "max_tokens": 8, "messages": [{ "role": "user", "content": "Say OK." }] });
                    installed.check = Some(Check::Asked(swap.client.post("/v1/chat/completions", question.to_string(), Duration::from_secs(300))));
                }
            }
            Some(Check::Asked(job)) => {
                let Some(answer) = job.poll() else { return };
                let answer = answer.unwrap_or_else(|| Err("no answer".into()));
                if answer.is_err() && !allowed {
                    installed.check = Some(Check::Wait); // a game took the GPU
                    return;
                }
                installed.check = None;
                let text = format!("the model answered: {}", answer.as_ref().map_or_else(String::as_str, |_| "ok"));
                installed.steps[0].1 = answer.map(drop).map_err(|e| format!("Модель не ответила: {e}. Подробности в журнале llama-swap.log."));
                if setup::first_error(&installed.steps).is_none() {
                    setup::finish(&self.root);
                }
                self.log(&text);
            }
            None => {}
        }
    }

    // --- llama-swap -------------------------------------------------------------------------------------------------

    fn stop_swap(&mut self) {
        if self.swap.take().is_some() {
            self.log("llama-swap stopped");
        }
    }

    /// A llama-server started by llmctl.ps1 holds the port and the GPU.
    fn old_server(&self) -> Option<u32> {
        let id = std::fs::read_to_string(self.root.join("run").join("server.pid")).ok()?;
        let id = id.trim_start_matches('\u{feff}').trim().parse().ok()?;
        core::program_name(&win::path_of(id)?).eq_ignore_ascii_case("llama-server").then_some(id)
    }

    /// Settings that do not wait for llama-swap: the time after a game and the task list.
    fn apply_settings(&mut self, cfg: &Value) {
        if let Some(seconds) = cfg["gameCooldownSeconds"].as_u64() {
            self.cooldown = Duration::from_secs(seconds);
        }
        // The list is a convenience: without it models and games work as usual, so a failure is only logged.
        if self.inbox.is_none()
            && let (Ok(port), Ok(key)) = (core::port(cfg), read_key(cfg))
        {
            match crate::inbox::start(port + 1, &key, json!({ "model": cfg["alias"], "context": cfg["slotCtx"] }), History::new(crate::client::home().join("chats"))) {
                Ok(inbox) => self.inbox = Some(inbox),
                Err(e) => self.log(&format!("no task list, port {}: {e}", port + 1)),
            }
        }
    }

    fn start_swap(&mut self) -> Result<(), String> {
        let cfg = core::read_config(&self.root)?;
        let port = core::port(&cfg)?;
        let run = self.root.join("run");
        let exe = match cfg["swapBin"].as_str() {
            Some(exe) if !exe.is_empty() => PathBuf::from(exe),
            _ => self.root.join("bin").join("llama-swap").join("llama-swap.exe"),
        };
        for (key, file) in [("llama-swap", exe.display().to_string())].into_iter().chain(core::server_files(&cfg)) {
            if file.is_empty() {
                return Err(format!("В server.json не указан файл: {key}"));
            }
            if !Path::new(&file).exists() {
                return Err(format!("Не найден файл: {file}"));
            }
        }
        self.apply_settings(&cfg);
        let key = read_key(&cfg)?;
        if self.old_server().is_some() {
            return Err("Модель запущена старым способом, через llmctl. «Повторить» остановит её.".into());
        }
        if TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(300)).is_ok() {
            return Err(format!("Порт {port} занят другой программой."));
        }

        let write = |name: &str, value: &Value| {
            let file = run.join(name);
            std::fs::write(&file, format!("{value:#}")).map_err(|e| format!("{}: {e}", file.display()))?;
            Ok::<_, String>(file.display().to_string())
        };
        let mcp = if core::mcp_enabled(&cfg) { Some(write("mcp.json", &core::mcp_config(&cfg, &self.root))?) } else { None };
        let config = write("llama-swap.yaml", &core::swap_config(&cfg, &self.root, mcp.as_deref()))?;
        // Loopback only: "tailscale serve" (set up by install-shortcuts.ps1) passes the laptop's requests to it.
        let args = ["-config", &config, "-listen", &format!("127.0.0.1:{port}")];
        let log = self.root.join("logs").join("llama-swap.log");
        let process = OwnedProcess::start(&exe, &args, &self.root, &log, ("LLM_API_KEY", &key)).map_err(|e| format!("llama-swap не запустился: {e}"))?;
        self.swap = Some(Swap {
            process,
            client: SwapClient::new(port, &key),
            started: Instant::now(),
            applied: "",
            request: None,
            models: Vec::new(),
            inflight: Vec::new(),
            speed: 0.0,
            speed_request: None,
        });
        self.log("llama-swap started");
        Ok(())
    }

    fn sync_swap(&mut self, now: Instant) {
        if self.install.is_some() {
            return;
        }
        let allowed = self.mode.models_allowed();
        let Some(swap) = &mut self.swap else {
            // Never started while a game runs: a fresh llama-swap would accept requests before the pause reaches it.
            if allowed
                && self.fault.is_none()
                && let Err(e) = self.start_swap()
            {
                self.set_fault(e);
            }
            return;
        };
        if !swap.process.running() {
            self.stop_swap();
            return self.set_fault("llama-swap остановился. Причина в журнале.".into());
        }
        let wanted = if allowed { "resume" } else { "pause" };
        if let Some((action, job)) = &swap.request
            && let Some(result) = job.poll()
        {
            let action = *action;
            swap.request = None;
            if matches!(result, Some(Ok(_))) {
                swap.applied = action;
                self.log(&format!("models: {action}"));
            } else if action == "pause" {
                self.log("pause was not confirmed, stopping llama-swap");
                return self.stop_swap();
            }
        }
        let Some(swap) = &mut self.swap else { return };
        let on_its_way = swap.request.as_ref().map_or(swap.applied, |(action, _)| action);
        if on_its_way == wanted {
            return;
        }
        if swap.client.connected() {
            swap.request = Some((wanted, swap.client.send("POST", &format!("/api/models/{wanted}"), PAUSE_TIMEOUT)));
        } else if !allowed {
            self.stop_swap();
        } else if now.duration_since(swap.started) > START_TIMEOUT {
            self.stop_swap();
            self.set_fault("llama-swap не отвечает. Причина в журнале.".into());
        }
    }

    fn read_swap_events(&mut self, now: Instant) {
        let Some(swap) = &mut self.swap else { return };
        while let Ok(event) = swap.client.events.try_recv() {
            let Ok(event) = serde_json::from_str::<Value>(&event) else { continue };
            let Some(data) = event["data"].as_str().and_then(|d| serde_json::from_str::<Value>(d).ok()) else { continue };
            match event["type"].as_str() {
                Some("modelStatus") => swap.models = data.as_array().cloned().unwrap_or_default(),
                Some("inflight") => {
                    let id = |request: &Value| core::text(&request["id"]);
                    match data["operation"].as_str() {
                        Some("snapshot") => swap.inflight = data["requests"].as_array().into_iter().flatten().map(|r| (id(r), now)).collect(),
                        Some("upsert") if swap.inflight.iter().all(|(known, _)| *known != id(&data["request"])) => swap.inflight.push((id(&data["request"]), now)),
                        Some("remove") => swap.inflight.retain(|(known, _)| *known != id(&data)),
                        _ => {}
                    }
                }
                Some("activity") => {
                    let id = core::text(&data["id"]);
                    let path = format!("/api/metrics/activity?min_id={id}&max_id={id}");
                    swap.speed_request = Some(swap.client.send("GET", &path, Duration::from_secs(2)));
                }
                _ => {}
            }
        }
        if let Some(result) = swap.speed_request.as_ref().and_then(Job::poll) {
            swap.speed_request = None;
            let answer = result.and_then(Result::ok).and_then(|text| serde_json::from_str::<Value>(&text).ok()).unwrap_or_default();
            if let Some(speed) = answer["data"][0]["tokens"]["tokens_per_second"].as_f64().filter(|s| *s > 0.0) {
                swap.speed = speed;
            }
        }
    }

    // --- view -------------------------------------------------------------------------------------------------------

    fn update_memory(&mut self) {
        let window_open = self.window_open || self.inbox.as_ref().is_some_and(Inbox::watched);
        if !window_open || !self.mode.models_allowed() {
            self.memory = None;
            self.memory_text.clear();
            return;
        }
        if self.ticks % 3 != 0 && !self.memory_text.is_empty() {
            return;
        }
        if self.memory.is_none() {
            self.memory = VideoMemory::open();
        }
        let read = self.memory.as_ref().and_then(VideoMemory::read);
        self.memory_text = read.map(|(used, total)| format!("Видеопамять: {used:.0} из {total:.0} ГБ")).unwrap_or_default();
    }

    fn view(&self, now: Instant) -> View {
        const FREE_GPU: &str = "Освободить видеокарту";
        let allowed = self.mode.models_allowed();
        let mut rows = self.tasks.rows(allowed, now);
        let mut list_title = if allowed { "Задачи" } else { "Ждут" };
        let mut progress = None;
        let mut second_button = String::new();
        let (state, title, text, button, note) = match (&self.mode.phase, &self.fault, &self.swap) {
            (Phase::Game(game), ..) => {
                let after = if self.install.is_some() {
                    "Установка продолжится"
                } else if self.tasks.is_empty() { "Вернутся сами" } else { "Очередь продолжится" };
                let text = format!("Модели выгружены.\n{after} после выхода из игры.");
                (State::Game, format!("Игра: {}", game.name), text, "", "Делать ничего не нужно")
            }
            _ if self.mode.manual => {
                let text = "Видеокарта свободна.\nМодели не запустятся, пока вы их не вернёте.".into();
                (State::Paused, "Пауза".into(), text, "Вернуть модели", "")
            }
            (Phase::Cooldown(until), ..) => {
                let left = until.saturating_duration_since(now).as_secs_f64().round().max(1.0);
                let text = format!("Модели вернутся через {left} с,\nесли игра не запустится снова.");
                (State::Cooldown, "Игра закрыта".into(), text, "", "")
            }
            (_, Some(fault), _) => (State::Fault, "Ошибка".into(), fault.clone(), "Повторить", ""),
            _ if self.install.is_some() => {
                let install = self.install.as_ref().unwrap();
                progress = Some(install.percent());
                let step = install.step();
                let what = if step.is_empty() { format!("Скачано {}%.", install.percent()) } else { step };
                let text = format!("{what} Окно можно закрыть: установка продолжится, а на время игры остановится.");
                (State::Loading, format!("Ставлю {}", install.name), text, "", "Делать ничего не нужно")
            }
            _ if self.installed.is_some() => {
                let installed = self.installed.as_ref().unwrap();
                if installed.check.is_some() {
                    (State::Loading, "Проверяю модель".into(), format!("{} загружается в видеокарту и отвечает на первый вопрос.", installed.name), "", "Это займёт до минуты")
                } else {
                    rows = setup::rows(&installed.steps);
                    list_title = "Настройка";
                    match setup::first_error(&installed.steps) {
                        None => (State::Ready, "Сервер работает".into(), "Модель загружается сама, когда нужна, и уступает видеокарту играм.".into(), "Готово", ""),
                        Some(e) => {
                            if installed.steps[0].1.is_ok() {
                                second_button = "Оставить так".into();
                            }
                            (State::Fault, "Настроено не всё".into(), e.clone(), "Повторить", "")
                        }
                    }
                }
            }
            (_, _, swap) => {
                let stopped = |m: &&Value| !matches!(m["state"].as_str(), Some("stopped" | "shutdown"));
                match swap.as_ref().and_then(|s| Some((s, s.models.iter().find(stopped)?))) {
                    None => (State::Free, "Свободно".into(), format!("Модель загрузится по запросу.\n{}", self.memory_text), FREE_GPU, ""),
                    Some((swap, model)) => {
                        let media = model["id"] == "media";
                        let alias = model["aliases"][0].as_str().or(model["id"].as_str()).unwrap_or("?");
                        let name = if media { "Картинки, видео, 3D и звук" } else { alias };
                        if model["state"] == "starting" {
                            (State::Loading, "Загружается".into(), format!("{name}\n{}", self.memory_text), FREE_GPU, "")
                        } else {
                            if rows.is_empty() {
                                let request = |(_, since): &(String, Instant)| Row { name: "Запрос".into(), status: core::elapsed(now.saturating_duration_since(*since)) };
                                rows.extend(swap.inflight.iter().map(request));
                            }
                            let speed = if media || swap.speed == 0.0 { String::new() } else { format!(", {:.0} токенов/с", swap.speed) };
                            let title = if swap.inflight.is_empty() { "Готова" } else { "Работает" };
                            (State::Ready, title.into(), format!("{name}{speed}\n{}", self.memory_text), FREE_GPU, "")
                        }
                    }
                }
            }
        };
        // No window may open over a game: the question waits until it is closed.
        let pairing = self.inbox.as_ref().filter(|_| state != State::Game).and_then(Inbox::pairing);
        View { rows, second_button, list_title: list_title.into(), programs: self.programs.clone(), pairing, progress, ..View::new(state, &title, &text, button, note) }
    }

    // --- files ------------------------------------------------------------------------------------------------------

    fn set_fault(&mut self, text: String) {
        if self.fault.as_ref() != Some(&text) {
            self.log(&text);
            self.fault = Some(text);
        }
    }

    fn save_user(&self) {
        let saved = json!({ "games": self.marks.games, "notGames": self.marks.not_games, "paused": self.mode.manual });
        if let Err(e) = std::fs::write(self.root.join("run").join("manager.json"), format!("{saved:#}")) {
            self.log(&format!("could not save manager.json: {e}"));
        }
    }

    fn log(&self, text: &str) {
        log_event(&self.root, text);
    }
}

pub fn read_key(cfg: &Value) -> Result<String, String> {
    let key = std::fs::read_to_string(core::text(&cfg["apiKeyFile"])).map_err(|e| format!("Не читается ключ API: {e}"))?;
    let key = key.trim_start_matches('\u{feff}').lines().next().unwrap_or_default().trim();
    if key.is_empty() { Err("Файл с ключом API пуст.".into()) } else { Ok(key.into()) }
}

fn phase_name(phase: &Phase) -> &'static str {
    match phase {
        Phase::Free => "free",
        Phase::Game(_) => "game",
        Phase::Cooldown(_) => "cooldown",
    }
}

/// logs\manager.log. A log that cannot be written must not stop the watcher.
pub fn log_event(root: &Path, text: &str) {
    let file = root.join("logs").join("manager.log");
    if std::fs::metadata(&file).is_ok_and(|m| m.len() > 500_000) {
        let _ = std::fs::rename(&file, file.with_extension("old.log"));
    }
    if let Ok(mut log) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = writeln!(log, "{} {text}", win::local_time());
    }
}
