//! Receives what qexec says about its tasks, on this PC or on the laptop: `POST /tasks` with the API key and a small JSON
//! body. Listens on 127.0.0.1; "tailscale serve" passes the laptop's posts.

use std::io::{BufRead, BufReader, Error, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::{Duration, Instant};

const MAX_HEAD: u64 = 8192;
const MAX_BODY: usize = 4096;
const MAX_CLIENTS: usize = 8;
const TIMEOUT: Duration = Duration::from_secs(3);

/// The bodies of accepted posts, in order. Listens until the process ends.
pub fn start(port: u16, key: &str) -> std::io::Result<Receiver<String>> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    let (tx, rx) = sync_channel(200);
    let authorization = format!("Bearer {key}");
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
            let (tx, authorization, clients) = (tx.clone(), authorization.clone(), clients.clone());
            std::thread::spawn(move || {
                let _ = serve(stream, &authorization, &tx); // a broken request is the client's problem
                clients.fetch_sub(1, Ordering::Relaxed);
            });
        }
    });
    Ok(rx)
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

fn serve(mut stream: TcpStream, authorization: &str, posts: &SyncSender<String>) -> std::io::Result<()> {
    stream.set_write_timeout(Some(TIMEOUT))?;
    let mut reader = BufReader::new(Timed { stream: stream.try_clone()?, until: Instant::now() + TIMEOUT });
    let status = match read_post(&mut reader, authorization)? {
        Ok(body) => {
            let _ = posts.try_send(body); // full: nobody has read the posts for a long time
            "204 No Content"
        }
        Err(status) => status,
    };
    stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes())?;
    // Closing with unread data would reset the connection, and the client might lose the answer.
    stream.shutdown(std::net::Shutdown::Write)?;
    std::io::copy(&mut reader.take(65536), &mut std::io::sink())?;
    Ok(())
}

fn read_post(reader: &mut impl BufRead, authorization: &str) -> std::io::Result<Result<String, &'static str>> {
    let mut head = reader.by_ref().take(MAX_HEAD);
    let mut line = || -> std::io::Result<String> {
        let mut line = Vec::new();
        head.read_until(b'\n', &mut line)?;
        if line.pop() != Some(b'\n') {
            return Err(Error::from(ErrorKind::InvalidData)); // too long, or the client went away
        }
        Ok(String::from_utf8_lossy(&line).trim_end().to_owned())
    };
    let request = line()?;
    let (mut allowed, mut length) = (false, None);
    loop {
        let header = line()?;
        if header.is_empty() {
            break;
        }
        let Some((name, value)) = header.split_once(':') else { continue };
        match name.trim().to_ascii_lowercase().as_str() {
            "authorization" => allowed = same(value.trim(), authorization),
            "content-length" => length = value.trim().parse::<usize>().ok(),
            _ => {}
        }
    }
    if !allowed {
        return Ok(Err("401 Unauthorized"));
    }
    let length = length.filter(|n| (1..=MAX_BODY).contains(n));
    let (true, Some(length)) = (request.starts_with("POST /tasks "), length) else { return Ok(Err("400 Bad Request")) };
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(String::from_utf8(body).map_err(|_| "400 Bad Request"))
}

/// Takes the same time wherever the first difference is.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |diff, (a, b)| diff | (a ^ b)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_posts_with_the_key() {
        let posts = start(18091, "k").unwrap();
        let send = |key: &str, path: &str, body: &str| {
            let mut s = TcpStream::connect(("127.0.0.1", 18091)).unwrap();
            let request = format!("POST {path} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {key}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
            s.write_all(request.as_bytes()).unwrap();
            let mut answer = String::new();
            s.read_to_string(&mut answer).unwrap();
            answer[9..12].to_owned()
        };
        assert_eq!(send("k", "/tasks", "{\"title\":\"Правка\"}"), "204");
        assert_eq!(send("x", "/tasks", "{}"), "401");
        assert_eq!(send("k", "/other", "{}"), "400");
        assert_eq!(send("k", "/tasks", &"x".repeat(5000)), "400");
        assert_eq!(posts.try_iter().collect::<Vec<_>>(), ["{\"title\":\"Правка\"}"]);
    }
}
