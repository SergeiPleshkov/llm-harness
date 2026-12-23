//! Conversations on the disk: one file for each in ~/.llm-harness/chats, on the computer where the chat window was. The
//! pictures of conversation 5 lie beside 5.json as 5-<name>.

use crate::chat::Message;
use crate::core;
use crate::picture::Picture;
use serde_json::{Value, json};
use std::io::ErrorKind;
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
        let picture = |name: &Value| {
            let name = name.as_str()?;
            match std::fs::read(self.picture(id, name)) {
                Err(e) if e.kind() == ErrorKind::NotFound => None,
                Err(e) => Some(Err(format!("{name}: {e}"))),
                Ok(data) => Some(Picture::saved(name, data)),
            }
        };
        let message = |m: &Value| {
            let pictures = m["pictures"].as_array().into_iter().flatten().filter_map(picture).collect::<Result<_, _>>()?;
            Ok(Message { mine: m["role"] == "user", text: core::text(&m["content"]), pictures })
        };
        messages.map(message).collect()
    }

    fn picture(&self, id: u64, name: &str) -> PathBuf {
        self.folder.join(format!("{id}-{name}"))
    }

    /// Deletes the pictures of a conversation, but not those with these names.
    fn delete_pictures(&self, id: u64, keep: &[&str]) {
        for file in std::fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            let name = file.file_name();
            if name.to_str().and_then(|n| n.strip_prefix(&format!("{id}-"))).is_some_and(|n| !keep.contains(&n)) {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }

    /// The old file stays whole until the new one is written.
    pub fn save(&self, id: u64, messages: &[Message]) -> Result<(), String> {
        let title = messages.first().and_then(|m| m.text.lines().next()).unwrap_or("Картинка");
        let title: String = title.chars().take(TITLE).collect();
        let pictures: Vec<_> = messages.iter().flat_map(|m| &m.pictures).collect();
        let role = |m: &Message| if m.mine { "user" } else { "assistant" };
        let message = |m: &Message| {
            let mut message = json!({ "role": role(m), "content": m.text });
            if !m.pictures.is_empty() {
                message["pictures"] = m.pictures.iter().map(|p| p.name.as_str()).collect();
            }
            message
        };
        let messages: Vec<_> = messages.iter().map(message).collect();
        let chat = json!({ "title": title, "updated": now(), "messages": messages });
        let (file, new) = (self.file(id), self.folder.join(format!("{id}.new")));
        let write = || {
            std::fs::create_dir_all(&self.folder)?;
            for picture in &pictures {
                let file = self.picture(id, &picture.name);
                if !file.exists() {
                    std::fs::write(file, &*picture.data)?;
                }
            }
            std::fs::write(&new, format!("{chat:#}\n"))?;
            std::fs::rename(&new, &file)
        };
        write().map_err(|e: std::io::Error| format!("{}: {e}", file.display()))?;
        self.delete_pictures(id, &pictures.iter().map(|p| p.name.as_str()).collect::<Vec<_>>());
        Ok(())
    }

    pub fn delete(&self, id: u64) -> Result<(), String> {
        match std::fs::remove_file(self.file(id)) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e.to_string()),
            _ => {
                self.delete_pictures(id, &[]);
                Ok(())
            }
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
    use crate::picture::tests::sample;

    #[test]
    fn keeps_conversations() {
        let folder = std::env::temp_dir().join(format!("llm-manager-history-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let history = History::new(folder.clone());
        assert!(history.list().is_empty());
        let message = |mine, text: &str| Message { mine, text: text.into(), pictures: Vec::new() };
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
        // Pictures come and go with their messages.
        let mut question = message(true, "");
        question.pictures = vec![sample(9, 9), sample(8, 8)];
        history.save(7, std::slice::from_ref(&question)).unwrap();
        question.pictures.pop();
        history.save(7, std::slice::from_ref(&question)).unwrap();
        let loaded = history.load(7).unwrap();
        assert!(loaded[0].pictures.len() == 1 && loaded[0].pictures[0].data == question.pictures[0].data);
        assert_eq!(history.list()[0].title, "Картинка");
        let files = || std::fs::read_dir(&folder).unwrap().filter(|f| f.as_ref().unwrap().file_name().to_str().unwrap().starts_with("7")).count();
        assert_eq!(files(), 2);
        history.delete(7).unwrap();
        assert_eq!(files(), 0);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn says_how_long_ago() {
        assert_eq!([0, 60 * 5, 3600 * 3, 86400 * 2].map(|s| ago(now() - s)), ["только что", "5 мин назад", "3 ч назад", "2 дн назад"]);
    }
}
