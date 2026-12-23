//! Conversations with the local model. Each one is a file in ~/.llm-harness/chats, written when a question is asked and when
//! its answer ends. While a game runs nothing is sent: the question waits and goes out by itself after the game.

use crate::core;
use crate::watcher::State;
use crate::{ChatRow, RowKind, SavedChat};
use serde_json::{Value, json};
use slint::{Model, StyledText, VecModel};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How often a growing answer is shown.
const FLUSH: Duration = Duration::from_millis(80);
/// How long after a broken answer a pause of the models can still be its reason: a client asks for the state every 2 s.
const LATE_PAUSE: Duration = Duration::from_secs(20);
/// The window shows Markdown without these.
const SYSTEM: &str = "Answer in the language of the question. Format with simple Markdown: no HTML, no LaTeX, no images.";

/// Where the model is.
#[derive(Clone)]
pub enum Source {
    /// This computer, with its folder.
    Server(PathBuf),
    Client,
}

struct Target {
    url: String,
    model: String,
    key: Result<String, String>,
}

impl Source {
    /// The name of the model, None while nothing is set up.
    pub fn model(&self) -> Option<String> {
        let name = match self {
            Self::Server(root) => core::text(&core::read_config(root).ok()?["alias"]),
            Self::Client => core::text(&crate::client::endpoint()?["model"]),
        };
        Some(name).filter(|n| !n.is_empty())
    }

    /// Reading the key may run a program.
    fn target(&self) -> Result<Target, String> {
        match self {
            Self::Server(root) => {
                let cfg = core::read_config(root)?;
                Ok(Target { url: format!("http://127.0.0.1:{}", core::port(&cfg)?), model: core::text(&cfg["alias"]), key: crate::watcher::read_key(&cfg) })
            }
            Self::Client => {
                let endpoint = crate::client::endpoint().ok_or("Компьютер ещё не подключён к ПК.")?;
                let url = core::text(&endpoint["url"]).trim_end_matches('/').to_owned();
                Ok(Target { url, model: core::text(&endpoint["model"]), key: crate::client::read_key(&endpoint) })
            }
        }
    }
}

/// "qwen4-35b-a3b" -> "Qwen"
pub fn short_name(model: &str) -> String {
    let word: String = model.chars().take_while(|c| c.is_alphabetic()).collect();
    let mut letters = word.chars();
    letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_else(|| "модель".into())
}

fn allowed(state: State) -> bool {
    !matches!(state, State::Game | State::Cooldown | State::Paused)
}

#[derive(Debug, PartialEq)]
pub enum Event {
    Thinking,
    Text(String),
    Done,
    /// The connection broke or the server refused; a game may be the reason.
    Broken(String),
    Failed(String),
}

enum Phase {
    Idle,
    /// For the end of a game or of a pause.
    Waiting,
    Running { stop: Arc<AtomicBool>, thinking: bool },
    Failed { text: String, broken: bool, at: Instant },
}

struct Message {
    mine: bool,
    text: String,
}

impl Message {
    fn json(&self) -> Value {
        json!({ "role": if self.mine { "user" } else { "assistant" }, "content": self.text })
    }
}

pub struct Chat {
    pub source: Option<Source>,
    messages: Vec<Message>,
    phase: Phase,
    state: State,
    /// Of the running request: events of an earlier one are ignored.
    id: u64,
    pub rows: Rc<VecModel<ChatRow>>,
    folder: PathBuf,
    /// Of this conversation, from its first question on.
    file: Option<PathBuf>,
}

impl Chat {
    pub fn new() -> Self {
        Self { source: None, messages: Vec::new(), phase: Phase::Idle, state: State::Free, id: 0, rows: Rc::default(), folder: crate::client::home().join("chats"), file: None }
    }

    pub fn busy(&self) -> bool {
        matches!(self.phase, Phase::Waiting | Phase::Running { .. })
    }

    pub fn send(&mut self, text: &str) {
        let text = text.trim();
        if self.busy() || text.is_empty() {
            return;
        }
        self.messages.push(Message { mine: true, text: text.into() });
        self.save();
        self.ask();
    }

    /// The last question once more.
    pub fn retry(&mut self) {
        if matches!(self.phase, Phase::Failed { .. }) {
            self.ask();
        }
    }

    /// Gives back a question that has no answer yet.
    pub fn stop(&mut self) -> Option<String> {
        self.cancel();
        let question = self.messages.pop_if(|m| m.mine).map(|m| m.text);
        self.save();
        self.show();
        question
    }

    /// A new conversation. The old one stays on the disk.
    pub fn clear(&mut self) {
        self.leave();
        self.messages.clear();
        self.file = None;
        self.show();
    }

    /// Keeps what has been answered so far.
    fn leave(&mut self) {
        let running = matches!(self.phase, Phase::Running { .. });
        self.cancel();
        if running {
            self.save();
        }
    }

    /// Goes on with a saved conversation.
    pub fn open(&mut self, id: &str) {
        let file = self.folder.join(format!("{id}.json"));
        if self.file.as_ref() == Some(&file) {
            return;
        }
        let messages = match load(&file) {
            Ok(messages) => messages,
            Err(e) => return self.log(&format!("could not read {}: {e}", file.display())),
        };
        self.leave();
        self.messages = messages;
        self.file = Some(file);
        if self.messages.last().is_some_and(|m| m.mine) {
            self.phase = Phase::Failed { text: "Этот вопрос остался без ответа.".into(), broken: false, at: Instant::now() };
        }
        self.show();
    }

    /// The saved conversations, the latest first.
    pub fn saved(&self) -> Vec<SavedChat> {
        let files = std::fs::read_dir(&self.folder).into_iter().flatten().flatten().map(|entry| entry.path());
        let mut found: Vec<_> = files
            .filter(|file| file.extension().is_some_and(|e| e == "json"))
            .filter_map(|file| {
                let changed = file.metadata().and_then(|m| m.modified()).ok()?;
                let title = title(&load(&file).ok()?)?;
                Some((changed, file.file_stem()?.to_str()?.to_owned(), title))
            })
            .collect();
        found.sort_by(|a, b| b.cmp(a));
        let row = |(changed, id, title): (SystemTime, String, String)| SavedChat {
            id: id.into(),
            title: title.into(),
            age: age(changed.elapsed().unwrap_or_default()).into(),
        };
        found.into_iter().map(row).collect()
    }

    fn save(&mut self) {
        if self.messages.is_empty() {
            // Its only question was taken back.
            if let Some(file) = self.file.take() {
                let _ = std::fs::remove_file(file);
            }
            return;
        }
        let folder = &self.folder;
        let file = self.file.get_or_insert_with(|| {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
            folder.join(format!("{now}.json"))
        });
        if let Err(e) = write(file, &self.messages) {
            let text = format!("could not save the chat to {}: {e}", file.display());
            self.log(&text);
        }
    }

    fn log(&self, text: &str) {
        match &self.source {
            Some(Source::Server(root)) => crate::watcher::log_event(root, text),
            _ => crate::client::log(text),
        }
    }

    fn cancel(&mut self) {
        if let Phase::Running { stop, .. } = &self.phase {
            stop.store(true, Ordering::Relaxed);
        }
        self.phase = Phase::Idle;
        self.id += 1;
    }

    /// The watcher says what the models do.
    pub fn set_state(&mut self, state: State) {
        let changed = self.state != state;
        self.state = state;
        match &self.phase {
            Phase::Waiting if allowed(state) => self.ask(),
            Phase::Failed { broken: true, at, .. } if !allowed(state) && at.elapsed() < LATE_PAUSE => {
                self.messages.pop_if(|m| !m.mine);
                self.phase = Phase::Waiting;
                self.show();
            }
            Phase::Waiting | Phase::Running { .. } if changed => self.show(),
            _ => {}
        }
    }

    fn ask(&mut self) {
        self.cancel();
        // What came before the answer broke off.
        self.messages.pop_if(|m| !m.mine);
        let Some(source) = self.source.clone() else { return };
        if !allowed(self.state) {
            self.phase = Phase::Waiting;
            return self.show();
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.phase = Phase::Running { stop: stop.clone(), thinking: false };
        self.show();
        let id = self.id;
        let mut messages = vec![json!({ "role": "system", "content": SYSTEM })];
        messages.extend(self.messages.iter().map(Message::json));
        std::thread::spawn(move || {
            let send = |event| crate::with_ui(move |ui| ui.chat_event(id, event));
            let last = request(&source, messages, &stop, &send);
            send(last);
        });
    }

    pub fn event(&mut self, id: u64, event: Event) {
        let Phase::Running { thinking, .. } = &mut self.phase else { return };
        if id != self.id {
            return;
        }
        let ended = !matches!(event, Event::Thinking | Event::Text(_));
        match event {
            Event::Thinking => *thinking = true,
            Event::Text(text) => match self.messages.last_mut().filter(|m| !m.mine) {
                Some(answer) => answer.text += &text,
                None => self.messages.push(Message { mine: false, text }),
            },
            Event::Done if self.messages.last().is_some_and(|m| m.mine) => {
                self.phase = Phase::Failed { text: "Модель ничего не ответила.".into(), broken: false, at: Instant::now() };
            }
            Event::Done => self.phase = Phase::Idle,
            Event::Broken(_) if !allowed(self.state) => {
                self.messages.pop_if(|m| !m.mine);
                self.phase = Phase::Waiting;
            }
            Event::Broken(text) => self.phase = Phase::Failed { text, broken: true, at: Instant::now() },
            Event::Failed(text) => self.phase = Phase::Failed { text, broken: false, at: Instant::now() },
        }
        if ended {
            self.save();
        }
        self.show();
    }

    /// Changes only the rows that differ, so that a long conversation is not laid out anew for every word.
    fn show(&self) {
        let mut rows = Vec::new();
        for (i, message) in self.messages.iter().enumerate() {
            if message.mine {
                rows.push(row(RowKind::Question, &message.text));
                continue;
            }
            rows.extend(answer_rows(&message.text));
            if i + 1 < self.messages.len() || matches!(self.phase, Phase::Idle) {
                rows.push(row(RowKind::Copy, &message.text));
            }
        }
        match &self.phase {
            Phase::Waiting => rows.push(row(RowKind::Wait, match self.state {
                State::Paused => "Модели на паузе. Отвечу, когда вы их вернёте.",
                _ => "Идёт игра. Отвечу через пару минут после неё.",
            })),
            Phase::Running { thinking, .. } if self.messages.last().is_some_and(|m| m.mine) => {
                rows.push(row(RowKind::Wait, if *thinking { "Думает…" } else if self.state == State::Ready { "Отправлено…" } else { "Загружаю модель, это до 15 секунд…" }));
            }
            Phase::Failed { text, .. } => rows.push(row(RowKind::Error, text)),
            _ => {}
        }
        while self.rows.row_count() > rows.len() {
            self.rows.remove(self.rows.row_count() - 1);
        }
        for (i, new) in rows.into_iter().enumerate() {
            match self.rows.row_data(i) {
                Some(old) if old.kind == new.kind && old.plain == new.plain => {}
                Some(_) => self.rows.set_row_data(i, new),
                None => self.rows.push(new),
            }
        }
    }
}

// --- on the disk ----------------------------------------------------------------------------------------------------

/// The file is replaced as a whole: a crash leaves the old one.
fn write(file: &Path, messages: &[Message]) -> std::io::Result<()> {
    let messages: Vec<_> = messages.iter().map(Message::json).collect();
    std::fs::create_dir_all(file.parent().unwrap())?;
    let new = file.with_extension("new");
    std::fs::write(&new, format!("{:#}\n", json!({ "messages": messages })))?;
    std::fs::rename(new, file)
}

fn load(file: &Path) -> Result<Vec<Message>, String> {
    let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
    let chat: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let messages = chat["messages"].as_array().ok_or("no messages")?;
    Ok(messages.iter().map(|m| Message { mine: m["role"] == "user", text: core::text(&m["content"]) }).collect())
}

/// The first line of the first question.
fn title(messages: &[Message]) -> Option<String> {
    let question = &messages.iter().find(|m| m.mine)?.text;
    Some(question.lines().next()?.chars().take(120).collect())
}

fn age(age: Duration) -> String {
    match age.as_secs() / 60 {
        0 => "только что".into(),
        m @ 1..60 => format!("{m} мин назад"),
        m @ 60..1440 => format!("{} ч назад", m / 60),
        m => format!("{} дн. назад", m / 1440),
    }
}

// --- the request ----------------------------------------------------------------------------------------------------

fn request(source: &Source, messages: Vec<Value>, stop: &AtomicBool, send: &impl Fn(Event)) -> Event {
    let (target, key) = match source.target().and_then(|t| t.key.clone().map(|key| (t, key))) {
        Ok(found) => found,
        Err(e) => return Event::Failed(e),
    };
    let body = json!({ "model": target.model, "messages": messages, "stream": true });
    let config = ureq::Agent::config_builder().proxy(None).http_status_as_error(false);
    // The first answer may wait for the model to load.
    let config = config.timeout_connect(Some(Duration::from_secs(8))).timeout_recv_response(Some(Duration::from_secs(300)));
    let agent: ureq::Agent = config.build().into();
    let url = format!("{}/v1/chat/completions", target.url);
    let mut answer = match agent.post(&url).header("Authorization", &format!("Bearer {key}")).content_type("application/json").send(body.to_string()) {
        Ok(answer) => answer,
        Err(_) => return Event::Broken("Модель не отвечает. Проверьте, что ПК включён.".into()),
    };
    match answer.status().as_u16() {
        200 => read(BufReader::new(answer.body_mut().as_reader()), stop, send),
        401 | 403 => Event::Failed("Ключ не подошёл. Подключите этот компьютер заново в окне LLM Manager.".into()),
        status => {
            let text = answer.body_mut().read_to_string().unwrap_or_default();
            if text.contains("exceed_context") || text.contains("context size") {
                return Event::Failed("Разговор стал слишком длинным. Начните новый.".into());
            }
            Event::Broken(format!("Модель не ответила (код {status})."))
        }
    }
}

/// The stream of the answer, until its last event.
fn read(stream: impl BufRead, stop: &AtomicBool, send: &impl Fn(Event)) -> Event {
    let (mut text, mut thinking, mut ended) = (String::new(), false, false);
    let mut shown: Option<Instant> = None;
    for line in stream.lines() {
        if stop.load(Ordering::Relaxed) {
            return Event::Done; // closes the connection, and the server stops too
        }
        let Ok(line) = line else { break };
        let Some(data) = line.strip_prefix("data:").map(str::trim) else { continue };
        if data == "[DONE]" {
            ended = true;
            break;
        }
        let Ok(data) = serde_json::from_str::<Value>(data) else { continue };
        if data["error"].is_object() {
            break;
        }
        let choice = &data["choices"][0];
        if !thinking && choice["delta"]["reasoning_content"].as_str().is_some_and(|t| !t.is_empty()) {
            thinking = true;
            send(Event::Thinking);
        }
        text += choice["delta"]["content"].as_str().unwrap_or_default();
        ended |= choice["finish_reason"].is_string();
        if !text.is_empty() && shown.is_none_or(|at| at.elapsed() >= FLUSH) {
            send(Event::Text(std::mem::take(&mut text)));
            shown = Some(Instant::now());
        }
    }
    if !text.is_empty() {
        send(Event::Text(text));
    }
    if ended { Event::Done } else { Event::Broken("Ответ оборвался.".into()) }
}

// --- Markdown -------------------------------------------------------------------------------------------------------

#[derive(Debug, PartialEq)]
enum Part {
    Text(String),
    Heading(String),
    Code(String),
}

fn row(kind: RowKind, plain: &str) -> ChatRow {
    ChatRow { kind, plain: plain.into(), text: StyledText::default() }
}

fn answer_rows(answer: &str) -> Vec<ChatRow> {
    let show = |part: Part| match part {
        Part::Heading(text) => row(RowKind::Heading, &text),
        Part::Code(text) => row(RowKind::Code, &text),
        Part::Text(text) => {
            // What Slint cannot show is shown as it is written.
            let styled = StyledText::from_markdown(&escape(&text)).unwrap_or_else(|_| StyledText::from_plain_text(&text));
            ChatRow { text: styled, ..row(RowKind::Text, &text) }
        }
    };
    parts(answer).into_iter().map(show).collect()
}

/// Splits an answer, also one that is still being written, into what the window shows one under another. Slint formats
/// only text, lists and links, so headings, code and tables are rows of their own.
fn parts(answer: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut text: Vec<&str> = Vec::new();
    let mut lines = answer.lines().peekable();
    fn flush(text: &mut Vec<&str>, parts: &mut Vec<Part>) {
        let joined = text.join("\n");
        text.clear();
        if !joined.trim().is_empty() {
            parts.push(Part::Text(joined.trim_end().trim_start_matches('\n').into()));
        }
    }
    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        let fence = trimmed.chars().take_while(|c| *c == '`').count();
        if fence >= 3 && !trimmed[fence..].contains('`') {
            flush(&mut text, &mut parts);
            let mut code = Vec::new();
            for line in lines.by_ref() {
                let end = line.trim();
                if end.len() >= fence && end.bytes().all(|b| b == b'`') {
                    break;
                }
                // Code inside a list is indented like the list.
                let spaces = line.len() - line.trim_start_matches(' ').len();
                code.push(&line[spaces.min(indent)..]);
            }
            parts.push(Part::Code(code.join("\n")));
        } else if trimmed.starts_with('|') {
            flush(&mut text, &mut parts);
            let mut table = vec![trimmed];
            while let Some(line) = lines.next_if(|l| l.trim_start().starts_with('|')) {
                table.push(line.trim_start());
            }
            parts.push(Part::Code(align(&table)));
        } else if let Some(title) = heading(line) {
            flush(&mut text, &mut parts);
            parts.push(Part::Heading(title));
        } else if indent < 4 && trimmed.len() >= 3 && ['-', '*', '_'].iter().any(|c| trimmed.trim_end().chars().all(|t| t == *c)) {
            flush(&mut text, &mut parts); // a line across the page
        } else if trimmed.is_empty() {
            // Indented text after an empty line belongs to the list above.
            if lines.peek().is_some_and(|next| next.starts_with([' ', '\t'])) { text.push("") } else { flush(&mut text, &mut parts) }
        } else {
            text.push(line.strip_prefix("> ").unwrap_or(line));
        }
    }
    flush(&mut text, &mut parts);
    parts
}

fn heading(line: &str) -> Option<String> {
    let level = line.bytes().take_while(|b| *b == b'#').count();
    let title = line[level..].strip_prefix(' ').filter(|_| (1..=6).contains(&level))?;
    Some(title.trim().trim_end_matches('#').trim_end().replace("**", "").replace('`', ""))
}

/// A table in letters of one width.
fn align(lines: &[&str]) -> String {
    let cells = |line: &&str| -> Vec<String> {
        line.trim().trim_matches('|').split('|').map(|c| c.trim().replace("**", "").replace('`', "")).collect()
    };
    let rule = |row: &Vec<String>| row.iter().all(|c| !c.is_empty() && c.chars().all(|c| matches!(c, '-' | ':')));
    let rows: Vec<_> = lines.iter().map(cells).filter(|r| !rule(r)).collect();
    let columns = rows.iter().map(Vec::len).max().unwrap_or_default();
    let width = |i: usize| rows.iter().filter_map(|r| r.get(i)).map(|c| c.chars().count()).max().unwrap_or_default();
    let widths: Vec<_> = (0..columns).map(width).collect();
    let line = |row: &Vec<String>| {
        let padded: Vec<_> = row.iter().zip(&widths).map(|(c, w)| format!("{c:<w$}")).collect();
        padded.join("  ").trim_end().to_owned()
    };
    let mut out: Vec<_> = rows.iter().map(line).collect();
    if out.len() > 1 {
        out.insert(1, "─".repeat(widths.iter().sum::<usize>() + 2 * columns.saturating_sub(1)));
    }
    out.join("\n")
}

/// Outside of `code` a "<" would start HTML and "![" a picture.
fn escape(text: &str) -> String {
    let mut code = false;
    let mut out = String::with_capacity(text.len());
    let mut letters = text.chars().peekable();
    while let Some(c) = letters.next() {
        match c {
            '`' => code = !code,
            '<' if !code => out.push('\\'),
            '!' if !code && letters.peek() == Some(&'[') => continue,
            _ => {}
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn splits_an_answer_into_rows() {
        let answer = "# Итог **важный**\nПервый\nабзац\n\n1. Раз\n\n   ещё о нём\n2. Два:\n   ```rust\n   fn a() {\n       b()\n   }\n   ```\n---\n| A | Бб |\n|---|:-:|\n| 1 | **2** |\nконец";
        let expected = [
            Part::Heading("Итог важный".into()),
            Part::Text("Первый\nабзац".into()),
            Part::Text("1. Раз\n\n   ещё о нём\n2. Два:".into()),
            Part::Code("fn a() {\n    b()\n}".into()),
            Part::Code("A  Бб\n─────\n1  2".into()),
            Part::Text("конец".into()),
        ];
        assert_eq!(parts(answer), expected);
        assert_eq!(parts("```\nне закрыт"), [Part::Code("не закрыт".into())]);
        assert!(parts("\n\n").is_empty());
    }

    #[test]
    fn slint_understands_what_models_write() {
        for text in ["**жирный** и `Vec<T>` и *курсив*", "a < b и Vec<T>", "- раз\n  - два\n- [ ] три", "1. Раз\n\n   ещё", "[ссылка](https://a.b) ![x](y)", "2 * 3 * 4, $x$ и ~~нет~~"] {
            assert!(StyledText::from_markdown(&escape(text)).is_ok(), "{text}: {:?}", StyledText::from_markdown(&escape(text)).err());
        }
    }

    fn events(stream: &str) -> (Vec<Event>, Event) {
        let seen = RefCell::new(Vec::new());
        let last = read(stream.as_bytes(), &AtomicBool::new(false), &|e| seen.borrow_mut().push(e));
        (seen.into_inner(), last)
    }

    #[test]
    fn reads_the_stream_of_an_answer() {
        let line = |delta: &str| format!("data: {{\"choices\":[{{\"delta\":{delta}}}]}}\n\n");
        let whole = format!("{}{}{}data: [DONE]\n\n", line(r#"{"reasoning_content":"hm"}"#), line(r#"{"content":"При"}"#), line(r#"{"content":"вет"}"#));
        assert_eq!(events(&whole), (vec![Event::Thinking, Event::Text("При".into()), Event::Text("вет".into())], Event::Done));
        let (seen, last) = events(&line(r#"{"content":"обор"}"#));
        assert_eq!(seen, [Event::Text("обор".into())]);
        assert!(matches!(last, Event::Broken(_)));
    }

    /// With a folder of its own that does not exist yet.
    fn test_chat(name: &str) -> Chat {
        let folder = std::env::temp_dir().join(format!("llm-chat-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        Chat { folder, ..Chat::new() }
    }

    #[test]
    fn conversations_are_kept_on_the_disk() {
        let mut chat = test_chat("kept");
        assert!(chat.saved().is_empty());
        chat.source = Some(Source::Server("/nowhere".into()));
        chat.set_state(State::Game);
        chat.send("Первый\nвопрос");
        // As after a restart in the middle of a game.
        let mut later = Chat { folder: chat.folder.clone(), ..Chat::new() };
        let saved = later.saved();
        assert_eq!((saved.len(), saved[0].title.as_str(), saved[0].age.as_str()), (1, "Первый", "только что"));
        later.open(&saved[0].id);
        assert!(matches!(later.phase, Phase::Failed { broken: false, .. }));
        assert_eq!(later.messages[0].text, "Первый\nвопрос");

        // An answer that is left in the middle keeps what is there.
        chat.set_state(State::Free);
        chat.event(chat.id, Event::Text("**ответ**".into()));
        chat.clear();
        assert!(chat.messages.is_empty() && chat.rows.row_count() == 0);
        chat.open(&saved[0].id);
        assert!(matches!(chat.phase, Phase::Idle));
        assert_eq!(chat.messages[1].text, "**ответ**");

        // It goes on in the same file; a new one gets its own, unless its question is taken back.
        chat.set_state(State::Game);
        chat.send("Ещё");
        assert_eq!(chat.saved().len(), 1);
        chat.clear();
        chat.send("Другой");
        assert_eq!(chat.saved().len(), 2);
        chat.stop();
        assert_eq!(chat.saved().len(), 1);
        std::fs::remove_dir_all(&chat.folder).unwrap();
    }

    #[test]
    fn tells_the_age() {
        assert_eq!([59, 60, 7200, 200_000].map(|s| age(Duration::from_secs(s))), ["только что", "1 мин назад", "2 ч назад", "2 дн. назад"]);
    }

    #[test]
    fn a_question_waits_for_the_end_of_a_game() {
        let mut chat = test_chat("waits");
        chat.source = Some(Source::Server("/nowhere".into()));
        chat.set_state(State::Game);
        chat.send(" Привет ");
        assert!(matches!(chat.phase, Phase::Waiting));
        chat.set_state(State::Cooldown);
        assert!(matches!(chat.phase, Phase::Waiting));
        chat.set_state(State::Free);
        assert!(matches!(chat.phase, Phase::Running { .. }));

        // A game starts in the middle of the answer; the client hears of it later.
        chat.event(chat.id, Event::Text("нача".into()));
        chat.event(chat.id, Event::Broken("x".into()));
        assert!(matches!(chat.phase, Phase::Failed { .. }));
        chat.set_state(State::Game);
        assert!(matches!(chat.phase, Phase::Waiting));
        assert_eq!(chat.messages.len(), 1); // the half of an answer is gone
        chat.set_state(State::Free);

        let old = chat.id;
        assert_eq!(chat.stop().as_deref(), Some("Привет"));
        chat.event(old, Event::Text("поздно".into()));
        assert!(chat.messages.is_empty() && !chat.busy() && chat.rows.row_count() == 0);
        std::fs::remove_dir_all(&chat.folder).unwrap();
    }

    #[test]
    fn names_the_model() {
        assert_eq!([short_name("qwen4-35b-a3b"), short_name("gemma-4-12b")], ["Qwen", "Gemma"]);
    }
}
