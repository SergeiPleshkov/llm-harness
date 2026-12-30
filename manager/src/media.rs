//! Pictures, videos, 3D models, music and sounds that the model makes for the user in the chat. The desktop's `media` model
//! (server/media/media-server.mjs) does the work, and llama-swap gives it the GPU meanwhile. So nothing is asked of the
//! language model after that: it would have to be loaded again only to say "done".

use crate::picture::{self, Picture};
use base64::Engine;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

/// Its name in llama-swap; a server without ComfyUI does not have it.
pub const MODEL: &str = "media";
const MOST_PICTURES: u64 = 4;
const SECONDS: f64 = 5.0;
const LONGEST: f64 = 10.0;
const LONGEST_SOUND: f64 = 120.0;
const LONGEST_MUSIC: f64 = 600.0;
/// The music model reads no more of the description and the lyrics together.
const MOST_WORDS: usize = 4000;
/// Its license asks for this link where its music is shown.
pub const MUSIC_CREDIT: &str = "https://acemusic.ai";

/// A file in the answer of the model, and the call that made it.
#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    /// "1798035007668.mp4"
    pub name: String,
    pub tool: String,
    pub arguments: Value,
    /// Of a video, a 3D model or a sound that is not on the disk yet; from there on only the disk has it.
    pub data: Option<Arc<Vec<u8>>>,
    /// The picture itself; for a video one of its frames, for a 3D model what it was made from.
    pub picture: Option<Picture>,
    /// The name of that picture, where it is another file.
    pub poster: Option<String>,
    /// The file is on another computer. It stays in the conversation, or the others would delete theirs.
    pub missing: bool,
}

impl Made {
    pub fn is_picture(&self) -> bool {
        self.name.ends_with(".png") || self.name.ends_with(".jpg")
    }

    pub fn is_video(&self) -> bool {
        self.name.ends_with(".mp4")
    }

    pub fn is_sound(&self) -> bool {
        self.name.ends_with(".mp3")
    }

    pub fn is_music(&self) -> bool {
        self.is_sound() && self.tool == "make_music"
    }

    /// Under the file in the window.
    pub fn title(&self) -> String {
        match self.name.rsplit('.').next() {
            Some("mp4") => format!("Видео, {} с", seconds(&self.arguments, SECONDS, LONGEST)),
            Some("mp3") if self.is_music() => {
                let what = if self.arguments["lyrics"].as_str().is_some_and(|l| !l.trim().is_empty()) { "Песня" } else { "Музыка" };
                let all = seconds(&self.arguments, 0.0, LONGEST_MUSIC) as u64;
                format!("{what}, {}:{:02}", all / 60, all % 60)
            }
            Some("mp3") => format!("Звук, {} с", seconds(&self.arguments, SECONDS, LONGEST_SOUND)),
            Some("glb") => "3D-модель".into(),
            _ => "Картинка".into(),
        }
    }
}

/// For a copy that the user keeps: "video-1798035007668.mp4". `file` is one of a conversation: "5-1798035007668.mp4".
pub fn copy_name(file: &Path) -> Option<String> {
    let (_, name) = file.file_name()?.to_str()?.split_once('-')?;
    let kind = match name.rsplit_once('.')?.1 {
        "mp4" => "video",
        "glb" => "model",
        "mp3" => "audio",
        _ => "picture",
    };
    Some(format!("{kind}-{name}"))
}

// --- what the model is told -----------------------------------------------------------------------------------------

pub const PROMPT: &str = "
- You can make pictures, short videos with sound, 3D models, music and sounds, and change pictures, with the tools make_picture, make_video, make_3d_model, make_music, make_sound and edit_picture. Call one only when the user asks for such a thing, and then at once, without announcing it. What the user left open you decide yourself. The result appears in the window by itself: never write a link to it, and never claim to have made something without a call.
- The pictures of the conversation are numbered: \"Picture 1\" and so on. Use these numbers in the tools.
- Do not make sexual pictures or videos, and do not put a real person into a scene where they were not. Do not imitate the voice of a real singer.";

pub fn tools() -> Vec<Value> {
    let shape = json!({ "type": "string", "enum": ["wide", "square", "tall"], "description": "the shape that suits the subject" });
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({ "type": "function", "function": { "name": name, "description": description,
            "parameters": { "type": "object", "properties": properties, "required": required } } })
    };
    vec![
        tool("make_picture", "Draw a new picture from a description.", json!({
            "prompt": { "type": "string", "description": "In English: a full description of the finished picture with subject, setting, light, style and framing. Expand a short request yourself. Text that must appear in the picture stands in straight double quotes, in its own language." },
            "shape": shape,
            "count": { "type": "integer", "minimum": 1, "maximum": MOST_PICTURES, "description": "how many variants, default 1" },
        }), &["prompt"]),
        tool("edit_picture", "Change a picture of the conversation, or combine two.", json!({
            "change": { "type": "string", "description": "In English: what to change, and what has to stay as it is." },
            "pictures": { "type": "array", "items": { "type": "integer" }, "minItems": 1, "maxItems": 2, "description": "numbers of the pictures, by default the latest one" },
        }), &["change"]),
        tool("make_video", "Make a video of up to 10 seconds with sound, from a description or from a picture of the conversation that begins to move.", json!({
            "prompt": { "type": "string", "description": "In English: the scene, what moves and how, the camera, and the sound: what is heard, and spoken words in quotes, in their own language, with the voice." },
            "seconds": { "type": "number", "minimum": 1, "maximum": LONGEST, "description": "default 5" },
            "shape": shape,
            "picture": { "type": "integer", "description": "number of the picture that is the first frame; leave it out for a video from the description alone" },
        }), &["prompt"]),
        tool("make_3d_model", "Make a textured 3D model (GLB) of one object, from a picture of the conversation or from a description. Give one of the two.", json!({
            "picture": { "type": "integer", "description": "number of the picture that shows the object" },
            "object": { "type": "string", "description": "In English: a full description of the object, when there is no picture of it" },
        }), &[]),
        tool("make_music", "Make a song with a voice, or music without words. Up to 10 minutes.", json!({
            "style": { "type": "string", "description": "In English: the sound, not the words: genre, mood, tempo in BPM, key, instruments, how the parts of the piece differ, the production. For a song also the singer's voice and the language of the lyrics. Expand a short request yourself." },
            "lyrics": { "type": "string", "description": "The words of the song, in the language the user wants, by default that of the user. Write them yourself, well rhymed, unless the user gave them. Every part begins with a line like [Verse], [Chorus], [Bridge] or [Outro]. Two verses and a chorus take about two minutes. Leave it out for music without words." },
            "seconds": { "type": "number", "minimum": 5, "maximum": LONGEST_MUSIC, "description": "The longest it may be; a song ends by itself when its words end. Default 180 for a song, 60 without words" },
        }), &["style"]),
        tool("make_sound", "Make a sound effect or the sound of a place: a door, steps, rain, a machine, a signal. Not for music or speech.", json!({
            "prompt": { "type": "string", "description": "In English: what sounds and its material, near or far, the room or the open air, how the sound begins, changes and ends." },
            "seconds": { "type": "number", "minimum": 1, "maximum": LONGEST_SOUND, "description": "1 to 3 for a blow or a click, 3 to 6 for an action, 10 or more for a place. Default 5" },
        }), &["prompt"]),
    ]
}

pub fn is_tool(name: &str) -> bool {
    matches!(name, "make_picture" | "edit_picture" | "make_video" | "make_3d_model" | "make_music" | "make_sound")
}

/// The answer to a call. `number` is that of the picture, if it is one.
pub fn result(number: Option<usize>) -> String {
    match number {
        Some(number) => format!("Done. The user sees it in the window. It is Picture {number}."),
        None => "Done. The user sees it in the window.".into(),
    }
}

// --- the work -------------------------------------------------------------------------------------------------------

/// What one call asks of the desktop.
#[derive(Debug)]
pub struct Plan {
    /// For `POST /generate`; without the pictures.
    pub request: Value,
    pub pictures: Vec<Picture>,
    pub count: u64,
    /// For a 3D model without a picture: draws the object first.
    pub draw_first: Option<Value>,
    /// What the window shows meanwhile.
    pub doing: &'static str,
    pub usual_time: &'static str,
}

fn seconds(arguments: &Value, usual: f64, longest: f64) -> f64 {
    let asked = number(&arguments["seconds"]).filter(|s| *s > 0.0).unwrap_or(usual);
    asked.round().clamp(1.0, longest)
}

/// Models also write numbers as text.
fn number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str()?.trim().parse().ok()).filter(|n| n.is_finite())
}

/// `pictures` are those of the conversation. Err is for the model, which can correct the call.
pub fn plan(tool: &str, arguments: &Value, pictures: &[Picture]) -> Result<Plan, String> {
    let words = |key: &str| arguments[key].as_str().map(str::trim).filter(|t| !t.is_empty());
    // The picture model draws «» as a part of the text; straight quotes it understands.
    let needed = |key: &str| words(key).map(|t| t.replace(['«', '»', '“', '”', '„'], "\"")).ok_or_else(|| format!("`{key}` is missing"));
    let find = |value: &Value| {
        let index = number(value).filter(|n| *n >= 1.0).map(|n| n as usize - 1);
        let found = index.and_then(|i| pictures.get(i)).ok_or_else(|| match pictures.len() {
            0 => "there is no picture in the conversation".to_owned(),
            n => format!("there is no Picture {value}, only 1 to {n}"),
        })?;
        if found.is_missing() {
            return Err(format!("Picture {value} is on another computer. Ask the user to press «Скачать» under it, and do not call the tool again now"));
        }
        Ok(found.clone())
    };
    let latest = || find(&json!(pictures.len()));
    let size = |wide: [u32; 2], square: u32| match arguments["shape"].as_str() {
        Some("wide") => wide,
        Some("tall") => [wide[1], wide[0]],
        _ => [square, square],
    };
    let drawing = |prompt: &str, [width, height]: [u32; 2]| json!({ "kind": "image", "prompt": prompt, "width": width, "height": height });
    let (minute, minutes) = ("обычно до минуты", "обычно 1–2 минуты");
    Ok(match tool {
        "make_picture" => {
            let count = number(&arguments["count"]).unwrap_or(1.0).clamp(1.0, MOST_PICTURES as f64) as u64;
            let request = drawing(&needed("prompt")?, size([1344, 768], 1024));
            Plan { request, pictures: Vec::new(), count, draw_first: None, doing: "Рисует картинку", usual_time: minute }
        }
        "edit_picture" => {
            let chosen = match &arguments["pictures"] {
                Value::Array(all) if !all.is_empty() => all.iter().take(2).map(find).collect::<Result<_, _>>()?,
                Value::Null | Value::Array(_) => vec![latest()?],
                one => vec![find(one)?],
            };
            let request = json!({ "kind": "edit", "prompt": needed("change")? });
            Plan { request, pictures: chosen, count: 1, draw_first: None, doing: "Меняет картинку", usual_time: minute }
        }
        "make_video" => {
            let first = if arguments["picture"].is_null() { Vec::new() } else { vec![find(&arguments["picture"])?] };
            let mut request = json!({ "kind": "video", "prompt": needed("prompt")?, "seconds": seconds(arguments, SECONDS, LONGEST) });
            // Otherwise the video has the shape of its first frame.
            if first.is_empty() {
                let shape = if arguments["shape"].is_null() { [1280, 704] } else { size([1280, 704], 960) };
                (request["width"], request["height"]) = (json!(shape[0]), json!(shape[1]));
            }
            Plan { request, pictures: first, count: 1, draw_first: None, doing: "Делает видео", usual_time: minutes }
        }
        "make_3d_model" => {
            let (chosen, draw_first) = match (&arguments["picture"], words("object")) {
                (Value::Null, Some(object)) => {
                    let prompt = format!("{object}. One whole object on a plain light grey background, at eye level, turned slightly to the side, soft even light, nothing else in the picture.");
                    (Vec::new(), Some(drawing(&prompt, [1024, 1024])))
                }
                (Value::Null, None) => (vec![latest()?], None),
                (chosen, _) => (vec![find(chosen)?], None),
            };
            Plan { request: json!({ "kind": "3d" }), pictures: chosen, count: 1, draw_first, doing: "Строит 3D-модель", usual_time: minutes }
        }
        "make_music" => {
            let (style, lyrics) = (needed("style")?, words("lyrics").unwrap_or_default());
            if style.chars().count() + lyrics.chars().count() > MOST_WORDS {
                return Err(format!("`style` and `lyrics` together are longer than {MOST_WORDS} characters, make them shorter"));
            }
            let most = seconds(arguments, if lyrics.is_empty() { 60.0 } else { 180.0 }, LONGEST_MUSIC).max(5.0);
            let request = json!({ "kind": "music", "prompt": style, "lyrics": lyrics, "seconds": most });
            Plan { request, pictures: Vec::new(), count: 1, draw_first: None, doing: "Сочиняет музыку", usual_time: minutes }
        }
        "make_sound" => {
            let request = json!({ "kind": "sound", "prompt": needed("prompt")?, "seconds": seconds(arguments, SECONDS, LONGEST_SOUND) });
            Plan { request, pictures: Vec::new(), count: 1, draw_first: None, doing: "Делает звук", usual_time: minute }
        }
        _ => return Err(format!("unknown tool: {tool}")),
    })
}

/// The request with its pictures.
pub fn body(request: &Value, pictures: &[Picture]) -> Value {
    let mut body = request.clone();
    if !pictures.is_empty() {
        body["images"] = pictures.iter().map(|p| base64::engine::general_purpose::STANDARD.encode(&*p.data)).collect();
    }
    body
}

/// The file in the last line of the desktop's answer. `source` is the picture that it was made from.
pub fn read(answer: &Value, tool: &str, arguments: &Value, source: Option<&Picture>) -> Result<Made, String> {
    let decode = |v: &Value| base64::engine::general_purpose::STANDARD.decode(v.as_str().unwrap_or_default()).ok().filter(|d| !d.is_empty());
    let file = &answer["files"][0];
    let data = decode(&file["data"]).ok_or("ПК не прислал файла")?;
    let ending = file["name"].as_str().and_then(|n| n.rsplit_once('.')).map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let made = |name: String, data, picture: Option<Picture>| {
        let poster = picture.as_ref().map(|p| p.name.clone()).filter(|p| *p != name);
        Made { name, tool: tool.into(), arguments: arguments.clone(), data, picture, poster, missing: false }
    };
    match ending.as_str() {
        "png" | "jpg" => {
            let picture = Picture::saved(&picture::new_name(&ending), data)?;
            Ok(made(picture.name.clone(), None, Some(picture)))
        }
        "mp4" | "glb" => {
            // Without a frame the video shows what it began with, a 3D model what it was made from.
            let poster = decode(&answer["poster"]).and_then(|d| Picture::small(&d)).or_else(|| Picture::small(&source?.data));
            Ok(made(picture::new_name(&ending), Some(Arc::new(data)), poster))
        }
        "mp3" => {
            let mut made = made(picture::new_name("mp3"), Some(Arc::new(data)), None);
            // A song ends by itself; the window shows how long it became.
            if let Some(length) = answer["length"].as_f64() {
                made.arguments["seconds"] = json!(length.round());
            }
            Ok(made)
        }
        _ => Err(format!("ПК прислал незнакомый файл .{ending}")),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::picture::tests::sample;

    pub fn video() -> Made {
        let picture = sample(9, 5);
        let (name, data) = (picture::new_name("mp4"), Some(Arc::new(b"film".to_vec())));
        Made { name, tool: "make_video".into(), arguments: json!({ "prompt": "a cat" }), data, poster: Some(picture.name.clone()), picture: Some(picture), missing: false }
    }

    #[test]
    fn every_tool_is_known() {
        assert!(tools().iter().all(|t| is_tool(t["function"]["name"].as_str().unwrap())) && !is_tool("web_search"));
    }

    #[test]
    fn a_call_becomes_a_request() {
        let pictures = [sample(4, 4), sample(5, 5)];
        let plan = |tool: &str, arguments: Value| super::plan(tool, &arguments, &pictures);
        let drawn = plan("make_picture", json!({ "prompt": "a cat", "shape": "tall", "count": 9 })).unwrap();
        assert_eq!((drawn.request, drawn.count), (json!({ "kind": "image", "prompt": "a cat", "width": 768, "height": 1344 }), 4));
        assert_eq!(plan("make_picture", json!({ "prompt": "a sign «Зерно»" })).unwrap().request["prompt"], "a sign \"Зерно\"");
        let video = plan("make_video", json!({ "prompt": "it runs", "seconds": "30" })).unwrap();
        assert_eq!(video.request, json!({ "kind": "video", "prompt": "it runs", "seconds": 10.0, "width": 1280, "height": 704 }));
        let moving = plan("make_video", json!({ "prompt": "it runs", "picture": 1 })).unwrap();
        assert_eq!((moving.request, &moving.pictures[..]), (json!({ "kind": "video", "prompt": "it runs", "seconds": 5.0 }), &pictures[..1]));
        assert_eq!(plan("edit_picture", json!({ "change": "blue" })).unwrap().pictures, pictures[1..]);
        assert_eq!(plan("edit_picture", json!({ "change": "blue", "pictures": [2, 1] })).unwrap().pictures[1], pictures[0]);
        let model = plan("make_3d_model", json!({ "object": "a mug" })).unwrap();
        assert!(model.pictures.is_empty() && model.draw_first.unwrap()["prompt"].as_str().unwrap().starts_with("a mug. One whole object"));
        assert_eq!(plan("make_3d_model", json!({ "picture": 2, "object": "a mug" })).unwrap().pictures, pictures[1..]);
        let song = plan("make_music", json!({ "style": "rock", "lyrics": "[Verse]\nСнег «идёт»" })).unwrap();
        assert_eq!(song.request, json!({ "kind": "music", "prompt": "rock", "lyrics": "[Verse]\nСнег «идёт»", "seconds": 180.0 }));
        assert_eq!(plan("make_music", json!({ "style": "piano" })).unwrap().request["seconds"], 60.0);
        assert!(plan("make_music", json!({ "style": "rock", "lyrics": "ля".repeat(2000) })).unwrap_err().contains("shorter"));
        assert_eq!(plan("make_sound", json!({ "prompt": "a bell", "seconds": 500 })).unwrap().request, json!({ "kind": "sound", "prompt": "a bell", "seconds": 120.0 }));
        for (tool, arguments) in [("make_music", json!({ "lyrics": "x" })), ("make_sound", json!({})), ("make_video", json!({})), ("make_video", json!({ "prompt": "x", "picture": 3 })), ("edit_picture", json!({ "change": "x", "pictures": [0] })), ("other", json!({}))] {
            assert!(plan(tool, arguments.clone()).is_err(), "{tool} {arguments}");
        }
        assert!(super::plan("make_3d_model", &json!({}), &[]).is_err());
        assert!(super::plan("edit_picture", &json!({ "change": "x" }), &[Picture::missing("1.png")]).unwrap_err().contains("another computer"));
        assert_eq!(body(&json!({ "kind": "3d" }), &pictures)["images"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn reads_what_the_desktop_made() {
        let encode = |d: &[u8]| base64::engine::general_purpose::STANDARD.encode(d);
        let (picture, none) = (sample(8, 6), Value::Null);
        let answer = json!({ "files": [{ "name": "image_1.png", "data": encode(&picture.data) }] });
        let made = read(&answer, "make_picture", &none, None).unwrap();
        assert!(made.is_picture() && made.data.is_none() && made.title() == "Картинка");
        let mut answer = json!({ "files": [{ "name": "video_1.mp4", "data": encode(b"film") }] });
        let made = read(&answer, "make_video", &json!({ "seconds": 7 }), None).unwrap();
        assert!(made.is_video() && made.picture.is_none() && made.data.as_ref().unwrap().as_slice() == b"film" && made.title() == "Видео, 7 с");
        assert!(read(&answer, "make_video", &none, Some(&picture)).unwrap().picture.is_some());
        answer["poster"] = json!(encode(&picture.data));
        let made = read(&answer, "make_video", &none, None).unwrap();
        assert!(made.picture.is_some() && !made.is_picture());
        assert!(read(&json!({ "files": [{ "name": "a.exe", "data": "AAAA" }] }), "x", &none, None).is_err() && read(&none, "x", &none, None).is_err());
        let answer = json!({ "files": [{ "name": "music_1.mp3", "data": encode(b"song") }], "length": 151.2 });
        let song = read(&answer, "make_music", &json!({ "lyrics": "la", "seconds": 240 }), None).unwrap();
        assert!(song.is_music() && song.title() == "Песня, 2:31" && song.data.is_some() && song.picture.is_none());
        assert_eq!(read(&answer, "make_music", &json!({}), None).unwrap().title(), "Музыка, 2:31");
        let sound = read(&json!({ "files": [{ "name": "sound_1.mp3", "data": encode(b"bang") }] }), "make_sound", &json!({ "seconds": 3 }), None).unwrap();
        assert!(sound.is_sound() && !sound.is_music() && sound.title() == "Звук, 3 с");
        assert_eq!(copy_name(Path::new("/chats/5-17.glb")).as_deref(), Some("model-17.glb"));
    }
}
