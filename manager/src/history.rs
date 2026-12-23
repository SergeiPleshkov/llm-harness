//! Conversations on the disk: one file for each in ~/.llm-harness/chats, on the computer where the chat window was.

use crate::chat::Message;
use crate::core;
use serde_json::json;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const TITLE: usize = 80;

pub struct History {
    folder: PathBuf,
}

#[derive(Debug, PartialEq)]
pub struct Entry {
    pub id: u64,
    pub title: String,
    /// Seconds since 1970.
    pub updated: u64,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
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
        let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        (time..).find(|id| !self.file(*id).exists()).unwrap_or(time)
    }

    /// The latest first. A file that cannot be read is left out.
    pub fn list(&self) -> Vec<Entry> {
        let files = std::fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let entry = |file: std::fs::DirEntry| {
            let path = file.path();
            let id = path.file_name()?.to_str()?.strip_suffix(".json")?.parse().ok()?;
            let chat = core::read_json(&path).ok()?;
            Some(Entry { id, title: core::text(&chat["title"]), updated: chat["updated"].as_u64()? })
        };
        let mut entries: Vec<_> = files.filter_map(entry).collect();
        entries.sort_by_key(|e| std::cmp::Reverse((e.updated, e.id)));
        entries
    }

    pub fn load(&self, id: u64) -> Result<Vec<Message>, String> {
        let chat = core::read_json(&self.file(id))?;
        let messages = chat["messages"].as_array().into_iter().flatten();
        Ok(messages.map(|m| Message { mine: m["role"] == "user", text: core::text(&m["content"]) }).collect())
    }

    /// The old file stays whole until the new one is written.
    pub fn save(&self, id: u64, messages: &[Message]) -> Result<(), String> {
        let title: String = messages.first().and_then(|m| m.text.lines().next()).unwrap_or_default().chars().take(TITLE).collect();
        let role = |m: &Message| if m.mine { "user" } else { "assistant" };
        let messages: Vec<_> = messages.iter().map(|m| json!({ "role": role(m), "content": m.text })).collect();
        let chat = json!({ "title": title, "updated": now(), "messages": messages });
        let (file, new) = (self.file(id), self.folder.join(format!("{id}.new")));
        let written = std::fs::create_dir_all(&self.folder).and_then(|()| std::fs::write(&new, format!("{chat:#}\n"))).and_then(|()| std::fs::rename(&new, &file));
        written.map_err(|e| format!("{}: {e}", file.display()))
    }

    pub fn delete(&self, id: u64) -> Result<(), String> {
        match std::fs::remove_file(self.file(id)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

/// "5 мин назад"
pub fn ago(updated: u64) -> String {
    match now().saturating_sub(updated) / 60 {
        0 => "только что".into(),
        m @ 1..60 => format!("{m} мин назад"),
        m @ 60..1440 => format!("{} ч назад", m / 60),
        m => format!("{} дн назад", m / 1440),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_conversations() {
        let folder = std::env::temp_dir().join(format!("llm-manager-history-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let history = History::new(folder.clone());
        assert!(history.list().is_empty());
        let message = |mine, text: &str| Message { mine, text: text.into() };
        history.save(5, &[message(true, "Первый вопрос\nещё строка"), message(false, "Ответ «да»")]).unwrap();
        history.save(7, &[message(true, "Второй")]).unwrap();
        std::fs::write(folder.join("8.json"), "{ broken").unwrap();
        std::fs::write(folder.join("notes.txt"), "").unwrap();
        let titles: Vec<_> = history.list().into_iter().map(|e| (e.id, e.title)).collect();
        assert_eq!(titles, [(7, "Второй".to_owned()), (5, "Первый вопрос".to_owned())]);
        let loaded = history.load(5).unwrap();
        assert!(loaded[0].mine && !loaded[1].mine && loaded[1].text == "Ответ «да»");
        history.delete(5).unwrap();
        history.delete(5).unwrap();
        assert!(history.load(5).is_err() && history.load(8).is_err());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn says_how_long_ago() {
        assert_eq!([0, 60 * 5, 3600 * 3, 86400 * 2].map(|s| ago(now() - s)), ["только что", "5 мин назад", "3 ч назад", "2 дн назад"]);
    }
}
