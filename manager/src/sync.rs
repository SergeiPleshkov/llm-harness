//! One history for all computers: the server has it, a client keeps a copy, so that old conversations can be read while the
//! server is off. Only the conversations are the same everywhere: their pictures, videos, 3D models and sounds go to another computer
//! when its user asks for them there. `run` exchanges what has changed on either side since the last time. What was last the same on both is
//! in chats/sync.json, so the clocks of the computers do not matter.

use crate::history::{History, version_of};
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
            Step::Nothing => Ok(local.filter(|_| side.is_some()).map(|l| l.0)),
            Step::Push => push(history, id, remote, ask),
            Step::Pull => pull(history, id, local.map(|l| l.0), ask),
            Step::PullBeside => history.copy(id).and_then(|new| {
                whole &= push(history, new, None, ask)?.inspect(|v| drop(last.insert(new.to_string(), json!(v)))).is_some();
                pull(history, id, local.map(|l| l.0), ask)
            }),
        };
        let done = done.and_then(|version| files(history, id, remote, ask).map(|()| version));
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
    let was = remote.and_then(version_of).unwrap_or_default();
    match ask("POST", &format!("/chats/{id}.json?was={was}"), chat.to_string().as_bytes())? {
        (409, _) => Ok(None),
        answer => expect(answer).map(|_| version_of(&chat)),
    }
}

/// The files that the user of either computer has asked for. One that is not there now may come later: the server then
/// asks the other computers for it.
fn files(history: &History, id: u64, remote: Option<&Value>, ask: Ask) -> Result<(), String> {
    let Some(remote) = remote else { return Ok(()) };
    for name in remote["wanted"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if crate::history::parse_name(&format!("{id}-{name}")).is_some()
            && let Ok(data) = std::fs::read(history.picture(id, name))
        {
            ask("POST", &format!("/chats/{id}-{name}"), &data)?;
        }
    }
    for name in history.wanted(id) {
        if let (200, data) = ask("GET", &format!("/chats/{id}-{name}"), b"")? {
            history.receive(id, &name, &data)?;
        }
    }
    Ok(())
}

/// None: the one here has changed in the meantime.
fn pull(history: &History, id: u64, was: Option<u64>, ask: Ask) -> Result<Option<u64>, String> {
    let chat: Value = serde_json::from_slice(&expect(ask("GET", &format!("/chats/{id}.json"), b"")?)?).map_err(|e| e.to_string())?;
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
        assert_eq!(texts(&mac, 2), ["с ПК"]);

        // Files stay where they are, and going on elsewhere does not delete them.
        let there = pc.load(1).unwrap();
        let film = there[0].made[0].clone();
        assert!(pc.pictures(1).is_empty() && film.missing && film.picture.is_none() && there[0].pictures.len() == 2 && there[0].pictures[0].is_missing());
        let mut talk = there;
        talk.push(message("ещё"));
        pc.save(1, &talk, Some(mac_seen)).unwrap();
        assert_eq!(sync(), Ok(true));
        assert!(mac.pictures(1).len() == 4 && mac.load(1).unwrap().len() == 2 && pc.pictures(1).is_empty());

        // The PC asks for a file of the Mac.
        pc.want(1, &film.name);
        pc.want(1, "9.mp4"); // of no conversation
        assert_eq!(pc.wanted(1), [film.poster.clone().unwrap(), film.name.clone()]);
        assert_eq!(sync(), Ok(true));
        assert!(pc.wanted(1).is_empty() && pc.pictures(1).len() == 2);
        let came = &pc.load(1).unwrap()[0].made[0];
        assert!(!came.missing && came.picture.is_some() && std::fs::read(pc.picture(1, &film.name)).unwrap() == b"film");

        // And the Mac for one of the PC.
        let mut drawing = message("с ПК");
        drawing.pictures = vec![sample(7, 7)];
        let name = drawing.pictures[0].name.clone();
        let (_, pc_seen) = pc.save(2, std::slice::from_ref(&drawing), Some(pc_seen)).unwrap();
        assert_eq!(sync(), Ok(true));
        assert!(mac.load(2).unwrap()[0].pictures[0].is_missing());
        mac.want(2, &name);
        assert_eq!(sync(), Ok(true));
        assert!(mac.wanted(2).is_empty() && mac.load(2).unwrap()[0].pictures[0].data == drawing.pictures[0].data);
        // A third computer has it: the server asks for it.
        std::fs::remove_file(mac.picture(2, &name)).unwrap();
        std::fs::remove_file(pc.picture(2, &name)).unwrap();
        mac.want(2, &name);
        assert_eq!(sync(), Ok(true));
        assert_eq!((mac.wanted(2), pc.wanted(2)), (vec![name.clone()], vec![name.clone()]));
        pc.receive(2, &name, b"x").unwrap();
        assert_eq!(sync(), Ok(true));
        assert_eq!(std::fs::read(mac.picture(2, &name)).unwrap(), b"x");
        let mac_seen = pc.version(1).unwrap();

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
