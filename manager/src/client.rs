//! LLM Manager on a laptop: shows what the desktop's one shows, passes its button on, says when a task is done and
//! connects a new laptop. Reads the endpoint from ~/.llm-harness/config.json, like the hooks and skills do.

use crate::core::{self, Row};
use crate::inbox::{PAIR_HEADER, pair_code};
use crate::laptop as os;
use crate::watcher::{Command, State, View};
use serde_json::{Value, json};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_secs(2);
/// How often the desktop is asked while nobody looks at the window.
const BACKGROUND: Duration = Duration::from_secs(15);
const ANSWER: Duration = Duration::from_secs(3);
/// The same as in README.md.
const QWEN_CODE: &str = "@qwen-code/qwen-code@0.26.4";

pub fn home() -> PathBuf {
    std::env::var_os("LLM_HARNESS_HOME").map(PathBuf::from).unwrap_or_else(|| user_home().join(".llm-harness"))
}

/// ~/.llm-harness/logs/manager.log, a few lines per start.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn log(text: &str) {
    let folder = home().join("logs");
    let _ = std::fs::create_dir_all(&folder);
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(folder.join("manager.log")) {
        let _ = std::io::Write::write_all(&mut file, format!("{seconds} {text}\n").as_bytes());
    }
}

fn user_home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

/// Where the desktop answers.
struct Desktop {
    /// Of the task list: the port after llama-swap's.
    url: String,
    key: String,
}

enum Stage {
    /// Not connected to any desktop yet.
    Search,
    NoTailscale,
    NotFound,
    Found { url: String, name: String },
    Pairing { url: String, id: String, since: Instant },
    /// What was set up and whether it worked.
    Done(Vec<(&'static str, Result<(), String>)>),
    Connected(Desktop),
}

pub struct Client {
    stage: Stage,
    view: View,
    window_open: bool,
    asked: Option<Instant>,
    failures: u32,
    journals: [Journal; 2],
}

fn view(state: State, title: &str, text: &str, button: &str, note: &str) -> View {
    View {
        state,
        title: title.into(),
        text: text.into(),
        button: button.into(),
        note: note.into(),
        list_title: String::new(),
        rows: Vec::new(),
        programs: Vec::new(),
        pairing: None,
    }
}

impl Client {
    pub fn new() -> Self {
        let logs = home().join("logs");
        Self {
            stage: Stage::Search,
            view: view(State::Free, "Подключаюсь", "", "", ""),
            window_open: false,
            asked: None,
            failures: 0,
            journals: [Journal::new(logs.join("delegations.jsonl")), Journal::new(logs.join("gen.jsonl"))],
        }
    }

    pub fn configured() -> bool {
        endpoint().is_some()
    }

    pub fn run(mut self, commands: Receiver<Command>, publish: impl Fn(View)) {
        if let Some(endpoint) = endpoint() {
            self.connect(&endpoint);
        }
        let mut shown = None;
        loop {
            // Slow steps publish what they are about to do.
            self.tick(&publish);
            if shown.as_ref() != Some(&self.view) {
                publish(self.view.clone());
                shown = Some(self.view.clone());
            }
            match commands.recv_timeout(TICK) {
                Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(Command::MainButton) => self.press(&publish),
                Ok(Command::WindowOpen(open)) => (self.window_open, self.asked) = (open, None),
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    fn connect(&mut self, endpoint: &Value) {
        self.asked = None;
        self.failures = 0;
        match read_key(endpoint) {
            Ok(key) => self.stage = Stage::Connected(Desktop { url: tasks_url(endpoint), key }),
            Err(_) => self.stage = Stage::Search,
        }
    }

    fn tick(&mut self, publish: &impl Fn(View)) {
        for text in self.journals.iter_mut().flat_map(Journal::read) {
            if let Some((title, body)) = message(&text) {
                os::notify(&title, &body);
            }
        }
        match &self.stage {
            Stage::Search => {
                publish(view(State::Loading, "Ищу ПК", "Смотрю компьютеры в вашей сети Tailscale.", "", ""));
                self.stage = search();
                self.show_stage();
            }
            Stage::Pairing { url, id, since } => match pair(url, id) {
                Ok(Answer::Key(key)) => {
                    let url = url.clone();
                    self.stage = Stage::Done(set_up(&url, &key, publish));
                    self.show_stage();
                }
                Ok(Answer::Wait) => self.show_stage(),
                Ok(Answer::Refused) => {
                    self.view = view(State::Fault, "Отклонено", "На ПК нажали «Отклонить».", "Искать снова", "");
                    self.stage = Stage::NotFound;
                }
                Ok(Answer::Busy) => self.view = view(State::Loading, "ПК занят", "К нему уже подключается другой компьютер.\nПопробую ещё раз.", "", ""),
                Err(_) if since.elapsed() > Duration::from_secs(60) => {
                    self.stage = Stage::NotFound;
                    self.show_stage();
                }
                Err(_) => {}
            },
            Stage::Connected(desktop) => {
                let wait = if self.window_open || self.failures == 1 { Duration::ZERO } else { BACKGROUND };
                if self.asked.is_some_and(|at| at.elapsed() < wait) {
                    return;
                }
                self.asked = Some(Instant::now());
                let path = if self.window_open { "/state?open" } else { "/state" };
                match request("GET", &format!("{}{path}", desktop.url), Some(&desktop.key), "") {
                    Ok((200, body)) if parse_state(&body).is_some() => {
                        self.failures = 0;
                        self.view = parse_state(&body).unwrap();
                    }
                    Ok((200, _)) => {} // has only just started
                    Ok((401, _)) => self.view = view(State::Fault, "Нет доступа", "Ключ на ПК изменился.", "Подключить заново", ""),
                    Ok(_) => self.view = view(State::Fault, "Старая версия на ПК", "Обновите LLM Manager на ПК.", "", ""),
                    Err(_) => {
                        // After sleep the network needs a moment.
                        self.failures += 1;
                        if self.failures > 1 {
                            let text = "Новые задачи выполнит Claude.\nСвязь восстановится сама.";
                            self.view = view(State::Free, "ПК не отвечает", text, "", "Делать ничего не нужно");
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn show_stage(&mut self) {
        self.view = match &self.stage {
            Stage::NoTailscale => view(State::Fault, "Нужен Tailscale", "Установите его на мак и ПК и войдите\nв один аккаунт.", "Скачать Tailscale", ""),
            Stage::NotFound => {
                let text = "Проверьте, что ПК включён, на нём открыт LLM Manager, а Tailscale работает на обоих компьютерах.";
                view(State::Fault, "ПК не найден", text, "Искать снова", "")
            }
            Stage::Found { name, .. } => {
                let text = format!("Имя: {name}, в вашей сети Tailscale.\nПосле нажатия подтвердите подключение на ПК. Ключ копировать не нужно.");
                view(State::Ready, "Найден ПК", &text, "Подключить", "")
            }
            Stage::Pairing { id, .. } => {
                let text = format!("Нажмите «Подключить» в окне LLM Manager на ПК.\nКод там должен быть {}.\nЕсли на ПК идёт игра, окно появится после неё.", pair_code(id));
                view(State::Loading, "Подтвердите на ПК", &text, "", "Жду ответа")
            }
            Stage::Done(steps) => {
                let failed = steps.iter().find_map(|(_, result)| result.as_ref().err());
                let mut view = match failed {
                    None => view(State::Ready, "Всё настроено", "Откройте новый сеанс Claude Code.", "Готово", ""),
                    Some(e) => view(State::Fault, "Настроено не всё", e, "Повторить", ""),
                };
                view.list_title = "Настройка".into();
                view.rows = steps.iter().map(|(name, r)| Row { name: (*name).into(), status: if r.is_ok() { "готово" } else { "не вышло" }.into() }).collect();
                view
            }
            Stage::Search | Stage::Connected(_) => return,
        };
    }

    fn press(&mut self, publish: &impl Fn(View)) {
        match &self.stage {
            Stage::NoTailscale => {
                os::open("https://tailscale.com/download");
                self.stage = Stage::NotFound;
                self.show_stage();
            }
            Stage::NotFound => self.stage = Stage::Search,
            Stage::Found { url, .. } => {
                self.stage = Stage::Pairing { url: url.clone(), id: random_id(), since: Instant::now() };
                self.show_stage();
            }
            Stage::Done(steps) if steps.iter().any(|(_, r)| r.is_err()) => {
                if let Some(endpoint) = endpoint()
                    && let Ok(key) = read_key(&endpoint)
                {
                    self.stage = Stage::Done(set_up(core::text(&endpoint["url"]).trim_end_matches('/'), &key, publish));
                    self.show_stage();
                } else {
                    self.stage = Stage::Search;
                }
            }
            Stage::Done(_) => {
                if let Some(endpoint) = endpoint() {
                    self.connect(&endpoint);
                }
            }
            Stage::Connected(desktop) => {
                let action = match self.view.state {
                    State::Paused => "resume",
                    State::Fault if self.view.button == "Подключить заново" => {
                        self.stage = Stage::Search;
                        return;
                    }
                    State::Fault => "retry",
                    _ => "pause",
                };
                let _ = request("POST", &format!("{}/action", desktop.url), Some(&desktop.key), action);
                // The desktop acts on it within a second; ask right after that.
                std::thread::sleep(Duration::from_millis(1200));
                self.asked = None;
            }
            Stage::Search | Stage::Pairing { .. } => {}
        }
    }
}

// --- the desktop ----------------------------------------------------------------------------------------------------

/// The first endpoint of the harness; a laptop has one.
fn endpoint() -> Option<Value> {
    let cfg = core::read_json(&home().join("config.json")).ok()?;
    cfg["endpoints"][0]["url"].is_string().then(|| cfg["endpoints"][0].clone())
}

fn tasks_url(endpoint: &Value) -> String {
    if let Some(url) = endpoint["tasksUrl"].as_str() {
        return url.trim_end_matches('/').trim_end_matches("/tasks").to_owned();
    }
    next_port(&core::text(&endpoint["url"]))
}

/// http://host:8080 -> http://host:8081
fn next_port(url: &str) -> String {
    let url = url.trim_end_matches('/');
    match url.rsplit_once(':').and_then(|(host, port)| Some((host, port.parse::<u16>().ok()?))) {
        Some((host, port)) => format!("{host}:{}", port + 1),
        None => format!("{url}:81"),
    }
}

/// From the same places as `readKey` in harness/lib/backend.mjs.
fn read_key(endpoint: &Value) -> Result<String, String> {
    let text = if let Some(name) = endpoint["keyEnv"].as_str() {
        std::env::var(name).map_err(|e| e.to_string())?
    } else if let Some(command) = endpoint["keyCommand"].as_str() {
        output(std::process::Command::new("/bin/sh").args(["-c", command]))?
    } else {
        std::fs::read_to_string(core::text(&endpoint["keyFile"])).map_err(|e| e.to_string())?
    };
    let key = text.lines().next().unwrap_or_default().trim().to_owned();
    if key.is_empty() { Err("the key is empty".into()) } else { Ok(key) }
}

/// The status and the body. Err: no answer.
fn request(method: &str, url: &str, key: Option<&str>, body: &str) -> Result<(u16, String), String> {
    let config = ureq::Agent::config_builder().proxy(None).timeout_global(Some(ANSWER)).http_status_as_error(false);
    let agent: ureq::Agent = config.build().into();
    let authorization = format!("Bearer {}", key.unwrap_or_default());
    let answer = match method {
        "POST" if key.is_some() => agent.post(url).header("Authorization", &authorization).send(body),
        "POST" => agent.post(url).header(PAIR_HEADER, "1").send(body),
        _ => agent.get(url).header("Authorization", &authorization).call(),
    };
    let mut answer = answer.map_err(|e| e.to_string())?;
    let body = answer.body_mut().read_to_string().map_err(|e| e.to_string())?;
    Ok((answer.status().as_u16(), body))
}

fn parse_state(body: &str) -> Option<View> {
    let v: Value = serde_json::from_str(body).ok()?;
    let state = State::ALL.iter().find(|(_, name)| v["state"] == *name)?.0;
    let mut view = view(state, &core::text(&v["title"]), &core::text(&v["text"]), &core::text(&v["button"]), &core::text(&v["note"]));
    view.list_title = core::text(&v["listTitle"]);
    view.rows = v["rows"].as_array().into_iter().flatten().map(|r| Row { name: core::text(&r[0]), status: core::text(&r[1]) }).collect();
    Some(view)
}

// --- a new laptop ---------------------------------------------------------------------------------------------------

/// Addresses and names of the computers that may be the desktop.
fn peers(status: &Value) -> Vec<(String, String)> {
    let online = |p: &&Value| p["Online"] == true && p["OS"] == "windows";
    let peer = |p: &Value| Some((p["TailscaleIPs"][0].as_str()?.to_owned(), core::text(&p["HostName"])));
    status["Peer"].as_object().into_iter().flat_map(|peers| peers.values()).filter(online).filter_map(peer).collect()
}

fn search() -> Stage {
    let places = ["/Applications/Tailscale.app/Contents/MacOS/Tailscale", "/usr/local/bin/tailscale", "/opt/homebrew/bin/tailscale"];
    let Some(tailscale) = places.iter().find(|p| Path::new(p).exists()) else { return Stage::NoTailscale };
    let status = output(std::process::Command::new(tailscale).args(["status", "--json"])).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok());
    for (address, name) in peers(&status.unwrap_or_default()) {
        let hello = request("GET", &format!("http://{address}:8081/hello"), None, "");
        if hello.is_ok_and(|(status, body)| status == 200 && body.contains("llm-manager")) {
            return Stage::Found { url: format!("http://{address}:8080"), name };
        }
    }
    Stage::NotFound
}

fn random_id() -> String {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).expect("no random numbers");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

enum Answer {
    Wait,
    Busy,
    Refused,
    Key(String),
}

fn pair(url: &str, id: &str) -> Result<Answer, String> {
    let body = json!({ "id": id, "name": os::computer_name() }).to_string();
    match request("POST", &format!("{}/pair", next_port(url)), None, &body)? {
        (202, _) => Ok(Answer::Wait),
        (403, _) => Ok(Answer::Refused),
        (409, _) => Ok(Answer::Busy),
        (200, body) => match serde_json::from_str::<Value>(&body).ok().and_then(|v| Some(v["key"].as_str()?.to_owned())) {
            // It goes into a command line for the Keychain.
            Some(key) if !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_+/=.".contains(&b)) => Ok(Answer::Key(key)),
            _ => Err("a strange key".into()),
        },
        (status, _) => Err(format!("HTTP {status}")),
    }
}

/// The key, the config, then everything README.md does by hand. Every step can be repeated.
fn set_up(url: &str, key: &str, publish: &impl Fn(View)) -> Vec<(&'static str, Result<(), String>)> {
    let show = |text: &str| publish(view(State::Loading, "Настраиваю", text, "", "Это займёт около минуты"));
    show("Сохраняю ключ и адрес ПК.");
    let mut steps = vec![("Связь с ПК", os::store_key(key).and_then(|()| write_config(url)))];
    if steps[0].1.is_err() {
        return steps;
    }
    let harness = os::harness();
    // A login shell: a program started from the Finder has a short PATH, without node.
    let shell = |command: &str| output(std::process::Command::new(os::SHELL).args(["-lc", command]).current_dir(&harness)).map(drop);
    show("Настраиваю Claude Code.");
    if shell("command -v node").is_err() {
        steps.push(("Claude Code", Err("Для Claude Code нужен Node.js 22 или новее: установите его с nodejs.org и нажмите «Повторить».".into())));
        return steps;
    }
    let short = |what: &'static str| move |e: String| format!("{what}: {}", e.lines().last().unwrap_or_default().chars().take(200).collect::<String>());
    let qwen = shell(&format!("npm ls -g {QWEN_CODE} >/dev/null 2>&1 || npm i -g {QWEN_CODE}")).map_err(short("Qwen Code не установился"));
    let hooks = shell(&format!("node install.mjs --remote '{url}'")).map_err(short("Claude Code не настроился"));
    steps.push(("Claude Code отдаёт задачи Qwen", hooks.and(qwen)));
    steps.push(("Команда ask в Терминале", shell(&format!("sh client/install-mac.sh '{url}'")).map_err(short("ask не установилась"))));
    steps
}

fn write_config(url: &str) -> Result<(), String> {
    let file = home().join("config.json");
    let mut cfg = core::read_json(&file).unwrap_or_else(|_| json!({ "probeTimeoutMs": 1500, "cacheTtlMs": 30000 }));
    cfg["endpoints"] = json!([{ "name": "desktop", "url": url, "model": "qwen4-35b-a3b", "keyCommand": os::KEY_COMMAND }]);
    std::fs::create_dir_all(home()).and_then(|()| std::fs::write(&file, format!("{cfg:#}\n"))).map_err(|e| format!("{}: {e}", file.display()))
}

/// What the program printed.
fn output(command: &mut std::process::Command) -> Result<String, String> {
    let output = command.stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let errors = String::from_utf8_lossy(&output.stderr);
    Err(if errors.trim().is_empty() { output.status.to_string() } else { errors.trim().to_owned() })
}

#[cfg(target_os = "macos")]
/// Runs a program that reads its command from stdin, for what must not be seen in the list of processes.
pub fn run_with_input(exe: &str, args: &[&str], input: &str) -> Result<(), String> {
    let mut child = std::process::Command::new(exe).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    let written = std::io::Write::write_all(&mut child.stdin.take().unwrap(), input.as_bytes());
    let status = child.wait().map_err(|e| e.to_string())?;
    written.map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err(format!("{exe}: {status}")) }
}

// --- finished tasks -------------------------------------------------------------------------------------------------

/// A log to which qexec or gen adds a line for every finished task. Lines from before the start are skipped.
struct Journal {
    file: PathBuf,
    read: u64,
}

impl Journal {
    fn new(file: PathBuf) -> Self {
        Self { read: std::fs::metadata(&file).map_or(0, |m| m.len()), file }
    }

    fn read(&mut self) -> Vec<String> {
        let length = std::fs::metadata(&self.file).map_or(0, |m| m.len());
        if length <= self.read {
            self.read = length;
            return Vec::new();
        }
        let mut new = Vec::new();
        let read = std::fs::File::open(&self.file).and_then(|mut f| {
            f.seek(SeekFrom::Start(self.read))?;
            f.read_to_end(&mut new)
        });
        let Some(end) = read.ok().and_then(|_| new.iter().rposition(|b| *b == b'\n')) else { return Vec::new() };
        self.read += end as u64 + 1;
        String::from_utf8_lossy(&new[..end]).lines().map(str::to_owned).collect()
    }
}

/// The title and the text of the notification about one line of a journal.
fn message(line: &str) -> Option<(String, String)> {
    let v: Value = serde_json::from_str(line).ok()?;
    let title = v["title"].as_str()?.to_owned();
    let Some(passed) = v["verifyPassed"].as_bool() else { return Some((title, "Готово".into())) };
    let n = |key: &str| v[key].as_u64().unwrap_or_default();
    let result = if passed { "Готово, проверка прошла." } else { "Проверка не прошла." };
    Some((title, format!("{result} {}, +{} −{}", files(n("files")), n("added"), n("deleted"))))
}

fn files(n: u64) -> String {
    let word = match (n % 10, n % 100) {
        (_, 11..=14) => "файлов",
        (1, _) => "файл",
        (2..=4, _) => "файла",
        _ => "файлов",
    };
    format!("{n} {word}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn finds_the_task_list_of_the_endpoint() {
        assert_eq!(tasks_url(&json!({ "url": "http://100.1.2.3:8080/" })), "http://100.1.2.3:8081");
        assert_eq!(tasks_url(&json!({ "url": "http://pc" })), "http://pc:81");
        assert_eq!(tasks_url(&json!({ "url": "http://pc:1", "tasksUrl": "http://pc:9/tasks" })), "http://pc:9");
    }

    #[test]
    fn only_windows_computers_that_are_online_can_be_the_desktop() {
        let status = json!({ "Peer": {
            "a": { "HostName": "pc", "OS": "windows", "Online": true, "TailscaleIPs": ["100.1.1.1", "fd7a::1"] },
            "b": { "HostName": "old", "OS": "windows", "Online": false, "TailscaleIPs": ["100.1.1.2"] },
            "c": { "HostName": "phone", "OS": "iOS", "Online": true, "TailscaleIPs": ["100.1.1.3"] } } });
        assert_eq!(peers(&status), [("100.1.1.1".into(), "pc".into())]);
        assert!(peers(&Value::Null).is_empty());
    }

    #[test]
    fn says_how_a_task_ended() {
        let line = r#"{"title":"Правка","verifyPassed":true,"files":4,"added":120,"deleted":35}"#;
        assert_eq!(message(line), Some(("Правка".into(), "Готово, проверка прошла. 4 файла, +120 −35".into())));
        assert_eq!(message(r#"{"title":"Правка","verifyPassed":false,"files":11}"#).unwrap().1, "Проверка не прошла. 11 файлов, +0 −0");
        assert_eq!(message(r#"{"title":"Картинка: кот","seconds":3}"#).unwrap().1, "Готово");
        assert_eq!(message(r#"{"kind":"image"}"#), None);
        assert_eq!([1, 5, 12, 21, 22].map(files), ["1 файл", "5 файлов", "12 файлов", "21 файл", "22 файла"]);
    }

    #[test]
    fn reads_only_new_whole_lines_of_a_journal() {
        let file = std::env::temp_dir().join(format!("llm-manager-journal-{}", std::process::id()));
        std::fs::write(&file, "old\n").unwrap();
        let mut journal = Journal::new(file.clone());
        let add = |text: &str| std::fs::OpenOptions::new().append(true).open(&file).unwrap().write_all(text.as_bytes()).unwrap();
        assert!(journal.read().is_empty());
        add("one\ntwo\nthr");
        assert_eq!(journal.read(), ["one", "two"]);
        assert!(journal.read().is_empty());
        add("ee\n");
        assert_eq!(journal.read(), ["three"]);
        std::fs::remove_file(&file).unwrap();
        assert!(journal.read().is_empty());
    }

    #[test]
    fn reads_the_state_of_the_desktop() {
        let view = parse_state(r#"{"state":"paused","title":"Пауза","text":"t","button":"Вернуть модели","note":"","listTitle":"Ждут","rows":[["A","в очереди"]]}"#).unwrap();
        assert_eq!((view.state, view.title.as_str(), view.rows[0].status.as_str()), (State::Paused, "Пауза", "в очереди"));
        assert!(parse_state("").is_none());
    }
}
