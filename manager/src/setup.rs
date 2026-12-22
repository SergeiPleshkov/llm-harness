//! The first start on Windows: is this computer the server or a client, and which model to install. Downloads what is
//! listed in server/catalog.json. The watcher owns the download, so a game stops it like it stops the models.

use crate::client;
use crate::core::{self, Row};
use crate::files;
use crate::laptop as os;
use crate::watcher::{Choice, Command, State, View, log_event};
use crate::win::{self, VideoMemory};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub enum Role {
    Server(PathBuf),
    Client,
    /// The window was closed before anything was chosen.
    None,
}

/// Unfinished work, relative to the server's folder. The program goes on with it after a restart.
const PLAN: &str = "run/setup.json";
/// Free space that stays on the disk.
const RESERVE: u64 = 5_000_000_000;

/// server/catalog.json; the tests on a clean computer bring their own, with small files.
fn catalog() -> Value {
    let own = std::env::var_os("LLM_MANAGER_CATALOG").and_then(|file| core::read_json(Path::new(&file)).ok());
    own.unwrap_or_else(|| serde_json::from_str(files::text("server/catalog.json")).unwrap_or_default())
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

/// Everything a model needs, the engine included.
fn wanted<'a>(catalog: &'a Value, model: &'a Value) -> Vec<&'a Value> {
    list(&catalog["engine"]).chain(list(&model["files"])).collect()
}

fn gigabytes(bytes: u64) -> u64 {
    bytes.div_ceil(1_000_000_000)
}

// --- the questions --------------------------------------------------------------------------------------------------

pub fn choose(root: &Path, commands: &Receiver<Command>, publish: &impl Fn(View)) -> Role {
    let catalog = catalog();
    let memory = catalog["vramGiB"].as_f64().or_else(|| Some(VideoMemory::open()?.read()?.1)).unwrap_or(0.0);
    let models: Vec<&Value> = list(&catalog["models"]).filter(|m| m["vramGiB"].as_f64().is_some_and(|need| memory >= need)).collect();
    // An installation by hand has its models already.
    let installed = core::read_config(root).is_ok_and(|cfg| core::server_files(&cfg).iter().all(|(_, file)| Path::new(file).exists()));
    let able = installed || !models.is_empty();

    let choice = |title: &str, text: String, hint: &str| Choice { title: title.into(), text, hint: hint.into() };
    let roles = || {
        let server = if able { "Модели работают на этой видеокарте".into() } else { "Нужна видеокарта NVIDIA с 12 ГБ памяти или больше".into() };
        let mut view = View::new(State::Free, "Что это за компьютер?", "", "Дальше", "");
        view.choices = vec![choice("Сервер", server, if able { "подходит" } else { "не подходит" }), choice("Клиент", "Модели на другом компьютере".into(), "")];
        view.selected = if able { 0 } else { 1 };
        view
    };
    let which_model = || {
        let mut view = View::new(State::Free, "Какую модель поставить?", "", "Установить", "");
        view.choices = models.iter().enumerate().map(|(i, model)| {
            let size: u64 = wanted(&catalog, model).iter().filter_map(|f| f["size"].as_u64()).sum();
            let text = format!("{}.\nСкачается {} ГБ.", core::text(&model["text"]), gigabytes(size));
            choice(&core::text(&model["name"]), text, if i == 0 { "советуем" } else { "" })
        }).collect();
        view
    };

    let mut view = roles();
    let mut asks_role = true;
    loop {
        publish(view.clone());
        match commands.recv() {
            Err(_) | Ok(Command::Quit | Command::WindowOpen(false)) => return Role::None,
            Ok(Command::Choose(i)) if i < view.choices.len() && (!asks_role || able || i == 1) => view.selected = i,
            Ok(Command::MainButton) if view.state == State::Fault => (view, asks_role) = (roles(), true),
            Ok(Command::MainButton) => {
                let done = if asks_role && view.selected == 1 {
                    publish(View::new(State::Loading, "Готовлю", "Копирую программу и ставлю ярлыки.", "", "Это займёт несколько секунд"));
                    prepare_client().map(|()| Role::Client)
                } else if asks_role && !installed {
                    (view, asks_role) = (which_model(), false);
                    continue;
                } else {
                    publish(View::new(State::Loading, "Готовлю", "Создаю папку, ключ и ярлыки.", "", "Это займёт несколько секунд"));
                    let model = (!installed).then(|| models[view.selected]);
                    prepare_server(root, &catalog, model).map(|()| Role::Server(root.into()))
                };
                match done {
                    Ok(role) => return role,
                    Err(e) => view = View::new(State::Fault, "Не получилось", &e, "Начать снова", ""),
                }
            }
            Ok(_) => {}
        }
    }
}

fn prepare_client() -> Result<(), String> {
    files::unpack(&os::harness())?;
    win::install_client(os::harness().parent().unwrap())
}

fn prepare_server(root: &Path, catalog: &Value, model: Option<&Value>) -> Result<(), String> {
    let say = |e: std::io::Error| format!("{}: {e}", root.display());
    for folder in ["run", "logs", "secrets"] {
        std::fs::create_dir_all(root.join(folder)).map_err(say)?;
    }
    if let Some(model) = model {
        let missing = wanted(catalog, model).into_iter().filter(|f| !is_there(root, f)).filter_map(|f| f["size"].as_u64()).sum::<u64>();
        // Archives are unpacked next to themselves.
        if let Some(free) = win::free_space(root).filter(|free| *free < missing + RESERVE) {
            return Err(format!("На диске {} нужно {} ГБ свободного места, а есть {}.", root.display(), gigabytes(missing + RESERVE), free / 1_000_000_000));
        }
    }
    let harness = root.join("harness");
    files::unpack(&harness)?;
    let settings = root.join("server.json");
    if let Some(model) = model
        && !settings.exists()
    {
        std::fs::write(&settings, format!("{:#}\n", server_json(root, &core::text(&model["profile"]))?)).map_err(say)?;
    } else if let Some(model) = model {
        // Settings of the user's own stay; the model joins them.
        let mut own = core::read_json(&settings)?;
        let new = server_json(root, &core::text(&model["profile"]))?;
        let name = core::text(&new["profile"]);
        own["profiles"][&name] = new["profiles"][&name].clone();
        own["profile"] = json!(name);
        std::fs::copy(&settings, root.join("server.json.bak")).map_err(say)?;
        std::fs::write(&settings, format!("{own:#}\n")).map_err(say)?;
    }
    let key = PathBuf::from(core::text(&core::read_config(root)?["apiKeyFile"]));
    if std::fs::metadata(&key).map_or(0, |m| m.len()) == 0 {
        win::write_private(&key, &random_key())?;
    }
    if let Some(model) = model {
        std::fs::write(root.join(PLAN), json!({ "profile": model["profile"] }).to_string()).map_err(say)?;
    }
    win::install_server(root, &harness)
}

/// server/server.json for this folder, with one model.
fn server_json(root: &Path, profile: &str) -> Result<Value, String> {
    fn move_paths(v: &mut Value, root: &str) {
        match v {
            Value::String(s) => {
                if let Some(rest) = s.strip_prefix(r"C:\llm\") {
                    *s = format!("{root}{}{}", std::path::MAIN_SEPARATOR, rest.replace('\\', std::path::MAIN_SEPARATOR_STR));
                }
            }
            Value::Array(all) => all.iter_mut().for_each(|v| move_paths(v, root)),
            Value::Object(all) => all.values_mut().for_each(|v| move_paths(v, root)),
            _ => {}
        }
    }
    let mut cfg: Value = serde_json::from_str(files::text("server/server.json")).map_err(|e| e.to_string())?;
    let chosen = cfg["profiles"][profile].take();
    if chosen.is_null() {
        return Err(format!("no profile '{profile}'"));
    }
    cfg["profile"] = json!(profile);
    cfg["profiles"] = json!({ profile: chosen });
    // The web tools run on Node; without it llama-server would not start.
    if !Path::new(&core::text(&cfg["mcp"]["node"])).exists() {
        cfg["mcp"]["enabled"] = json!(false);
    }
    move_paths(&mut cfg, &root.display().to_string());
    Ok(cfg)
}

/// 32 random bytes, in the letters that need no quotes anywhere.
fn random_key() -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut bytes = [0u8; 43];
    win::random(&mut bytes);
    bytes.iter().map(|b| LETTERS[(b % 64) as usize] as char).collect()
}

// --- the download ---------------------------------------------------------------------------------------------------

#[derive(Default)]
struct Shared {
    paused: AtomicBool,
    stopped: AtomicBool,
    done: AtomicU64,
    step: Mutex<String>,
}

impl Shared {
    fn say(&self, step: &str) {
        *self.step.lock().unwrap_or_else(|e| e.into_inner()) = step.into();
    }

    /// False when the program is closing.
    fn wait_for_games(&self) -> bool {
        while self.paused.load(Ordering::Relaxed) && !self.stopped.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(500));
        }
        !self.stopped.load(Ordering::Relaxed)
    }
}

pub type Steps = Vec<(&'static str, Result<(), String>)>;

pub struct Install {
    pub name: String,
    total: u64,
    shared: Arc<Shared>,
    result: Receiver<Result<Steps, String>>,
}

impl Install {
    /// When a plan is there: a new installation, or one that was interrupted.
    pub fn resume(root: &Path) -> Option<Self> {
        let plan = core::read_json(&root.join(PLAN)).ok()?;
        let catalog = catalog();
        let model = list(&catalog["models"]).find(|m| m["profile"] == plan["profile"])?.clone();
        let files: Vec<Value> = wanted(&catalog, &model).into_iter().cloned().collect();
        let shared = Arc::new(Shared::default());
        shared.say("Подключаюсь.");
        let (tx, result) = std::sync::mpsc::channel();
        let total = files.iter().filter_map(|f| f["size"].as_u64()).sum();
        let (root, for_thread) = (root.to_path_buf(), shared.clone());
        std::thread::spawn(move || {
            let result = install(&root, &files, &for_thread);
            if let Err(e) = &result {
                log_event(&root, &format!("installation: {e}"));
            }
            tx.send(result)
        });
        Some(Self { name: core::text(&model["name"]), total, shared, result })
    }

    pub fn pause(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Relaxed);
    }

    pub fn poll(&self) -> Option<Result<Steps, String>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err("Установка прервалась, подробности в журнале.".into())),
        }
    }

    /// 0 to 100.
    pub fn percent(&self) -> u8 {
        (self.shared.done.load(Ordering::Relaxed).min(self.total) * 100 / self.total.max(1)) as u8
    }

    pub fn step(&self) -> String {
        self.shared.step.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Drop for Install {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Ordering::Relaxed);
    }
}

pub fn finish(root: &Path) {
    let _ = std::fs::remove_file(root.join(PLAN));
}

fn install(root: &Path, files: &[Value], shared: &Shared) -> Result<Steps, String> {
    let mut before = 0;
    for file in files {
        shared.done.store(before, Ordering::Relaxed);
        if !is_there(root, file) {
            if file["unpack"].is_string() {
                let archive = root.join("run").join("download").join(name(file));
                fetch(file, &archive, shared)?;
                shared.say("Распаковываю.");
                let folder = root.join(core::text(&file["unpack"]));
                std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
                win::unpack(&archive, &folder).map_err(|e| format!("{} не распаковался: {e}", name(file)))?;
                std::fs::write(mark(root, file), "").map_err(|e| e.to_string())?;
                let _ = std::fs::remove_file(archive);
            } else {
                fetch(file, &target(root, file), shared)?;
            }
        }
        before += file["size"].as_u64().unwrap_or(0);
    }
    shared.done.store(before, Ordering::Relaxed);
    if !shared.wait_for_games() {
        return Err("closing".into());
    }
    let mut steps: Steps = vec![("Модель установлена", Ok(())), ("Игры распознаются", Ok(()))];
    steps.extend(client::claude_code(&root.join("harness"), &format!("node install.mjs --server \"{}\"", root.join("server.json").display()), |text| shared.say(text)));
    steps.push(("Можно подключать клиенты", win::serve(root)));
    Ok(steps)
}

fn name(file: &Value) -> String {
    core::text(&file["url"]).rsplit('/').next().unwrap_or_default().to_owned()
}

fn target(root: &Path, file: &Value) -> PathBuf {
    root.join(core::text(&file["to"])).join(name(file))
}

/// Left in the folder of an archive that was unpacked as a whole.
fn mark(root: &Path, file: &Value) -> PathBuf {
    root.join(core::text(&file["unpack"])).join(format!(".{}", name(file)))
}

/// A file gets its name only after its sum was right.
fn is_there(root: &Path, file: &Value) -> bool {
    if file["unpack"].is_string() { mark(root, file).exists() } else { target(root, file).exists() }
}

/// Downloads into `<file>.part` and goes on from there after a pause, an error or a restart.
fn fetch(file: &Value, to: &Path, shared: &Shared) -> Result<(), String> {
    let (url, sum, name) = (core::text(&file["url"]), core::text(&file["sha256"]), name(file));
    let part = PathBuf::from(format!("{}.part", to.display()));
    std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| format!("{}: {e}", to.display()))?;
    let before = shared.done.load(Ordering::Relaxed);
    let mut failures = 0;
    loop {
        if !shared.wait_for_games() {
            return Err("closing".into());
        }
        let had = std::fs::metadata(&part).map_or(0, |m| m.len());
        shared.done.store(before + had, Ordering::Relaxed);
        shared.say("");
        match receive(&url, &part, had, before, shared) {
            Ok(true) => break,
            Ok(false) => failures = 0, // a game
            Err(e) => {
                let more = std::fs::metadata(&part).map_or(0, |m| m.len()) > had;
                failures = if more { 0 } else { failures + 1 };
                if failures >= 10 {
                    return Err(format!("Не скачивается {name}: {e}"));
                }
                shared.say("Связь прервалась, пробую снова.");
                std::thread::sleep(Duration::from_secs(3));
            }
        }
    }
    shared.say("Проверяю файл.");
    let found = sha256(&part, shared)?;
    if !sum.is_empty() && found != sum {
        let _ = std::fs::remove_file(&part);
        return Err(format!("{name} скачался с ошибкой. «Повторить» скачает его заново."));
    }
    std::fs::rename(&part, to).map_err(|e| format!("{}: {e}", to.display()))
}

/// True when the file is whole, false when it was stopped for a game.
fn receive(url: &str, part: &Path, had: u64, before: u64, shared: &Shared) -> Result<bool, String> {
    let limit = Some(Duration::from_secs(20));
    let config = ureq::Agent::config_builder().timeout_connect(limit).timeout_recv_response(limit).http_status_as_error(false).max_redirects(10);
    #[cfg(windows)]
    let config = {
        use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
        config.tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
    };
    let agent: ureq::Agent = config.build().into();
    let mut request = agent.get(url);
    if had > 0 {
        request = request.header("Range", format!("bytes={had}-"));
    }
    let mut answer = request.call().map_err(|e| e.to_string())?;
    let goes_on = match answer.status().as_u16() {
        200 => false,
        206 => true,
        416 => return Ok(true), // nothing is left; the sum tells whether it is right
        status => return Err(format!("HTTP {status}")),
    };
    let left = answer.body().content_length();
    let mut out = std::fs::OpenOptions::new().create(true).write(true).append(goes_on).truncate(!goes_on).open(part).map_err(|e| format!("{}: {e}", part.display()))?;
    let start = if goes_on { had } else { 0 };
    let mut got = 0;
    let mut body = answer.body_mut().with_config().limit(u64::MAX).reader();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        if shared.paused.load(Ordering::Relaxed) || shared.stopped.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let n = body.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        out.write_all(&buffer[..n]).map_err(|e| format!("{}: {e}", part.display()))?;
        got += n as u64;
        shared.done.store(before + start + got, Ordering::Relaxed);
    }
    if left.is_some_and(|left| got < left) { Err("the connection was closed".into()) } else { Ok(true) }
}

fn sha256(file: &Path, shared: &Shared) -> Result<String, String> {
    let mut input = std::fs::File::open(file).map_err(|e| e.to_string())?;
    let (mut sum, mut buffer) = (Sha256::new(), vec![0u8; 1 << 20]);
    loop {
        if !shared.wait_for_games() {
            return Err("closing".into());
        }
        match input.read(&mut buffer).map_err(|e| e.to_string())? {
            0 => return Ok(sum.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => sum.update(&buffer[..n]),
        }
    }
}

/// How the steps look in the window.
pub fn rows(steps: &Steps) -> Vec<Row> {
    steps.iter().map(|(name, r)| Row { name: (*name).into(), status: if r.is_ok() { "готово" } else { "не вышло" }.into() }).collect()
}

pub fn first_error(steps: &Steps) -> Option<&String> {
    steps.iter().find_map(|(_, result)| result.as_ref().err())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("llm-manager-setup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("run")).unwrap();
        dir
    }

    /// Serves `content`. The first answer breaks off in the middle.
    fn web(content: &'static [u8]) -> (String, Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/files/model.gguf", listener.local_addr().unwrap());
        let (tx, ranges) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for (i, stream) in listener.incoming().enumerate() {
                let mut stream = stream.unwrap();
                let lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty());
                let range = lines.filter_map(|l| l.to_lowercase().strip_prefix("range: bytes=").map(str::to_owned)).last().unwrap_or_default();
                let from: usize = range.trim_end_matches('-').parse().unwrap_or(0);
                let rest = &content[from..];
                let status = if from > 0 { "206 Partial Content" } else { "200 OK" };
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", rest.len());
                let _ = stream.write_all(if i == 0 { &rest[..rest.len() / 2] } else { rest });
                let _ = tx.send(range);
            }
        });
        (url, ranges)
    }

    const CONTENT: &[u8] = &[7; 5000];

    #[test]
    fn a_download_goes_on_where_it_stopped_and_is_checked() {
        let root = temp("fetch");
        let (url, ranges) = web(CONTENT);
        let sum = Sha256::digest(CONTENT).iter().map(|b| format!("{b:02x}")).collect::<String>();
        let file = json!({ "url": url, "size": 5000, "sha256": sum, "to": "models/a" });
        let shared = Shared::default();
        assert!(!is_there(&root, &file));
        fetch(&file, &target(&root, &file), &shared).unwrap();
        assert_eq!(std::fs::read(root.join("models/a/model.gguf")).unwrap(), CONTENT);
        assert_eq!(ranges.try_iter().collect::<Vec<_>>(), ["", "2500-"]);
        assert_eq!(shared.done.load(Ordering::Relaxed), 5000);
        assert!(is_there(&root, &file));

        let wrong = json!({ "url": url, "size": 5000, "sha256": "00", "to": "models/b" });
        assert!(fetch(&wrong, &target(&root, &wrong), &shared).unwrap_err().contains("заново"));
        assert!(!is_there(&root, &wrong) && !root.join("models/b/model.gguf.part").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_game_stops_the_download() {
        let root = temp("pause");
        let (url, _) = web(CONTENT);
        let shared = Shared::default();
        shared.paused.store(true, Ordering::Relaxed);
        assert!(!receive(&url, &root.join("a.part"), 0, 0, &shared).unwrap());
        assert_eq!(std::fs::metadata(root.join("a.part")).unwrap().len(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_catalog_has_what_the_settings_name() {
        let catalog: Value = serde_json::from_str(files::text("server/catalog.json")).unwrap();
        let root = Path::new(if cfg!(windows) { r"D:\ai" } else { "/ai" });
        for model in list(&catalog["models"]) {
            let mut cfg = server_json(root, &core::text(&model["profile"])).unwrap();
            let name = core::text(&cfg["profile"]);
            let profile = cfg["profiles"][&name].take();
            for (key, value) in profile.as_object().unwrap() {
                cfg[key] = value.clone();
            }
            let files: Vec<PathBuf> = list(&model["files"]).map(|f| target(root, f)).collect();
            for (key, file) in core::server_files(&cfg) {
                match key {
                    "bin" => assert!(list(&catalog["engine"]).any(|f| Path::new(&file).parent() == Some(&root.join(core::text(&f["unpack"]))))),
                    "apiKeyFile" => assert!(Path::new(&file).starts_with(root)),
                    _ => assert!(files.contains(&PathBuf::from(&file)), "{file}"),
                }
            }
            for file in list(&model["files"]) {
                assert!(core::text(&file["url"]).starts_with("https://") && core::text(&file["sha256"]).len() == 64);
            }
        }
    }

    #[test]
    fn keys_are_long_and_differ() {
        let (a, b) = (random_key(), random_key());
        assert!(a.len() == 43 && a != b && a.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)));
    }
}
