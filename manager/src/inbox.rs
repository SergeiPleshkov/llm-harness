//! What other machines may ask, on the port after llama-swap's. Listens on 127.0.0.1; "tailscale serve" passes the
//! laptop's requests. With the API key:
//!   - `POST /tasks`: what qexec and gen say about their tasks;
//!   - `GET /state`: what the window shows, `GET /state?open` while the laptop's window is open;
//!   - `POST /action`: `pause`, `resume` or `retry`, the button of the laptop's window;
//!   - `GET /chats`, `GET` and `POST /chats/<file>`: the conversations of the chat, see sync.rs.
//!
//! Without the key: `GET /hello`, by which a laptop finds this PC, and `POST /pair`. That one shows a question in the
//! window here, and the laptop gets the key only after the user has agreed.

use crate::history::{self, History};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Error, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const MAX_HEAD: u64 = 8192;
const MAX_BODY: usize = 4096;
/// A conversation or a file of it: 3D models are the biggest.
const MAX_CHAT: usize = crate::client::LARGEST;
const CHAT_TIMEOUT: Duration = crate::client::TRANSFER;
const MAX_CLIENTS: usize = 8;
const TIMEOUT: Duration = Duration::from_secs(3);
/// A laptop asks every second or two; one that stopped asking has given up.
const PAIR_SILENCE: Duration = Duration::from_secs(10);
const WATCH_SILENCE: Duration = Duration::from_secs(8);
/// A web page cannot send this header to another address, so it cannot make the question appear.
pub const PAIR_HEADER: &str = "x-llm-harness";

#[derive(Debug, PartialEq)]
pub enum Post {
    Task(String),
    Pause(bool),
    Retry,
}

struct Pairing {
    id: String,
    name: String,
    seen: Instant,
    answer: Option<bool>,
}

#[derive(Default)]
struct Shared {
    state: String,
    watched: Option<Instant>,
    pairing: Option<Pairing>,
}

pub struct Inbox {
    pub posts: Receiver<Post>,
    shared: Arc<Mutex<Shared>>,
}

impl Inbox {
    pub fn publish(&self, state: String) {
        lock(&self.shared).state = state;
    }

    /// Is the window open on a laptop?
    pub fn watched(&self) -> bool {
        lock(&self.shared).watched.is_some_and(|at| at.elapsed() < WATCH_SILENCE)
    }

    /// The laptop that waits for an answer: its name and the code it shows.
    pub fn pairing(&self) -> Option<(String, String)> {
        let shared = lock(&self.shared);
        let pairing = shared.pairing.as_ref().filter(|p| p.answer.is_none() && p.seen.elapsed() < PAIR_SILENCE)?;
        Some((pairing.name.clone(), pair_code(&pairing.id)))
    }

    /// `code` is the one the user saw: another laptop may have taken the place since.
    pub fn answer_pairing(&self, code: &str, accept: bool) {
        if let Some(pairing) = lock(&self.shared).pairing.as_mut().filter(|p| pair_code(&p.id) == code) {
            pairing.answer = Some(accept);
        }
    }
}

/// Four digits both sides show, so that the user agrees to the right laptop.
pub fn pair_code(id: &str) -> String {
    format!("{:04}", u32::from_str_radix(id.get(..8).unwrap_or_default(), 16).unwrap_or_default() % 10000)
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

/// Listens until the process ends.
/// `model` tells a new client what is served: `{ model, context }`.
pub fn start(port: u16, key: &str, model: Value, history: History) -> std::io::Result<Inbox> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    let (tx, posts) = sync_channel(200);
    let shared = Arc::new(Mutex::new(Shared::default()));
    let server = Arc::new(Server { key: key.to_owned(), model, posts: tx, shared: shared.clone(), history });
    let clients = Arc::new(AtomicUsize::new(0));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else {
                std::thread::sleep(Duration::from_millis(500));
                continue;
            };
            if clients.load(Ordering::Relaxed) >= MAX_CLIENTS {
                continue;
            }
            clients.fetch_add(1, Ordering::Relaxed);
            let (server, clients) = (server.clone(), clients.clone());
            std::thread::spawn(move || {
                let _ = server.serve(stream); // a broken request is the client's problem
                clients.fetch_sub(1, Ordering::Relaxed);
            });
        }
    });
    Ok(Inbox { posts, shared })
}

/// One limit for the whole request: a client that sends a byte at a time must not hold its place.
struct Timed {
    stream: TcpStream,
    until: Instant,
}

impl Read for Timed {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(left))?;
        self.stream.read(buffer)
    }
}

struct Request {
    line: String,
    authorization: String,
    pair_header: bool,
    body: Vec<u8>,
}

struct Server {
    key: String,
    model: Value,
    posts: SyncSender<Post>,
    shared: Arc<Mutex<Shared>>,
    history: History,
}

impl Server {
    fn serve(&self, mut stream: TcpStream) -> std::io::Result<()> {
        stream.set_write_timeout(Some(TIMEOUT))?;
        let mut reader = BufReader::new(Timed { stream: stream.try_clone()?, until: Instant::now() + TIMEOUT });
        let (mut request, length) = read_head(&mut reader)?;
        let chats = request.line.split(' ').nth(1).is_some_and(|path| path.starts_with("/chats")) && self.allows(&request);
        if chats {
            reader.get_mut().until += CHAT_TIMEOUT;
        }
        let (status, body) = match length.filter(|n| *n <= if chats { MAX_CHAT } else { MAX_BODY }) {
            Some(length) => {
                request.body.resize(length, 0);
                reader.read_exact(&mut request.body)?;
                if chats { self.chats(&request) } else { self.answer(&request) }
            }
            None => ("400 Bad Request", Vec::new()),
        };
        let head = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        stream.write_all(head.as_bytes())?;
        stream.write_all(&body)?;
        // Closing with unread data would reset the connection, and the client might lose the answer.
        stream.shutdown(std::net::Shutdown::Write)?;
        std::io::copy(&mut reader.take(65536), &mut std::io::sink())?;
        Ok(())
    }

    fn allows(&self, request: &Request) -> bool {
        same(&request.authorization, &format!("Bearer {}", self.key))
    }

    fn chats(&self, request: &Request) -> (&'static str, Vec<u8>) {
        let mut words = request.line.split(' ');
        let (method, path) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
        if (method, path) == ("GET", "/chats") {
            let chat = |e: history::Entry| json!({ "id": e.id, "updated": e.updated, "deleted": e.deleted, "pictures": self.history.pictures(e.id), "wanted": self.history.wanted(e.id) });
            return ("200 OK", self.history.all().into_iter().map(chat).collect::<Value>().to_string().into());
        }
        let (file, was) = path.trim_start_matches("/chats/").split_once("?was=").unwrap_or((path.trim_start_matches("/chats/"), "0"));
        let answer = match (method, history::parse_name(file)) {
            ("GET", Some((id, None))) => self.history.read(id).map(|chat| ("200 OK", chat.to_string().into())),
            ("GET", Some((id, Some(picture)))) if !self.history.take_from_another(id, picture) => {
                self.history.want(id, picture); // another client may have it
                Err(String::new())
            }
            ("GET", Some((id, Some(picture)))) => std::fs::read(self.history.picture(id, picture)).map(|data| ("200 OK", data)).map_err(|e| e.to_string()),
            ("POST", Some((id, Some(picture)))) => {
                return match self.history.receive(id, picture, &request.body) {
                    Ok(()) => {
                        crate::with_ui(crate::Ui::chats_changed);
                        ("204 No Content", Vec::new())
                    }
                    Err(_) => ("500 Internal Server Error", Vec::new()),
                };
            }
            ("POST", Some((id, None))) => {
                let chat = serde_json::from_slice::<Value>(&request.body).ok().filter(|c| history::version_of(c).is_some());
                let (Some(chat), Ok(was)) = (chat, was.parse::<u64>()) else { return ("400 Bad Request", Vec::new()) };
                return match self.history.put(id, &chat, Some(was).filter(|v| *v > 0)) {
                    Ok(true) => {
                        crate::with_ui(crate::Ui::chats_changed);
                        ("204 No Content", Vec::new())
                    }
                    Ok(false) => ("409 Conflict", Vec::new()),
                    Err(_) => ("500 Internal Server Error", Vec::new()),
                };
            }
            _ => return ("400 Bad Request", Vec::new()),
        };
        answer.unwrap_or(("404 Not Found", Vec::new()))
    }

    fn answer(&self, request: &Request) -> (&'static str, Vec<u8>) {
        const BAD: &str = "400 Bad Request";
        let Ok(text) = std::str::from_utf8(&request.body) else { return (BAD, Vec::new()) };
        let line = request.line.as_str();
        let is = |start: &str| line.starts_with(start);
        if is("GET /hello ") {
            return ("200 OK", json!({ "app": "llm-manager", "version": env!("CARGO_PKG_VERSION") }).to_string().into());
        }
        if is("POST /pair ") {
            return if request.pair_header { self.pair(text) } else { (BAD, Vec::new()) };
        }
        if !self.allows(request) {
            return ("401 Unauthorized", Vec::new());
        }
        if is("GET /state ") || is("GET /state?open ") {
            let mut shared = lock(&self.shared);
            if is("GET /state?open ") {
                shared.watched = Some(Instant::now());
            }
            // By the number a client sees that conversations have changed.
            let state = shared.state.strip_prefix('{').map(|rest| format!("{{\"chats\":{},{rest}", history::revision()));
            return ("200 OK", state.unwrap_or_default().into());
        }
        let post = match text {
            "" => return (BAD, Vec::new()),
            body if is("POST /tasks ") => Post::Task(body.to_owned()),
            "pause" if is("POST /action ") => Post::Pause(true),
            "resume" if is("POST /action ") => Post::Pause(false),
            "retry" if is("POST /action ") => Post::Retry,
            _ => return (BAD, Vec::new()),
        };
        let _ = self.posts.try_send(post); // full: nobody has read the posts for a long time
        ("204 No Content", Vec::new())
    }

    fn pair(&self, body: &str) -> (&'static str, Vec<u8>) {
        let body = serde_json::from_str::<Value>(body).unwrap_or_default();
        let id = body["id"].as_str().unwrap_or_default();
        let name: String = body["name"].as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).take(40).collect();
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) || name.trim().is_empty() {
            return ("400 Bad Request", Vec::new());
        }
        let shared = &mut *lock(&self.shared);
        if shared.pairing.as_ref().is_some_and(|p| p.seen.elapsed() >= PAIR_SILENCE) {
            shared.pairing = None;
        }
        match &mut shared.pairing {
            Some(p) if p.id != id => ("409 Conflict", Vec::new()),
            Some(p) => {
                p.seen = Instant::now();
                match p.answer {
                    None => ("202 Accepted", Vec::new()),
                    Some(false) => ("403 Forbidden", Vec::new()),
                    Some(true) => {
                        shared.pairing = None; // the key is given once
                        ("200 OK", json!({ "key": self.key, "model": self.model["model"], "context": self.model["context"] }).to_string().into())
                    }
                }
            }
            none => {
                *none = Some(Pairing { id: id.into(), name, seen: Instant::now(), answer: None });
                ("202 Accepted", Vec::new())
            }
        }
    }
}

/// The request without its body, and the length of that; None: it cannot be right.
fn read_head(reader: &mut impl BufRead) -> std::io::Result<(Request, Option<usize>)> {
    let mut head = reader.by_ref().take(MAX_HEAD);
    let mut line = || -> std::io::Result<String> {
        let mut line = Vec::new();
        head.read_until(b'\n', &mut line)?;
        if line.pop() != Some(b'\n') {
            return Err(Error::from(ErrorKind::InvalidData)); // too long, or the client went away
        }
        Ok(String::from_utf8_lossy(&line).trim_end().to_owned())
    };
    let mut request = Request { line: line()?, authorization: String::new(), pair_header: false, body: Vec::new() };
    let mut length = Some(0);
    loop {
        let header = line()?;
        if header.is_empty() {
            break;
        }
        let Some((name, value)) = header.split_once(':') else { continue };
        match name.trim().to_ascii_lowercase().as_str() {
            "authorization" => request.authorization = value.trim().to_owned(),
            "content-length" => length = value.trim().parse::<usize>().ok(),
            PAIR_HEADER => request.pair_header = true,
            _ => {}
        }
    }
    Ok((request, length))
}

/// Takes the same time wherever the first difference is.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |diff, (a, b)| diff | (a ^ b)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(port: u16, request: &str, headers: &str, body: &str) -> (String, String) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let request = format!("{request} HTTP/1.1\r\nHost: x\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len());
        s.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).unwrap();
        (answer[9..12].to_owned(), answer.split_once("\r\n\r\n").unwrap().1.to_owned())
    }
    const KEY: &str = "Authorization: Bearer k\r\n";

    #[test]
    fn accepts_only_requests_with_the_key() {
        let inbox = start(18091, "k", Value::Null, History::new("/nowhere".into())).unwrap();
        inbox.publish("{\"state\":\"ready\"}".into());
        let status = |request: &str, headers: &str, body: &str| send(18091, request, headers, body).0;
        assert_eq!(status("POST /tasks", KEY, "{\"title\":\"Правка\"}"), "204");
        assert_eq!(status("POST /tasks", "Authorization: Bearer x\r\n", "{}"), "401");
        assert_eq!(status("POST /other", KEY, "{}"), "400");
        assert_eq!(status("POST /tasks", KEY, &"x".repeat(5000)), "400");
        assert_eq!(status("POST /action", "", "pause"), "401");
        assert_eq!(status("POST /action", KEY, "pause"), "204");
        assert_eq!(status("POST /action", KEY, "explode"), "400");
        assert_eq!(status("GET /state", "", ""), "401");
        assert_eq!(inbox.posts.try_iter().collect::<Vec<_>>(), [Post::Task("{\"title\":\"Правка\"}".into()), Post::Pause(true)]);
        let (status, state) = send(18091, "GET /state", KEY, "");
        assert!(status == "200" && state.starts_with("{\"chats\":") && state.ends_with(",\"state\":\"ready\"}"));
        assert!(!inbox.watched());
        send(18091, "GET /state?open", KEY, "");
        assert!(inbox.watched());
    }

    #[test]
    fn gives_the_key_only_after_the_answer() {
        let inbox = start(18093, "k", json!({ "model": "m", "context": 9 }), History::new("/nowhere".into())).unwrap();
        let ask = |id: &str| send(18093, "POST /pair", "X-LLM-Harness: 1\r\n", &json!({ "id": id, "name": "Mac\nBook" }).to_string());
        let (a, b) = ("0000002a".to_owned() + &"0".repeat(24), "f".repeat(32));
        assert_eq!(send(18093, "POST /pair", "", "{}").0, "400", "a web page cannot ask");
        assert_eq!(ask("short").0, "400");
        assert_eq!(ask(&a).0, "202");
        assert_eq!(inbox.pairing(), Some(("MacBook".into(), "0042".into())));
        assert_eq!(ask(&b).0, "409", "one at a time");
        inbox.answer_pairing("9999", true);
        assert_eq!(ask(&a).0, "202", "an answer to another code");
        inbox.answer_pairing("0042", true);
        assert_eq!(inbox.pairing(), None);
        assert_eq!(ask(&a), ("200".into(), "{\"key\":\"k\",\"model\":\"m\",\"context\":9}".into()));
        assert_eq!(ask(&a).0, "202", "the key is given once");
        inbox.answer_pairing("0042", false);
        assert_eq!(ask(&a), ("403".into(), String::new()));
    }
}
