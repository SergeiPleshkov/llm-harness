//! Rules without side effects on the system: server.json, the llama-server command line, the llama-swap config, what
//! counts as a game, when models may run, and the task list. `server/manager-core.ps1` has the same rules for llmctl.

use serde_json::{Map, Value, json};
use std::path::Path;
use std::time::{Duration, Instant};

// --- server.json ----------------------------------------------------------------------------------------------------

/// Settings shared by every model stay at the top level; model-specific ones live in `profiles.<name>` and override them.
pub fn read_config(root: &Path) -> Result<Value, String> {
    let file = root.join("server.json");
    let mut cfg = read_json(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let Some(profiles) = cfg["profiles"].as_object().cloned() else { return Ok(cfg) };
    let name = match cfg["profile"].as_str() {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => profiles.keys().next().cloned().unwrap_or_default(),
    };
    let selected = profiles.get(&name).and_then(Value::as_object);
    let selected = selected.ok_or_else(|| format!("no profile '{name}' in server.json"))?;
    for (key, value) in selected {
        cfg[key] = value.clone();
    }
    Ok(cfg)
}

/// Files written by Windows PowerShell start with a byte order mark.
pub fn read_json(file: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())
}

pub fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Absent, null, false, 0 and "" all mean "not set".
fn is_set(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

pub fn port(cfg: &Value) -> Result<u16, String> {
    cfg["port"].as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| (1..u16::MAX).contains(p)).ok_or_else(|| "server.json: no valid port".into())
}

pub fn server_files(cfg: &Value) -> Vec<(&'static str, String)> {
    let mut files: Vec<_> = ["bin", "model", "mmproj", "apiKeyFile"].map(|k| (k, text(&cfg[k]))).into();
    if is_set(&cfg["mtp"]["enabled"]) {
        files.push(("mtp.model", text(&cfg["mtp"]["model"])));
    }
    if is_set(&cfg["lora"]) {
        files.push(("lora", text(&cfg["lora"])));
    }
    files
}

pub fn server_args(cfg: &Value, host: &str, port: &str, mcp_config: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    let mut add = |parts: &[&str]| args.extend(parts.iter().map(|p| p.to_string()));
    let get = |key: &str| text(&cfg[key]);
    add(&["-m", &get("model"), "--mmproj", &get("mmproj"), "--alias", &get("alias"), "--host", host, "--port", port]);
    add(&["-ngl", "all", "-fa", "on", "-ctk", &get("kvType"), "-ctv", &get("kvType")]);
    add(&["--jinja", "--api-key-file", &get("apiKeyFile"), "--metrics"]);
    if is_set(&cfg["slotCtx"]) {
        // Every slot gets its own guaranteed context: one request can never starve the other of KV space.
        add(&["-np", &get("slots"), "--kv-unified-per-slot", &get("slotCtx")]);
    } else {
        add(&["-c", &get("ctx"), "-np", &get("slots"), "-kvu"]);
    }
    if cfg["mmprojOffload"] == json!(false) {
        add(&["--no-mmproj-offload"]);
    }
    // Tensors kept in system RAM (e.g. the big per-layer embedding lookup table of Qwen4: not worth VRAM).
    for tensor in strings(&cfg["cpuTensors"]) {
        add(&["-ot", &format!("{tensor}=CPU")]);
    }
    if is_set(&cfg["reasoningBudget"]) {
        add(&["--reasoning-budget", &get("reasoningBudget")]);
        if is_set(&cfg["reasoningBudgetMessage"]) {
            add(&["--reasoning-budget-message", &get("reasoningBudgetMessage")]);
        }
    }
    if !cfg["cacheRamMiB"].is_null() {
        add(&["--cache-ram", &get("cacheRamMiB")]);
    }
    let mtp = &cfg["mtp"];
    if is_set(&mtp["enabled"]) {
        add(&["--spec-type", "draft-mtp", "--spec-draft-model", &text(&mtp["model"]), "--spec-draft-n-max", &text(&mtp["nMax"])]);
    }
    // Loaded but off: only the requests that ask for it get it, see `chat` in swap_config.
    if is_set(&cfg["lora"]) {
        add(&["--lora", &get("lora"), "--lora-init-without-apply"]);
    }
    // For the programs that send no values of their own: Qwen Code.
    for (key, option) in [("temperature", "--temp"), ("top_p", "--top-p"), ("top_k", "--top-k"), ("min_p", "--min-p")] {
        if !cfg["sampling"][key].is_null() {
            add(&[option, &text(&cfg["sampling"][key])]);
        }
    }
    if let Some(path) = mcp_config {
        add(&["--mcp-servers-config", path]);
    }
    if is_set(&cfg["corsOrigin"]) {
        add(&["--cors-origins", &get("corsOrigin")]);
    }
    args
}

/// A list, or a single value where PowerShell unrolled a list of one.
pub fn strings(v: &Value) -> Vec<String> {
    match v {
        Value::Array(all) => all.iter().map(text).filter(|s| !s.is_empty()).collect(),
        other => Some(text(other)).filter(|s| !s.is_empty()).into_iter().collect(),
    }
}

/// llama-swap does not quote arguments, so values with spaces are quoted here.
pub fn join_command_line(parts: &[String]) -> String {
    let quoted = parts.iter().map(|p| if p.contains(char::is_whitespace) { format!("\"{p}\"") } else { p.clone() });
    quoted.collect::<Vec<_>>().join(" ")
}

/// llama-server spawns these MCP servers itself (stdio); the web UI shows their tools as web_search / web_fetch.
pub fn mcp_config(cfg: &Value, root: &Path) -> Value {
    let mcp = &cfg["mcp"];
    json!({ "mcpServers": { "web": {
        "command": mcp["node"], "args": [mcp["web"]], "timeout_ms": mcp["timeoutMs"],
        "env": { "WEB_MCP_LOG": root.join("logs").join("web-mcp.jsonl") },
    } } })
}

pub fn mcp_enabled(cfg: &Value) -> bool {
    is_set(&cfg["mcp"]["enabled"])
}

/// llama-swap reads YAML, and JSON is valid YAML.
pub fn swap_config(cfg: &Value, root: &Path, mcp_config: Option<&str>) -> Value {
    let ttl = cfg["idleUnloadSeconds"].as_u64().unwrap_or(300);
    // A windowless process ignores the polite taskkill, and llama-swap would wait 10 s before forcing it.
    let stop = "taskkill /f /t /pid ${PID}";
    // With any narrower --cors-origins llama-server also checks the Host header, and the laptop's requests carry the
    // desktop's Tailscale address: they would get 403. llama-swap limits the origins instead (security.cors below), and
    // both servers require the API key.
    let mut behind_swap = cfg.clone();
    behind_swap["corsOrigin"] = json!("*");
    let mut command = vec![text(&cfg["bin"])];
    command.extend(server_args(&behind_swap, "127.0.0.1", "${PORT}", mcp_config));
    let mut models = Map::new();
    let mut heavy = json!({ "cmd": join_command_line(&command), "cmdStop": stop, "aliases": [cfg["alias"]], "ttl": ttl });
    // The same model under the name "chat", with the settings for conversations. llama-swap makes the alias itself.
    let mut chat = cfg["chat"].clone();
    if is_set(&cfg["lora"]) {
        chat["lora"] = json!([{ "id": 0, "scale": 1.0 }]);
    }
    if chat.is_object() {
        heavy["filters"] = json!({ "setParamsByID": { "chat": chat } });
    }
    models.insert("heavy".into(), heavy);

    // Pictures, videos and 3D: ComfyUI behind media-server.mjs. llama-swap runs one model at a time, so it takes the GPU
    // from the language model and gives it back. Present when ComfyUI is unpacked into <root>\comfy.
    let comfy = root.join("comfy").join("ComfyUI_windows_portable");
    if comfy.exists() {
        let node = Some(text(&cfg["mcp"]["node"])).filter(|n| !n.is_empty());
        let node = node.unwrap_or_else(|| r"C:\Program Files\nodejs\node.exe".into());
        let path = |p: &Path| p.display().to_string();
        let (script, work) = (root.join("media").join("media-server.mjs"), root.join("run").join("media"));
        let command = [node, path(&script), "--port".into(), "${PORT}".into(), "--comfy".into(), path(&comfy), "--work".into(), path(&work)];
        models.insert("media".into(), json!({ "cmd": join_command_line(&command), "cmdStop": stop, "ttl": ttl }));
    }
    // Without this llama-swap lets pages from any origin call the API.
    let origin = if is_set(&cfg["corsOrigin"]) { text(&cfg["corsOrigin"]) } else { format!("http://127.0.0.1:{}", text(&cfg["port"])) };
    json!({
        "healthCheckTimeout": 300,
        "includeAliasesInList": true,
        "performance": { "disabled": true },    // no GPU polling
        "apiKeys": ["${env.LLM_API_KEY}"],      // set by LLM Manager, so the key never lands in this file
        "store": { "path": root.join("run").join("swap.sqlite") },
        "models": models,
        "security": { "cors": { "allowedOrigins": [origin] } },
    })
}

// --- games ----------------------------------------------------------------------------------------------------------

/// Things Steam installs next to games: SteamVR, Steamworks Shared, Wallpaper Engine, Lossless Scaling.
const STEAM_NOT_GAMES: [&str; 4] = ["250820", "228980", "431960", "993090"];

/// Programs that go full screen and use the GPU without being games.
const FULLSCREEN_NOT_GAMES: &[&str] = &[
    "chrome", "msedge", "firefox", "opera", "brave", "explorer", "vlc", "mpc-hc64", "mpv", "potplayermini64", "code", "cursor",
    "devenv", "windowsterminal", "claude", "discord", "telegram", "obs64", "blender", "resolve", "photoshop", "afterfx",
    "adobe premiere pro", "steam", "steamwebhelper", "lockapp", "applicationframehost", "photos", "powerpnt", "python",
    "llama-server", "llama-swap",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub id: u32,
    pub path: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub id: u32,
    pub path: String,
    pub name: String,
}

pub struct GameFolder {
    /// Lower case, with a separator at the end.
    path: String,
    name: String,
}

impl GameFolder {
    pub fn new(path: &str, name: &str) -> Self {
        Self { path: format!("{}\\", path.trim_end_matches(['\\', '/']).replace('/', "\\").to_lowercase()), name: name.into() }
    }
}

/// The user's own marks. They win over everything else.
#[derive(Default)]
pub struct Marks {
    pub games: Vec<String>,
    pub not_games: Vec<String>,
}

impl Marks {
    pub fn set(&mut self, path: &str, is_game: bool) {
        self.games.retain(|p| !same_path(p, path));
        self.not_games.retain(|p| !same_path(p, path));
        if is_game { &mut self.games } else { &mut self.not_games }.push(path.into());
    }
}

fn same_path(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// File name without folder and extension.
pub fn program_name(path: &str) -> &str {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// Values of `"key" "value"` pairs in Valve's text format, at any depth.
fn vdf_values(text: &str, key: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut strings: Vec<(String, usize, usize)> = Vec::new(); // text, start, end
    let mut chars = text.char_indices();
    while let Some((start, c)) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut value = String::new();
        while let Some((end, c)) = chars.next() {
            match c {
                '"' => {
                    strings.push((value, start, end + 1));
                    break;
                }
                '\\' => value.extend(chars.next().map(|(_, c)| c)),
                c => value.push(c),
            }
        }
    }
    let mut i = 0;
    while i + 1 < strings.len() {
        // A pair has nothing but blanks between its strings; the name of a section is followed by "{".
        let gap = &text[strings[i].2..strings[i + 1].1];
        if !gap.trim().is_empty() {
            i += 1;
            continue;
        }
        if strings[i].0.eq_ignore_ascii_case(key) {
            found.push(strings[i + 1].0.clone());
        }
        i += 2;
    }
    found
}

fn files(dir: &Path, prefix: &str, suffix: &str) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let wanted = entries.filter(|e| {
        let name = e.file_name().to_string_lossy().to_lowercase();
        name.starts_with(prefix) && name.ends_with(suffix)
    });
    wanted.filter_map(|e| std::fs::read(e.path()).ok()).map(|b| String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').to_owned()).collect()
}

pub fn steam_games(steam: &Path) -> Vec<GameFolder> {
    let mut libraries = vec![steam.to_path_buf()];
    let index = std::fs::read_to_string(steam.join("steamapps").join("libraryfolders.vdf")).unwrap_or_default();
    libraries.extend(vdf_values(&index, "path").into_iter().map(Into::into));
    // The registry and Steam's own list write the same folder in different case.
    libraries.sort_by_key(|l| l.display().to_string().to_lowercase());
    libraries.dedup_by_key(|l| l.display().to_string().to_lowercase());
    let mut games = Vec::new();
    for library in libraries {
        let apps = library.join("steamapps");
        for manifest in files(&apps, "appmanifest_", ".acf") {
            let first = |key: &str| vdf_values(&manifest, key).into_iter().next();
            let id = first("appid").unwrap_or_default();
            let Some(dir) = first("installdir") else { continue };
            if STEAM_NOT_GAMES.contains(&id.as_str()) {
                continue;
            }
            // CS2 has no proper name in its manifest.
            let name = if id == "730" { "Counter-Strike 2".into() } else { first("name").unwrap_or_else(|| dir.clone()) };
            games.push(GameFolder::new(&apps.join("common").join(dir).display().to_string(), &name));
        }
    }
    games
}

pub fn epic_games(manifests: &Path) -> Vec<GameFolder> {
    let all = files(manifests, "", ".item").into_iter().filter_map(|text| serde_json::from_str::<Value>(&text).ok());
    all.filter_map(|m| Some(GameFolder::new(m["InstallLocation"].as_str().filter(|p| !p.is_empty())?, m["DisplayName"].as_str().unwrap_or("?")))).collect()
}

/// Riot has no manifests worth parsing: every folder except the always running client is a game.
pub fn riot_games(dir: &Path) -> Vec<GameFolder> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.path().is_dir());
    let named = entries.map(|e| (e.path().display().to_string(), e.file_name().to_string_lossy().into_owned()));
    named.filter(|(_, name)| !name.eq_ignore_ascii_case("Riot Client")).map(|(path, name)| GameFolder::new(&path, &name)).collect()
}

/// Order of trust: "not a game", then "a game", then the folders of installed games.
pub fn find_game(processes: &[Process], folders: &[GameFolder], marks: &Marks) -> Option<Game> {
    processes.iter().find_map(|p| {
        let path = p.path.as_ref()?;
        if marks.not_games.iter().any(|m| same_path(m, path)) {
            return None;
        }
        let lower = path.to_lowercase();
        let name = if marks.games.iter().any(|m| same_path(m, path)) {
            program_name(path)
        } else {
            &folders.iter().find(|f| lower.starts_with(&f.path))?.name
        };
        Some(Game { id: p.id, path: path.clone(), name: name.into() })
    })
}

pub fn is_fullscreen_suspect(path: &str, marks: &Marks) -> bool {
    !marks.not_games.iter().any(|m| same_path(m, path)) && !FULLSCREEN_NOT_GAMES.contains(&program_name(path).to_lowercase().as_str())
}

// --- mode -----------------------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// Models may load.
    Free,
    Game(Game),
    /// A game has just closed and may be restarting.
    Cooldown(Instant),
}

pub struct Mode {
    pub phase: Phase,
    /// Paused by the user.
    pub manual: bool,
}

impl Mode {
    pub fn update(&mut self, game: Option<Game>, now: Instant, cooldown: Duration) {
        match (&self.phase, game) {
            (_, Some(game)) => self.phase = Phase::Game(game),
            (Phase::Game(_), None) => self.phase = Phase::Cooldown(now + cooldown),
            (Phase::Cooldown(until), None) if now >= *until => self.phase = Phase::Free,
            _ => {}
        }
    }

    pub fn models_allowed(&self) -> bool {
        self.phase == Phase::Free && !self.manual
    }
}

// --- tasks of qexec -------------------------------------------------------------------------------------------------

/// Without news for this long a task is gone: its qexec was killed or the laptop went away.
const TASK_SILENCE: Duration = Duration::from_secs(60);
const MAX_TASKS: usize = 50;

#[derive(Clone, Copy, PartialEq)]
enum TaskState {
    Queued,
    Running,
    /// A game interrupted it.
    Restart,
}

struct Task {
    id: String,
    title: String,
    state: TaskState,
    since: Instant,
    seen: Instant,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: String,
    pub status: String,
}

#[derive(Default)]
pub struct Tasks(Vec<Task>);

impl Tasks {
    /// One post: `{ id, title, state }`, state = queued | running | restart | done. Anything else is ignored.
    pub fn post(&mut self, body: &str, now: Instant) {
        let Ok(post) = serde_json::from_str::<Value>(body) else { return };
        let id = text(&post["id"]);
        let state = match post["state"].as_str() {
            Some("queued") => TaskState::Queued,
            Some("running") => TaskState::Running,
            Some("restart") => TaskState::Restart,
            Some("done") => return self.0.retain(|t| t.id != id),
            _ => return,
        };
        if id.is_empty() {
            return;
        }
        if let Some(task) = self.0.iter_mut().find(|t| t.id == id) {
            if task.state != state {
                (task.state, task.since) = (state, now);
            }
            task.seen = now;
        } else if self.0.len() < MAX_TASKS {
            let title = text(&post["title"]).chars().take(120).collect();
            self.0.push(Task { id, title, state, since: now, seen: now });
        }
    }

    pub fn drop_silent(&mut self, now: Instant) {
        self.0.retain(|t| now.saturating_duration_since(t.seen) <= TASK_SILENCE);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Running tasks first, then the waiting ones in the order they came.
    pub fn rows(&self, models_allowed: bool, now: Instant) -> Vec<Row> {
        let mut next = models_allowed;
        let (running, waiting): (Vec<_>, Vec<_>) = self.0.iter().partition(|t| t.state == TaskState::Running);
        let row = |t: &Task| {
            let status = match t.state {
                TaskState::Running => elapsed(now.saturating_duration_since(t.since)),
                _ if std::mem::take(&mut next) => "следующая".into(),
                TaskState::Restart => "начнётся заново".into(),
                TaskState::Queued => "в очереди".into(),
            };
            Row { name: t.title.clone(), status }
        };
        running.into_iter().chain(waiting).map(row).collect()
    }
}

pub fn elapsed(time: Duration) -> String {
    match time.as_secs() {
        s @ 0..60 => format!("идёт {s} с"),
        s => format!("идёт {} мин", s / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Value {
        read_config(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../server")).unwrap()
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("llm-manager-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn config_merges_the_profile_and_reads_a_bom() {
        assert_eq!(config()["alias"], "qwen4-35b-a3b");
        let dir = temp("config");
        std::fs::write(dir.join("server.json"), "\u{feff}{\"profile\":\"nope\",\"profiles\":{\"a\":{}}}").unwrap();
        assert!(read_config(&dir).unwrap_err().contains("no profile 'nope'"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The same line is expected from manager-core.ps1 in server/test/core.ps1.
    #[test]
    fn llama_server_command_line() {
        let line = join_command_line(&server_args(&config(), "127.0.0.1,100.64.0.1", "8080", Some(r"C:\llm\run\mcp.json")));
        assert_eq!(line, concat!(
            r"-m C:\llm\models\qwen4\Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf --mmproj C:\llm\models\qwen4\mmproj-Qwen4-35B-A3B-Q8_0.gguf ",
            r"--alias qwen4-35b-a3b --host 127.0.0.1,100.64.0.1 --port 8080 -ngl all -fa on -ctk q8_0 -ctv q8_0 --jinja --api-key-file C:\llm\secrets\api-key.txt --metrics ",
            "-np 1 --kv-unified-per-slot 262144 -ot per_layer_token_embd=CPU --reasoning-budget 24576 ",
            "--reasoning-budget-message \"I have thought long enough and must answer now with what I have.\" --cache-ram 4096 ",
            r"--spec-type draft-mtp --spec-draft-model C:\llm\models\qwen4\mtp-Qwen4-35B-A3B-Q4_0.gguf --spec-draft-n-max 2 ",
            r"--lora C:\llm\models\qwen4\qwen4-35b-a3b-multilingual-fix.gguf --lora-init-without-apply --temp 0.6 --top-p 0.95 --top-k 20 --min-p 0 --mcp-servers-config C:\llm\run\mcp.json",
        ));
    }

    #[test]
    fn swap_config_limits_origins_and_hides_the_key() {
        let mut cfg = config();
        cfg["corsOrigin"] = json!("http://tauri.localhost");
        let root = temp("swap");
        let swap = swap_config(&cfg, &root, None);
        let heavy = &swap["models"]["heavy"];
        let cmd = heavy["cmd"].as_str().unwrap();
        assert!(cmd.starts_with(r"C:\llm\bin\b13001\llama-server.exe -m ") && cmd.contains(" --host 127.0.0.1 --port ${PORT} "));
        assert!(cmd.ends_with(" --cors-origins *"), "the laptop must not be refused for its Host header");
        assert_eq!(heavy["aliases"], json!(["qwen4-35b-a3b"]));
        let chat = &heavy["filters"]["setParamsByID"]["chat"];
        assert_eq!((&chat["lora"], &chat["temperature"]), (&json!([{ "id": 0, "scale": 1.0 }]), &json!(0.6)));
        assert_eq!((&heavy["ttl"], &heavy["cmdStop"]), (&json!(300), &json!("taskkill /f /t /pid ${PID}")));
        assert_eq!(swap["security"]["cors"]["allowedOrigins"], json!(["http://tauri.localhost"]));
        assert_eq!(swap["performance"]["disabled"], true);
        assert_eq!(swap["apiKeys"], json!(["${env.LLM_API_KEY}"]));
        assert!(swap["models"]["media"].is_null());
        std::fs::create_dir_all(root.join("comfy/ComfyUI_windows_portable")).unwrap();
        let media = text(&swap_config(&cfg, &root, None)["models"]["media"]["cmd"]);
        assert!(media.starts_with("\"C:\\Program Files\\nodejs\\node.exe\" ") && media.contains(" --port ${PORT} --comfy "));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn steam_libraries() {
        let root = temp("steam");
        let (steam, second) = (root.join("Steam"), root.join("Games"));
        std::fs::create_dir_all(steam.join("steamapps")).unwrap();
        std::fs::create_dir_all(second.join("steamapps")).unwrap();
        let same = steam.display().to_string().replace('\\', "\\\\").replace("Steam", "steam");
        let path = second.display().to_string().replace('\\', "\\\\");
        std::fs::write(steam.join("steamapps/libraryfolders.vdf"), format!("\"libraryfolders\"\n{{ \"0\" {{ \"path\" \"{same}\" }} \"1\" {{ \"path\" \"{path}\" }} }}")).unwrap();
        let manifest = |lib: &Path, id: &str, name: &str| {
            let text = format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{id}\"\n\t\"name\"\t\t\"{name}\"\n\t\"installdir\"\t\t\"dir {id}\"\n}}");
            std::fs::write(lib.join(format!("steamapps/appmanifest_{id}.acf")), text).unwrap();
        };
        manifest(&steam, "730", "appid_730");
        manifest(&steam, "250820", "SteamVR");
        manifest(&second, "632470", "Disco \\\"Elysium\\\"");
        let mut names: Vec<_> = steam_games(&steam).into_iter().map(|g| g.name).collect();
        names.sort();
        assert_eq!(names, ["Counter-Strike 2", "Disco \"Elysium\""]);
        std::fs::remove_dir_all(root).unwrap();
    }

    const CS2: &str = r"c:\steam\steamapps\common\counter-strike global offensive\game\bin\win64\cs2.exe";

    fn process(path: &str) -> Process {
        Process { id: 7, path: Some(path.into()) }
    }

    fn cs2() -> Option<Game> {
        Some(Game { id: 7, path: CS2.into(), name: "Counter-Strike 2".into() })
    }

    #[test]
    fn games_are_found_by_folder_and_marks() {
        let folders = [GameFolder::new(r"C:\Steam/steamapps\common\Counter-Strike Global Offensive", "Counter-Strike 2")];
        let mut marks = Marks::default();
        let all = [Process { id: 1, path: None }, process(r"C:\Windows\explorer.exe"), process(CS2)];
        assert_eq!(find_game(&all, &folders, &marks), cs2());
        let longer = [process(r"C:\Steam\steamapps\common\Counter-Strike Global Offensive Tools\x.exe")];
        assert_eq!(find_game(&longer, &folders, &marks), None);
        marks.set(&CS2.to_uppercase(), false);
        assert_eq!(find_game(&all, &folders, &marks), None, "the mark \"not a game\" wins");
        marks.set(CS2, true);
        assert!(marks.not_games.is_empty());
        marks.set(r"D:\Own\thing.exe", true);
        assert_eq!(find_game(&[process(r"d:\own\thing.exe")], &[], &marks).unwrap().name, "thing");
        assert!(!is_fullscreen_suspect(r"C:\Program Files\Google\Chrome\Application\Chrome.exe", &marks));
        assert!(is_fullscreen_suspect(r"D:\Games\new.exe", &marks));
    }

    #[test]
    fn modes() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let cooldown = Duration::from_secs(120);
        let mut m = Mode { phase: Phase::Free, manual: false };
        assert!(m.models_allowed());
        m.update(cs2(), t, cooldown);
        assert!(!m.models_allowed());
        m.update(None, t, cooldown);
        m.update(None, at(119), cooldown);
        assert_eq!(m.phase, Phase::Cooldown(at(120)));
        m.update(cs2(), at(119), cooldown);
        assert!(matches!(m.phase, Phase::Game(_)), "the game came back");
        m.update(None, at(200), cooldown);
        m.update(None, at(320), cooldown);
        assert!(m.models_allowed());
        m.manual = true;
        for (game, s) in [(cs2(), 400), (None, 400), (None, 520)] {
            m.update(game, at(s), cooldown);
        }
        assert!(m.phase == Phase::Free && !m.models_allowed(), "a manual pause outlives a game");
    }

    #[test]
    fn tasks() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let mut tasks = Tasks::default();
        let rows = |tasks: &Tasks, allowed, now| tasks.rows(allowed, now).iter().map(|r| format!("{}: {}", r.name, r.status)).collect::<Vec<_>>().join(", ");
        tasks.post(r#"{"id":"b","title":"B","state":"queued"}"#, t);
        tasks.post(r#"{"id":"a","title":"A","state":"running"}"#, t);
        tasks.post(r#"{"id":"c","title":"C","state":"queued"}"#, t);
        assert_eq!(rows(&tasks, true, at(5)), "A: идёт 5 с, B: следующая, C: в очереди");
        tasks.post(r#"{"id":"a","title":"A","state":"running"}"#, at(50));
        assert_eq!(rows(&tasks, true, at(185)), "A: идёт 3 мин, B: следующая, C: в очереди", "news do not reset the time");
        tasks.post(r#"{"id":"a","title":"A","state":"restart"}"#, at(50));
        assert_eq!(rows(&tasks, false, at(50)), "B: в очереди, A: начнётся заново, C: в очереди");
        tasks.drop_silent(at(70));
        assert_eq!(rows(&tasks, false, at(70)), "A: начнётся заново");
        tasks.post(r#"{"id":"a","state":"done"}"#, at(70));
        for bad in ["not json", "{}", "[]", r#"{"id":"x","state":"other"}"#, r#"{"state":"queued"}"#] {
            tasks.post(bad, t);
        }
        assert!(tasks.is_empty());
    }
}
