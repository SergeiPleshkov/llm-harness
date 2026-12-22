//! Talks to llama-swap. Requests run in the background; state changes arrive as events, so nothing has to be polled.

use std::io::{BufRead, BufReader};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;

#[derive(Default)]
struct Flags {
    connected: AtomicBool,
    stopped: AtomicBool,
}

pub struct SwapClient {
    url: String,
    authorization: String,
    flags: Arc<Flags>,
    pub events: Receiver<String>,
}

impl SwapClient {
    pub fn new(port: u16, key: &str) -> Self {
        let (tx, events) = channel();
        let client = Self { url: format!("http://127.0.0.1:{port}"), authorization: format!("Bearer {key}"), flags: Arc::default(), events };
        let (url, authorization, flags) = (format!("{}/api/events", client.url), client.authorization.clone(), client.flags.clone());
        std::thread::spawn(move || {
            while !flags.stopped.load(Ordering::Relaxed) {
                let _ = listen(&url, &authorization, &flags, &tx); // not up yet, or it has stopped: try again
                flags.connected.store(false, Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        client
    }

    pub fn connected(&self) -> bool {
        self.flags.connected.load(Ordering::Relaxed)
    }

    pub fn send(&self, method: &'static str, path: &str, timeout: Duration) -> Job<Result<String, String>> {
        self.request(method, path, None, timeout)
    }

    pub fn post(&self, path: &str, body: String, timeout: Duration) -> Job<Result<String, String>> {
        self.request("POST", path, Some(body), timeout)
    }

    fn request(&self, method: &'static str, path: &str, body: Option<String>, timeout: Duration) -> Job<Result<String, String>> {
        let (url, authorization) = (format!("{}{path}", self.url), self.authorization.clone());
        Job::start(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).timeout_global(Some(timeout)).build().into();
            let answer = match (method, body) {
                (_, Some(body)) => agent.post(&url).header("Authorization", &authorization).content_type("application/json").send(body),
                ("POST", _) => agent.post(&url).header("Authorization", &authorization).send_empty(),
                _ => agent.get(&url).header("Authorization", &authorization).call(),
            };
            answer.and_then(|mut a| a.body_mut().read_to_string()).map_err(|e| e.to_string())
        })
    }
}

impl Drop for SwapClient {
    /// The listening thread ends when llama-swap closes the connection.
    fn drop(&mut self) {
        self.flags.stopped.store(true, Ordering::Relaxed);
    }
}

fn listen(url: &str, authorization: &str, flags: &Flags, events: &Sender<String>) -> Result<(), Box<dyn std::error::Error>> {
    let limit = Some(Duration::from_secs(3));
    let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).timeout_connect(limit).timeout_recv_response(limit).build().into();
    let mut answer = agent.get(url).header("Authorization", authorization).call()?;
    flags.connected.store(true, Ordering::Relaxed);
    for line in BufReader::new(answer.body_mut().as_reader()).lines() {
        if let Some(data) = line?.strip_prefix("data:") {
            events.send(data.to_owned())?;
        }
    }
    Ok(())
}

/// Work on another thread; its result is picked up by a later tick.
pub struct Job<T>(Receiver<T>);

impl<T: Send + 'static> Job<T> {
    pub fn start(work: impl FnOnce() -> T + Send + 'static) -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || tx.send(work()));
        Self(rx)
    }

    /// None while it runs. Some(None) when it died without a result.
    pub fn poll(&self) -> Option<Option<T>> {
        match self.0.try_recv() {
            Ok(result) => Some(Some(result)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(None),
        }
    }
}
