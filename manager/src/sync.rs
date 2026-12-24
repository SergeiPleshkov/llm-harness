//! One history for all computers: the server has it, a client keeps a copy, so that old conversations can be read while the
//! server is off. `run` exchanges what has changed on either side since the last time. What was last the same on both is
//! in chats/sync.json, so the clocks of the computers do not matter.

use crate::history::{History, pictures_of, version_of};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Method, path and body; the status and the answer. Err: no answer.
pub type Ask<'a> = &'a dyn Fn(&str, &str, &[u8]) -> Result<(u16, Vec<u8>), String>;

#[derive(Debug, PartialEq)]
enum Step {
    Nothing,
    Push,
    Pull,
    /// Both sides have changed: the one here becomes a conversation of its own.
    PullBeside,
}

/// A version, and whether the conversation is deleted.
type Side = Option<(u64, bool)>;

fn step(here: Side, there: Side, last: Option<u64>) -> Step {
    match (here, there) {
        (None, None | Some((_, true))) | (Some((_, true)), None) => Step::Nothing,
        (None, Some(_)) => Step::Pull,
        (Some(_), None) => Step::Push,
        (Some((here, _)), Some((there, _))) if here == there => Step::Nothing,
        (Some((here, _)), _) if Some(here) == last => Step::Pull,
        (_, Some((there, _))) if Some(there) == last => Step::Push,
        // A change is worth more than a deletion.
        (_, Some((_, true))) => Step::Push,
        (Some((_, true)), _) => Step::Pull,
        _ => Step::PullBeside,
    }
}

/// Says whether everything is the same on both sides now.
pub fn run(history: &History, folder: &Path, ask: Ask) -> Result<bool, String> {
    let list: Value = serde_json::from_slice(&expect(ask("GET", "/chats", b"")?)?).map_err(|e| e.to_string())?;
    let there: BTreeMap<u64, &Value> = list.as_array().into_iter().flatten().filter_map(|c| Some((c["id"].as_u64()?, c))).collect();
    let here: BTreeMap<u64, _> = history.all().into_iter().map(|e| (e.id, (e.updated, e.deleted))).collect();
    let state = folder.join("sync.json");
    let mut last: Map<String, Value> = crate::core::read_json(&state).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default();
    let mut whole = true;
    let mut failed = None;
    for id in here.keys().chain(there.keys()).copied().collect::<BTreeSet<_>>() {
        let remote = there.get(&id).copied();
        let side = remote.and_then(|c| Some((version_of(c)?, c["deleted"] == true)));
        let local = here.get(&id).copied();
        let done = match step(local, side, last.get(&id.to_string()).and_then(Value::as_u64)) {
            Step::Nothing => fetch(history, id, remote, ask).map(|()| local.filter(|_| side.is_some()).map(|l| l.0)),
            Step::Push => push(history, id, remote, ask),
            Step::Pull => pull(history, id, local.map(|l| l.0), ask),
            Step::PullBeside => history.copy(id).and_then(|new| {
                whole &= push(history, new, None, ask)?.inspect(|v| drop(last.insert(new.to_string(), json!(v)))).is_some();
                pull(history, id, local.map(|l| l.0), ask)
            }),
        };
        match done {
            Ok(Some(version)) => drop(last.insert(id.to_string(), json!(version))),
            // Changed in the meantime: the next time.
            Ok(None) => whole &= side.is_none_or(|s| s.1) && local.is_none_or(|l| l.1),
            Err(e) => {
                failed = Some(e);
                break;
            }
        }
    }
    if folder.exists() {
        std::fs::write(&state, format!("{:#}\n", Value::Object(last))).map_err(|e| e.to_string())?;
    }
    failed.map_or(Ok(whole), Err)
}

fn expect((status, body): (u16, Vec<u8>)) -> Result<Vec<u8>, String> {
    if (200..300).contains(&status) { Ok(body) } else { Err(format!("the server answers {status}")) }
}

/// The version that both sides have now; None: the server's one has changed in the meantime.
fn push(history: &History, id: u64, remote: Option<&Value>, ask: Ask) -> Result<Option<u64>, String> {
    let chat = history.read(id)?;
    let there: Vec<_> = remote.and_then(|c| c["pictures"].as_array()).into_iter().flatten().filter_map(Value::as_str).collect();
    for name in pictures_of(&chat).iter().filter(|n| !there.contains(&n.as_str())) {
        // One that is gone here is left out by the window too.
        if let Ok(data) = std::fs::read(history.picture(id, name)) {
            expect(ask("POST", &format!("/chats/{id}-{name}"), &data)?)?;
        }
    }
    let was = remote.and_then(version_of).unwrap_or_default();
    match ask("POST", &format!("/chats/{id}.json?was={was}"), chat.to_string().as_bytes())? {
        (409, _) => Ok(None),
        answer => expect(answer).map(|_| version_of(&chat)),
    }
}

/// Files that the same conversation has there and not here: a version that did not know them has copied it.
fn fetch(history: &History, id: u64, remote: Option<&Value>, ask: Ask) -> Result<(), String> {
    let there: Vec<_> = remote.and_then(|c| c["pictures"].as_array()).into_iter().flatten().filter_map(Value::as_str).collect();
    if there.is_empty() {
        return Ok(());
    }
    let here = history.pictures(id);
    if there.iter().all(|name| here.iter().any(|h| h == name)) {
        return Ok(());
    }
    let mut came = false;
    for name in pictures_of(&history.read(id)?).iter().filter(|n| there.contains(&n.as_str()) && !here.contains(n)) {
        if crate::history::parse_name(&format!("{id}-{name}")).is_some()
            && let (200, data) = ask("GET", &format!("/chats/{id}-{name}"), b"")?
        {
            history.write_picture(id, name, &data)?;
            came = true;
        }
    }
    if came {
        history.files_came();
    }
    Ok(())
}

/// None: the one here has changed in the meantime.
fn pull(history: &History, id: u64, was: Option<u64>, ask: Ask) -> Result<Option<u64>, String> {
    let chat: Value = serde_json::from_slice(&expect(ask("GET", &format!("/chats/{id}.json"), b"")?)?).map_err(|e| e.to_string())?;
    let here = history.pictures(id);
    for name in pictures_of(&chat).iter().filter(|n| !here.contains(n)) {
        if crate::history::parse_name(&format!("{id}-{name}")).is_none() {
            continue;
        }
        match ask("GET", &format!("/chats/{id}-{name}"), b"")? {
            (404, _) => {}
            answer => history.write_picture(id, name, &expect(answer)?)?,
        }
    }
    Ok(if history.put(id, &chat, was)? { version_of(&chat) } else { None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::Message;
    use crate::picture::tests::sample;

    #[test]
    fn knows_which_side_is_newer() {
        let (a, b, gone) = (Some((1, false)), Some((2, false)), Some((3, true)));
        assert_eq!(step(a, None, None), Step::Push);
        assert_eq!(step(None, a, None), Step::Pull);
        assert_eq!(step(a, a, None), Step::Nothing);
        assert_eq!(step(a, b, Some(1)), Step::Pull);
        assert_eq!(step(a, b, Some(2)), Step::Push);
        assert_eq!(step(a, b, Some(9)), Step::PullBeside);
        assert_eq!(step(a, gone, Some(1)), Step::Pull);
        assert_eq!(step(a, gone, Some(9)), Step::Push);
        assert_eq!(step(gone, a, Some(9)), Step::Pull);
        assert_eq!(step(None, gone, None), Step::Nothing);
    }

    #[test]
    fn two_computers_have_one_history() {
        let root = std::env::temp_dir().join(format!("llm-manager-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (pc, mac) = (History::new(root.join("pc")), History::new(root.join("mac")));
        let _inbox = crate::inbox::start(18095, "k", Value::Null, pc.clone()).unwrap();
        let ask = |method: &str, path: &str, body: &[u8]| crate::client::transfer("http://127.0.0.1:18095", "k", method, path, body);
        let sync = || run(&mac, &root.join("mac"), &ask);
        let texts = |h: &History, id| h.load(id).unwrap().into_iter().map(|m| m.text).collect::<Vec<_>>();
        let message = |text: &str| Message { mine: true, text: text.into(), pictures: Vec::new(), made: Vec::new() };
        let same = || {
            let all = |h: &History| h.all().into_iter().map(|e| (e.id, e.updated, e.deleted)).collect::<BTreeSet<_>>();
            assert_eq!(all(&pc), all(&mac));
        };

        // What each had before.
        let mut big = message("с картинкой");
        big.pictures = vec![sample(900, 900), sample(5, 5)];
        big.made = vec![crate::media::tests::video()];
        let (_, mac_seen) = mac.save(1, std::slice::from_ref(&big), None).unwrap();
        let (_, pc_seen) = pc.save(2, &[message("с ПК")], None).unwrap();
        assert_eq!(sync(), Ok(true));
        same();
        let there = pc.load(1).unwrap();
        assert!(there[0].pictures.len() == 2 && there[0].pictures[0].data == big.pictures[0].data);
        assert_eq!(std::fs::read(pc.picture(1, &there[0].made[0].name)).unwrap(), b"film");
        assert_eq!(texts(&mac, 2), ["с ПК"]);

        // The Mac got it from a version that did not know videos. Going on there must not delete the video on the PC.
        let film = &there[0].made[0];
        for name in [&film.name, film.poster.as_ref().unwrap()] {
            std::fs::remove_file(mac.picture(1, name)).unwrap();
        }
        let mut talk = mac.load(1).unwrap();
        assert!(talk[0].made[0].missing && talk[0].made[0].poster == film.poster);
        talk.push(message("ещё"));
        let (_, mac_seen) = mac.save(1, &talk, Some(mac_seen)).unwrap();
        assert_eq!(sync(), Ok(true));
        assert_eq!(std::fs::read(pc.picture(1, &film.name)).unwrap(), b"film");
        // The next exchange brings it.
        assert_eq!(sync(), Ok(true));
        let talk = mac.load(1).unwrap();
        assert!(!talk[0].made[0].missing && talk[0].made[0].picture.is_some());

        // It goes on on either side.
        pc.save(1, &[message("дальше")], Some(mac_seen)).unwrap();
        mac.save(2, &[message("с ПК"), message("с мака")], Some(pc_seen)).unwrap();
        assert_eq!(sync(), Ok(true));
        same();
        assert_eq!((texts(&mac, 1), texts(&pc, 2)), (vec!["дальше".to_owned()], vec!["с ПК".to_owned(), "с мака".to_owned()]));
        assert!(mac.pictures(1).is_empty() && pc.pictures(1).is_empty());

        // Both at once: nothing is lost.
        for (computer, text) in [(&pc, "на ПК"), (&mac, "на маке")] {
            computer.save(1, &[message(text)], computer.version(1)).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(sync(), Ok(true));
        same();
        assert_eq!(pc.list().len(), 3);
        assert_eq!(texts(&mac, 1), ["на ПК"]);
        assert!(pc.list().iter().any(|e| e.title == "на маке"));

        // Deleted on one side, then on the other.
        pc.delete(1).unwrap();
        mac.delete(2).unwrap();
        assert_eq!(sync(), Ok(true));
        same();
        assert!(pc.list().len() == 1 && mac.list().len() == 1);

        // Written for a version that is not the server's any more.
        assert_eq!(ask("POST", "/chats/2.json?was=5", br#"{"updated":1798035007668,"messages":[]}"#).unwrap().0, 409);
        assert_eq!(ask("GET", "/chats/..%2Fkey", b"").unwrap().0, 400);
        assert_eq!(ask("GET", "/chats/9-1.png", b"").unwrap().0, 404);
        assert_eq!(crate::client::transfer("http://127.0.0.1:18095", "x", "GET", "/chats", b"").unwrap().0, 401);
        // The server is off.
        let nobody = |_: &str, _: &str, _: &[u8]| Err("off".to_owned());
        assert!(run(&mac, &root.join("mac"), &nobody).is_err() && mac.list().len() == 1);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
