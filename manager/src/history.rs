//! Conversations on the disk: one file for each in ~/.llm-harness/chats. The pictures of conversation 5, and
//! the videos, 3D models and sounds that were made in it, lie beside 5.json as 5-<name>. The server has all of them, and every client has a copy: see sync.rs. So the file of a deleted conversation
//! stays, without the messages, to tell the other computers.
//! The files themselves stay on the computer where they came into the conversation, until the user asks for a copy on
//! another one: `want`. The version of a conversation is the time of its last change.

use crate::chat::Message;
use crate::core;
use crate::media::Made;
use crate::picture::Picture;
use serde_json::{Value, json};
use std::io::ErrorKind;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

const TITLE: usize = 80;

/// The window, the server for the clients and the exchange with the server change the same files.
static LOCK: Mutex<()> = Mutex::new(());
static REVISION: LazyLock<AtomicU64> = LazyLock::new(|| AtomicU64::new(now()));

/// The files that a computer wants to have a copy of, by the folder of its conversations; until the program ends.
static WANTED: Mutex<BTreeMap<PathBuf, BTreeSet<(u64, String)>>> = Mutex::new(BTreeMap::new());

fn wanted() -> MutexGuard<'static, BTreeMap<PathBuf, BTreeSet<(u64, String)>>> {
    WANTED.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone)]
pub struct History {
    folder: PathBuf,
}

#[derive(Debug, PartialEq)]
pub struct Entry {
    pub id: u64,
    pub title: String,
    /// Milliseconds since 1970.
    pub updated: u64,
    pub deleted: bool,
}

/// Different after every change of a conversation, and after a restart.
pub fn revision() -> u64 {
    REVISION.load(Ordering::Relaxed)
}

fn changed() {
    REVISION.fetch_add(1, Ordering::Relaxed);
}

fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// LLM Manager 1.5 wrote seconds.
pub fn version_of(chat: &Value) -> Option<u64> {
    let updated = chat["updated"].as_u64()?;
    Some(if updated < 100_000_000_000 { updated * 1000 } else { updated })
}

/// The names of all its files.
pub fn pictures_of(chat: &Value) -> Vec<String> {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let messages = list(&chat["messages"]);
    let names = messages.iter().flat_map(|m| {
        let made = list(&m["made"]).into_iter().flat_map(|f| [f["name"].clone(), f["poster"].clone()]);
        list(&m["pictures"]).into_iter().chain(made)
    });
    names.filter_map(|n| n.as_str().map(Into::into)).collect()
}

/// "5.json" -> (5, None), "5-17.png" -> (5, "17.png"); None for any other name.
pub fn parse_name(file: &str) -> Option<(u64, Option<&str>)> {
    let number = |s: &str| if s.bytes().all(|b| b.is_ascii_digit()) { s.parse::<u64>().ok() } else { None };
    if let Some(id) = file.strip_suffix(".json") {
        return Some((number(id)?, None));
    }
    let (id, picture) = file.split_once('-')?;
    number([".png", ".jpg", ".mp4", ".glb", ".mp3"].iter().find_map(|ending| picture.strip_suffix(ending))?)?;
    Some((number(id)?, Some(picture)))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

impl History {
    pub fn new(folder: PathBuf) -> Self {
        Self { folder }
    }

    fn file(&self, id: u64) -> PathBuf {
        self.folder.join(format!("{id}.json"))
    }

    /// For a new conversation: the time in milliseconds, or the next number that is free.
    pub fn new_id(&self) -> u64 {
        let time = now();
        (time..).find(|id| !self.file(*id).exists()).unwrap_or(time)
    }

    /// The latest first.
    pub fn list(&self) -> Vec<Entry> {
        self.all().into_iter().filter(|e| !e.deleted).collect()
    }

    /// With the deleted ones. A file that cannot be read is left out.
    pub fn all(&self) -> Vec<Entry> {
        let files = std::fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let entry = |file: std::fs::DirEntry| {
            let path = file.path();
            let id = path.file_name()?.to_str()?.strip_suffix(".json")?.parse().ok()?;
            let chat = core::read_json(&path).ok()?;
            Some(Entry { id, title: core::text(&chat["title"]), updated: version_of(&chat)?, deleted: chat["deleted"] == true })
        };
        let mut entries: Vec<_> = files.filter_map(entry).collect();
        entries.sort_by_key(|e| std::cmp::Reverse((e.updated, e.id)));
        entries
    }

    pub fn load(&self, id: u64) -> Result<Vec<Message>, String> {
        let chat = core::read_json(&self.file(id))?;
        let messages = chat["messages"].as_array().into_iter().flatten();
        let picture = |name: &Value| {
            let name = name.as_str()?;
            match std::fs::read(self.picture(id, name)) {
                Err(e) if e.kind() == ErrorKind::NotFound => Some(Ok(Picture::missing(name))),
                Err(e) => Some(Err(format!("{name}: {e}"))),
                Ok(data) => Some(Picture::saved(name, data)),
            }
        };
        let made = |m: &Value| -> Option<Result<Made, String>> {
            let name = m["name"].as_str()?;
            // The names may come from another computer, and the window opens these files.
            parse_name(&format!("{id}-{name}"))?;
            let poster = m["poster"].as_str().filter(|p| parse_name(&format!("{id}-{p}")).is_some()).map(String::from);
            let is_picture = name.ends_with(".png") || name.ends_with(".jpg");
            let picture = match picture(&if is_picture { json!(name) } else { json!(poster) }).transpose() {
                Ok(picture) => picture.filter(|p| is_picture || !p.is_missing()),
                Err(e) => return Some(Err(e)),
            };
            let missing = !self.picture(id, name).exists();
            Some(Ok(Made { name: name.into(), tool: core::text(&m["tool"]), arguments: m["arguments"].clone(), data: None, picture, poster, missing }))
        };
        let message = |m: &Value| {
            let made = m["made"].as_array().into_iter().flatten().filter_map(made).collect::<Result<_, _>>()?;
            let pictures = m["pictures"].as_array().into_iter().flatten().filter_map(picture).collect::<Result<_, _>>()?;
            Ok(Message { mine: m["role"] == "user", text: core::text(&m["content"]), pictures, made })
        };
        messages.map(message).collect()
    }

    pub fn version(&self, id: u64) -> Option<u64> {
        version_of(&core::read_json(&self.file(id)).ok()?)
    }

    pub fn picture(&self, id: u64, name: &str) -> PathBuf {
        self.folder.join(format!("{id}-{name}"))
    }

    /// Deletes the pictures of a conversation, but not those with these names.
    fn delete_pictures(&self, id: u64, keep: &[String]) {
        for file in std::fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            let name = file.file_name();
            if name.to_str().and_then(|n| n.strip_prefix(&format!("{id}-"))).is_some_and(|n| !keep.iter().any(|k| k == n)) {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }

    /// The names of the pictures that are here.
    pub fn pictures(&self, id: u64) -> Vec<String> {
        let files = std::fs::read_dir(&self.folder).into_iter().flatten().flatten();
        files.filter_map(|f| parse_name(f.file_name().to_str()?).filter(|n| n.0 == id)?.1.map(Into::into)).collect()
    }

    /// The user wants this file here, and the frame that belongs to it. The next exchange brings it: see sync.rs.
    pub fn want(&self, id: u64, name: &str) {
        let Ok(chat) = self.read(id) else { return };
        let all = pictures_of(&chat);
        if !all.iter().any(|n| n == name) {
            return;
        }
        let made = chat["messages"].as_array().into_iter().flatten().flat_map(|m| m["made"].as_array().into_iter().flatten());
        let poster = made.filter(|f| f["name"] == name).find_map(|f| f["poster"].as_str());
        for name in poster.into_iter().chain([name]) {
            if parse_name(&format!("{id}-{name}")).is_some() && !self.take_from_another(id, name) && wanted().entry(self.folder.clone()).or_default().insert((id, name.into())) {
                changed();
            }
        }
    }

    /// The names of the files of a conversation that are wanted here.
    pub fn wanted(&self, id: u64) -> Vec<String> {
        wanted().get(&self.folder).into_iter().flatten().filter(|w| w.0 == id).map(|w| w.1.clone()).collect()
    }

    /// Is the file here? A conversation that split in two may have it under its other number.
    pub fn take_from_another(&self, id: u64, name: &str) -> bool {
        let file = self.picture(id, name);
        if file.exists() {
            return true;
        }
        let ending = format!("-{name}");
        let other = |f: &std::fs::DirEntry| f.file_name().to_str().is_some_and(|n| n.ends_with(&ending) && parse_name(n).is_some());
        let other = std::fs::read_dir(&self.folder).into_iter().flatten().flatten().find(other);
        other.is_some_and(|f| copy_whole(&f.path(), &file).is_ok())
    }

    /// A file that was asked for.
    pub fn receive(&self, id: u64, name: &str, data: &[u8]) -> Result<(), String> {
        self.write_picture(id, name, data)?;
        wanted().entry(self.folder.clone()).or_default().remove(&(id, name.into()));
        changed();
        Ok(())
    }

    /// As it is on the disk.
    pub fn read(&self, id: u64) -> Result<Value, String> {
        core::read_json(&self.file(id))
    }

    /// Takes a conversation from another computer, if it still has the version `was` here. Its pictures come first.
    pub fn put(&self, id: u64, chat: &Value, was: Option<u64>) -> Result<bool, String> {
        let _lock = lock();
        if self.version(id) != was {
            return Ok(false);
        }
        self.write(id, chat)?;
        Ok(true)
    }

    /// The same conversation once more, as a new one.
    pub fn copy(&self, id: u64) -> Result<u64, String> {
        let _lock = lock();
        let (chat, new) = (self.read(id)?, self.new_id());
        for name in self.pictures(id) {
            std::fs::copy(self.picture(id, &name), self.picture(new, &name)).map_err(|e| e.to_string())?;
        }
        self.write(new, &chat)?;
        Ok(new)
    }

    /// The old file stays whole until the new one is written.
    fn write(&self, id: u64, chat: &Value) -> Result<(), String> {
        let (file, new) = (self.file(id), self.folder.join(format!("{id}.new")));
        let written = std::fs::create_dir_all(&self.folder).and_then(|()| std::fs::write(&new, format!("{chat:#}\n"))).and_then(|()| std::fs::rename(&new, &file));
        written.map_err(|e| format!("{}: {e}", file.display()))?;
        self.delete_pictures(id, &pictures_of(chat));
        changed();
        Ok(())
    }

    pub fn write_picture(&self, id: u64, name: &str, data: &[u8]) -> Result<(), String> {
        let file = self.picture(id, name);
        if file.exists() {
            return Ok(());
        }
        // Never a half of a picture under its name.
        let new = self.folder.join(format!("{id}-{name}.new"));
        let written = std::fs::create_dir_all(&self.folder).and_then(|()| std::fs::write(&new, data)).and_then(|()| std::fs::rename(&new, &file));
        written.map_err(|e| format!("{}: {e}", file.display()))
    }

    /// `seen` is the version that `messages` go on from. When another computer has changed the conversation since, they
    /// become a conversation of their own. Returns the number and the version.
    pub fn save(&self, id: u64, messages: &[Message], seen: Option<u64>) -> Result<(u64, u64), String> {
        let _lock = lock();
        let current = self.version(id);
        let old = id;
        let id = if current.is_some() && current != seen { self.new_id() } else { id };
        let title = messages.first().and_then(|m| m.text.lines().next()).unwrap_or("Картинка");
        let title: String = title.chars().take(TITLE).collect();
        for picture in messages.iter().flat_map(|m| &m.pictures).filter(|p| !p.is_missing()) {
            self.write_picture(id, &picture.name, &picture.data)?;
        }
        for made in messages.iter().flat_map(|m| &m.made) {
            if let Some(picture) = made.picture.as_ref().filter(|p| !p.is_missing()) {
                self.write_picture(id, &picture.name, &picture.data)?;
            }
            if let Some(data) = &made.data {
                self.write_picture(id, &made.name, data)?;
            } else if id != old && made.picture.as_ref().is_none_or(|p| p.name != made.name) {
                let _ = std::fs::copy(self.picture(old, &made.name), self.picture(id, &made.name)); // the other computer may have deleted it
            }
        }
        let role = |m: &Message| if m.mine { "user" } else { "assistant" };
        let message = |m: &Message| {
            let mut message = json!({ "role": role(m), "content": m.text });
            if !m.pictures.is_empty() {
                message["pictures"] = m.pictures.iter().map(|p| p.name.as_str()).collect();
            }
            if !m.made.is_empty() {
                let made = |f: &Made| {
                    let mut file = json!({ "name": f.name, "tool": f.tool, "arguments": f.arguments });
                    if let Some(poster) = &f.poster {
                        file["poster"] = json!(poster);
                    }
                    file
                };
                message["made"] = m.made.iter().map(made).collect();
            }
            message
        };
        let messages: Vec<_> = messages.iter().map(message).collect();
        let updated = self.next_version(current);
        self.write(id, &json!({ "title": title, "updated": updated, "messages": messages }))?;
        Ok((id, updated))
    }

    fn next_version(&self, current: Option<u64>) -> u64 {
        now().max(current.unwrap_or_default() + 1)
    }

    pub fn delete(&self, id: u64) -> Result<(), String> {
        let _lock = lock();
        match self.version(id) {
            None if !self.file(id).exists() => Ok(()),
            current => self.write(id, &json!({ "deleted": true, "updated": self.next_version(current) })),
        }
    }
}

/// Never a half of a file under its name.
fn copy_whole(from: &Path, to: &Path) -> std::io::Result<()> {
    let new = to.with_extension("copy");
    std::fs::copy(from, &new)?;
    std::fs::rename(&new, to)
}

/// "5 мин назад"
pub fn ago(updated: u64) -> String {
    match now().saturating_sub(updated) / 60_000 {
        0 => "только что".into(),
        m @ 1..60 => format!("{m} мин назад"),
        m @ 60..1440 => format!("{} ч назад", m / 60),
        m => format!("{} дн назад", m / 1440),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::tests::video;
    use crate::picture::tests::sample;

    #[test]
    fn keeps_conversations() {
        let folder = std::env::temp_dir().join(format!("llm-manager-history-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let history = History::new(folder.clone());
        assert!(history.list().is_empty());
        let message = |mine, text: &str| Message { mine, text: text.into(), pictures: Vec::new(), made: Vec::new() };
        let first = history.save(5, &[message(true, "Первый вопрос\nещё строка"), message(false, "Ответ «да»")], None).unwrap();
        std::fs::write(folder.join("7.json"), r#"{"title":"Второй","updated":99999999999,"messages":[]}"#).unwrap(); // by 1.5
        std::fs::write(folder.join("8.json"), "{ broken").unwrap();
        std::fs::write(folder.join("notes.txt"), "").unwrap();
        let titles: Vec<_> = history.list().into_iter().map(|e| (e.id, e.title)).collect();
        assert_eq!(titles, [(7, "Второй".to_owned()), (5, "Первый вопрос".to_owned())]);
        let loaded = history.load(5).unwrap();
        assert!(loaded[0].mine && !loaded[1].mine && loaded[1].text == "Ответ «да»");
        // Another computer has changed it since: nothing is lost.
        let (copy, _) = history.save(5, &[message(true, "Другой")], Some(1)).unwrap();
        assert!(first.0 == 5 && copy != 5 && history.load(5).unwrap().len() == 2);
        history.delete(copy).unwrap();
        history.delete(5).unwrap();
        assert!(history.version(5) > Some(first.1) && history.list().len() == 1);
        assert!(history.delete(6).is_ok() && history.load(8).is_err());
        // Pictures come and go with their messages.
        let mut question = message(true, "");
        question.pictures = vec![sample(9, 9), sample(8, 8)];
        let (_, seen) = history.save(7, std::slice::from_ref(&question), history.version(7)).unwrap();
        question.pictures.pop();
        history.save(7, std::slice::from_ref(&question), Some(seen)).unwrap();
        let loaded = history.load(7).unwrap();
        assert!(loaded[0].pictures.len() == 1 && loaded[0].pictures[0].data == question.pictures[0].data);
        assert_eq!(history.list()[0].title, "Картинка");
        let files = || std::fs::read_dir(&folder).unwrap().filter(|f| f.as_ref().unwrap().file_name().to_str().unwrap().starts_with("7")).count();
        assert_eq!(files(), 2);
        history.delete(7).unwrap();
        assert_eq!(files(), 1);
        // So do videos, also into a conversation that split off.
        let mut answer = message(false, "");
        answer.made = vec![video()];
        let (_, seen) = history.save(9, &[message(true, "видео"), answer], None).unwrap();
        let loaded = history.load(9).unwrap();
        let made = &loaded[1].made[0];
        assert!(made.data.is_none() && made.picture.is_some() && made.arguments["prompt"] == "a cat");
        assert_eq!(std::fs::read(history.picture(9, &made.name)).unwrap(), b"film");
        history.save(9, &[message(true, "другое"), message(false, ""), Message { made: loaded[1].made.clone(), ..message(false, "") }], Some(seen)).unwrap();
        let (split, _) = history.save(9, &loaded, Some(seen)).unwrap();
        assert!(split != 9 && history.load(split).unwrap()[1].made.len() == 1);
        std::fs::write(folder.join("10.json"), r#"{"updated":1,"messages":[{"role":"assistant","content":"","made":[{"name":"../../x.mp4"},{"name":"1.mp4"}]}]}"#).unwrap();
        let loaded = history.load(10).unwrap();
        assert!(loaded[0].made.len() == 1 && loaded[0].made[0].missing);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn knows_the_names_of_its_files() {
        assert_eq!(parse_name("5.json"), Some((5, None)));
        assert_eq!(parse_name("5-17.png"), Some((5, Some("17.png"))));
        assert_eq!(parse_name("5-17.mp4"), Some((5, Some("17.mp4"))));
        assert_eq!(parse_name("5-17.mp3"), Some((5, Some("17.mp3"))));
        for name in ["../5.json", "5-../../x.png", "5-17.exe", "-1.json", "+5.json", "5-.png", "5-1.png.new", ""] {
            assert_eq!(parse_name(name), None, "{name}");
        }
    }

    #[test]
    fn says_how_long_ago() {
        assert_eq!([0, 60 * 5, 3600 * 3, 86400 * 2].map(|s| ago(now() - s * 1000)), ["только что", "5 мин назад", "3 ч назад", "2 дн назад"]);
    }
}
