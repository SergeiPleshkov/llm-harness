//! A conversation with the local model, saved with every question and answer (history.rs). While a game runs nothing is
//! sent: the question waits and goes out by itself after the game.

use crate::core;
use crate::history::{Entry, History};
use crate::picture::Picture;
use crate::watcher::State;
use crate::{ChatRow, RowKind};
use serde_json::{Value, json};
use slint::{Model, StyledText, VecModel};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How often a growing answer is shown.
const FLUSH: Duration = Duration::from_millis(80);
/// How long after a broken answer a pause of the models can still be its reason: a client asks for the state every 2 s.
const LATE_PAUSE: Duration = Duration::from_secs(20);
/// In one question; they fit in a row of the smallest window.
const PICTURES: usize = 5;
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

pub struct Message {
    pub mine: bool,
    pub text: String,
    pub pictures: Vec<Picture>,
}

impl Message {
    fn for_model(&self) -> Value {
        let role = if self.mine { "user" } else { "assistant" };
        if self.pictures.is_empty() {
            return json!({ "role": role, "content": self.text });
        }
        let mut content: Vec<_> = self.pictures.iter().map(|p| json!({ "type": "image_url", "image_url": { "url": p.url() } })).collect();
        if !self.text.is_empty() {
            content.push(json!({ "type": "text", "text": self.text }));
        }
        json!({ "role": role, "content": content })
    }
}

pub struct Chat {
    pub source: Option<Source>,
    history: History,
    /// The file of this conversation, None before its first question.
    file: Option<u64>,
    /// The version of the file that `messages` come from.
    seen: Option<u64>,
    /// What went wrong beside the answers: a conversation was not saved, a picture not read.
    note: Option<String>,
    messages: Vec<Message>,
    /// The pictures of the question that is being written.
    draft: Vec<Picture>,
    phase: Phase,
    state: State,
    /// Of the running request: events of an earlier one are ignored.
    id: u64,
    pub rows: Rc<VecModel<ChatRow>>,
}

impl Chat {
    /// Goes on with the latest conversation.
    pub fn new(history: History) -> Self {
        let mut chat = Self {
            source: None,
            history,
            file: None,
            seen: None,
            note: None,
            messages: Vec::new(),
            draft: Vec::new(),
            phase: Phase::Idle,
            state: State::Free,
            id: 0,
            rows: Rc::default(),
        };
        if let Some(latest) = chat.history.list().first() {
            chat.open(latest.id);
        }
        chat
    }

    pub fn list(&self) -> Vec<Entry> {
        self.history.list()
    }

    /// Another conversation from the history.
    pub fn open(&mut self, file: u64) {
        if self.file == Some(file) {
            return self.refresh();
        }
        self.read(file);
    }

    fn read(&mut self, file: u64) {
        let seen = self.history.version(file);
        match self.history.load(file) {
            Ok(messages) => {
                self.cancel();
                self.seen = seen;
                (self.messages, self.file, self.note) = (messages, Some(file), None);
                if self.messages.last().is_some_and(|m| m.mine) {
                    self.phase = Phase::Failed { text: "На этот вопрос ещё нет ответа.".into(), broken: false, at: Instant::now() };
                }
            }
            Err(e) => self.note = Some(format!("Разговор не открылся: {e}")),
        }
        self.show();
    }

    /// Shows what another computer has added to this conversation.
    pub fn refresh(&mut self) {
        let Some(file) = self.file.filter(|_| !self.busy()) else { return };
        if self.history.version(file) == self.seen {
            return;
        }
        if self.history.list().iter().any(|e| e.id == file) { self.read(file) } else { self.clear() }
    }

    pub fn delete(&mut self, file: u64) {
        if self.file == Some(file) {
            self.clear();
        }
        if let Err(e) = self.history.delete(file) {
            self.note = Some(format!("Разговор не удалился: {e}"));
            self.show();
        }
    }

    fn save(&mut self) {
        let saved = if self.messages.is_empty() {
            self.file.take().map_or(Ok(()), |file| self.history.delete(file))
        } else {
            let file = *self.file.get_or_insert_with(|| self.history.new_id());
            self.history.save(file, &self.messages, self.seen).map(|(file, version)| (self.file, self.seen) = (Some(file), Some(version)))
        };
        self.note = saved.err().map(|e| format!("Разговор не сохранился: {e}"));
    }

    pub fn busy(&self) -> bool {
        matches!(self.phase, Phase::Waiting | Phase::Running { .. })
    }

    pub fn draft(&self) -> impl Iterator<Item = slint::Image> {
        self.draft.iter().map(Picture::image)
    }

    pub fn attach(&mut self, pictures: Vec<Result<Picture, String>>) {
        self.note = None;
        for picture in pictures {
            match picture {
                Ok(_) if self.draft.len() == PICTURES => self.note = Some(format!("В один вопрос помещается до {PICTURES} картинок.")),
                Ok(picture) => self.draft.push(picture),
                Err(e) => self.note = Some(e),
            }
        }
        self.show();
    }

    pub fn detach(&mut self, index: usize) {
        if index < self.draft.len() {
            self.draft.remove(index);
        }
    }

    pub fn send(&mut self, text: &str) {
        let text = text.trim();
        if self.busy() || text.is_empty() && self.draft.is_empty() {
            return;
        }
        self.refresh();
        let pictures = std::mem::take(&mut self.draft);
        self.messages.push(Message { mine: true, text: text.into(), pictures });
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
        let question = self.messages.pop_if(|m| m.mine).map(|m| {
            if self.draft.is_empty() {
                self.draft = m.pictures;
            }
            m.text
        });
        self.save();
        self.show();
        question
    }

    /// A new conversation; this one stays in the history.
    pub fn clear(&mut self) {
        self.cancel();
        self.messages.clear();
        (self.file, self.seen, self.note) = (None, None, None);
        self.show();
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
        self.save();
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
        messages.extend(self.messages.iter().map(Message::for_model));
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
        match event {
            Event::Thinking => *thinking = true,
            Event::Text(text) => match self.messages.last_mut().filter(|m| !m.mine) {
                Some(answer) => answer.text += &text,
                None => self.messages.push(Message { mine: false, text, pictures: Vec::new() }),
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
        if !matches!(self.phase, Phase::Running { .. }) {
            self.save();
        }
        self.show();
    }

    /// Changes only the rows that differ, so that a long conversation is not laid out anew for every word.
    fn show(&self) {
        let mut rows = Vec::new();
        for (i, message) in self.messages.iter().enumerate() {
            if message.mine {
                rows.extend(message.pictures.iter().map(|p| ChatRow { picture: p.image(), ..row(RowKind::Picture, &p.name) }));
                if !message.text.is_empty() {
                    rows.push(row(RowKind::Question, &message.text));
                }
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
        rows.extend(self.note.iter().map(|text| row(RowKind::Wait, text)));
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
            if text.contains("image input is not supported") {
                return Event::Failed("Эта модель не видит картинок. Начните новый разговор без них.".into());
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
    ChatRow { kind, plain: plain.into(), text: StyledText::default(), picture: Default::default() }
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
    use crate::picture::tests::sample;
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

    #[test]
    fn a_question_waits_for_the_end_of_a_game() {
        let folder = std::env::temp_dir().join(format!("llm-manager-chat-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let mut chat = Chat::new(History::new(folder.clone()));
        chat.source = Some(Source::Server("/nowhere".into()));
        chat.set_state(State::Game);
        chat.send(" Привет ");
        assert!(matches!(chat.phase, Phase::Waiting));
        // The program may end before the game does.
        let later = Chat::new(History::new(folder.clone()));
        assert!(later.messages.len() == 1 && matches!(later.phase, Phase::Failed { .. }));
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
        assert!(chat.list().is_empty());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn pictures_go_with_a_question() {
        let folder = std::env::temp_dir().join(format!("llm-manager-pictures-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let mut chat = Chat::new(History::new(folder.clone()));
        chat.source = Some(Source::Server("/nowhere".into()));
        chat.set_state(State::Game);
        chat.attach((0..7).map(|_| Ok(sample(4, 4))).collect());
        assert!(chat.draft.len() == PICTURES && chat.note.is_some());
        chat.detach(0);
        chat.send("");
        assert!(chat.draft.is_empty() && chat.messages[0].pictures.len() == 4);
        assert_eq!(chat.messages[0].for_model()["content"].as_array().unwrap().len(), 4);
        chat.stop();
        assert!(chat.draft.len() == 4 && chat.messages.is_empty());
        chat.send("что тут?");
        let content = chat.messages[0].for_model()["content"].clone();
        assert!(content[0]["image_url"]["url"].as_str().unwrap().starts_with("data:image/png;base64,") && content[4]["text"] == "что тут?");
        assert_eq!(Chat::new(History::new(folder.clone())).messages[0].pictures.len(), 4);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn conversations_are_kept_and_opened_again() {
        let folder = std::env::temp_dir().join(format!("llm-manager-chats-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let mut chat = Chat::new(History::new(folder.clone()));
        chat.source = Some(Source::Server("/nowhere".into()));
        for text in ["раз", "два"] {
            chat.clear();
            chat.send(text);
            chat.event(chat.id, Event::Text(format!("ответ на {text}")));
            chat.event(chat.id, Event::Done);
        }
        let first = chat.list().iter().find(|e| e.title == "раз").unwrap().id;
        chat.open(first);
        assert_eq!(chat.messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["раз", "ответ на раз"]);
        chat.delete(first);
        assert!(chat.messages.is_empty());
        let again = Chat::new(History::new(folder.clone()));
        assert_eq!((again.messages.len(), again.list().len(), again.messages[1].text.as_str()), (2, 1, "ответ на два"));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn names_the_model() {
        assert_eq!([short_name("qwen4-35b-a3b"), short_name("gemma-4-12b")], ["Qwen", "Gemma"]);
    }
}
