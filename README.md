# llm-harness

Claude Code (on a Claude subscription) plans, decides and reviews; a local **Qwen4-35B-A3B** on your own GPU does the
bulk work: implementing planned changes, writing tests, reading huge files and logs. It works on the desktop that
runs the model and on a laptop over Tailscale. Everything falls back to Claude when the desktop is off, and while a game
runs on it delegated tasks wait for the game to end. A card with less memory can run Gemma 4 12B instead.

What changed in each version is in [CHANGELOG.md](CHANGELOG.md).

Claude Code talks to one model provider per session, so the harness does not point Claude Code at the local model.
It keeps Claude Code on the subscription and hands work to a separate executor (Qwen Code) through skills and hooks.

## What you get

- **Delegation in Claude Code.** While the local model is up, a SessionStart hook gives Claude a
  [delegation policy](harness/hooks/delegation-policy.md): implementation goes to Qwen, judgement stays with Claude.
- **`qexec`**: Claude writes a plan with a verify command; Qwen Code implements it in a separate git worktree and
  branch; the verify command runs; Claude reviews the diff and proposes a merge. While a game runs the task waits, and
  a task that a game interrupts starts over from a clean worktree. Falls back to Claude Sonnet when the model is down;
  `--executor qwen` uses only the local model (e.g. for an unattended overnight run with `--timeout-min 480`).
- **`shunt`**: big reads (files over ~100 KB, many files, long logs, screenshots) go to Qwen, which answers with
  `path:line` citations, so the raw content never fills Claude's context. A Read hook nudges Claude to use it.
- **`gen`**: pictures, picture edits, videos with sound (up to 10 seconds), textured 3D models, songs, music and sound effects from the same GPU, by a request to Claude Code or
  from a terminal. Optional, needs about 185 GB for ComfyUI and the models.
- **Status line**: `[Opus …] · repo · ctx 12% · ● Qwen` shows whether the local model is available.
- **`ask`**: one-shot questions to the local model from any terminal, falls back to Claude Haiku.
- **Chat in LLM Manager**: the button "Чат" opens a window to talk to the local model, on the desktop and on clients. Enter
  sends, Shift+Enter makes a new line. During a game a question waits for its end. Pictures can
  be pasted or dropped into the window. All computers have the same conversations: the
  desktop keeps them in `~/.llm-harness/chats`, clients have a copy there; "История" opens and deletes them. Pictures,
  videos, 3D models and sounds stay on the computer where you added or asked for them; "Скачать" copies one to another. The model
  searches the web and reads pages when an answer needs facts, and links its sources. Two switches under the field:
  "Размышления" (without them answers come about three times faster and are less careful) and "Интернет".
  With the optional media models it also makes pictures, videos, 3D models, songs and sounds, or changes a picture, when you ask for it in
  words; a click on the result opens it.
- **Web chat with web search**: llama-server's built-in web UI plus a small MCP server with `web_search` (Exa,
  or Parallel and DuckDuckGo while that one refuses; no key) and `web_fetch` (refuses local and private addresses).
- **Editors**: the Claude Code extension for VS Code and Cursor gets the hooks, skills and delegation (the status line
  is shown by the CLI); Continue gets a direct Qwen chat and Agent mode (set tool policies to "Automatic" for
  unattended work).
- **LLM Manager**: a tray program on the desktop. Models load on request and unload after 5 idle minutes. When a game
  starts, the model is unloaded at once and requests are refused until 2 minutes after the game closes. One button frees
  the GPU for anything else. The window lists the `qexec` tasks of both machines.
- **LLM Manager on a client** (a Mac or another Windows computer): the same window under an icon in the menu bar or the
  tray. It shows whether a model runs, a game is on or tasks wait, frees the desktop's GPU, says when a task is done, and
  sets up a new client.

## How it works

```mermaid
flowchart TB
  Claude[("Claude (subscription)<br/>plans, decides, reviews")]
  subgraph Laptop["Laptop (macOS or Windows)"]
    CCL["Claude Code"] -- qexec --> QCL["Qwen Code"]
    ASK["ask, Continue, browser"]
  end
  subgraph Desktop["Desktop (Windows, NVIDIA GPU)"]
    CCD["Claude Code"] -- qexec --> QCD["Qwen Code"]
    LM["LLM Manager<br/>watches for games"]
    SW["llama-swap<br/>loads and unloads on demand"]
    LS["llama-server: Qwen4-35B-A3B<br/>web UI + web search tools"]
    LM -- "starts, pauses" --> SW
    SW --> LS
    QCD --> SW
  end
  CCL --> Claude
  CCD --> Claude
  QCL -- Tailscale --> SW
  CCL -. shunt .-> SW
  ASK -- Tailscale --> SW
```

Executors and `shunt` run where the code is (laptop or desktop); only model requests cross the network. llama-swap
listens on 127.0.0.1, `tailscale serve` passes requests from your tailnet to it, and every model request needs the API
key.

## My setup and numbers

- RTX 5090 (32 GB), Ryzen 7 7800X3D, 64 GB RAM, Windows 11; MacBook Pro as the laptop.
- llama.cpp b13001 (CUDA 13.x), [ggml-org/Qwen4-35B-A3B-GGUF](https://huggingface.co/ggml-org/Qwen4-35B-A3B-GGUF):
  `Q4_K_M` + `mmproj` Q8_0 (vision, on the GPU: about 1 GiB of VRAM, a screenshot answer takes about 1 s instead of 17-19 s on the CPU) + the `MTP` draft for speculative decoding (depth 2). It is a
  35B mixture-of-experts model with about 3B active parameters. The 13 GiB `per_layer_token_embd` table is only
  looked up, so it stays in system RAM (`-ot per_layer_token_embd=CPU`); the rest is about 20 GiB on the GPU.
- One slot of 262144 tokens, q8_0 KV cache (only 10 of its 40 layers use full attention, about 10 KiB of KV per
  token): about 29 GiB of VRAM in use, about 230 tokens/s generation at a short context and about 120 tokens/s at
  250K tokens, prefill 6-7K tokens/s. Thinking stays on; `reasoningBudget` caps a runaway thought at 24K tokens.
- Qwen Code is told the real limits in `~/.qwen/settings.json`: `contextWindowSize` 229376 and `max_tokens` 32768, so
  a prompt plus its answer always fits the slot and compaction (at 80%) starts long before the server would refuse.
- The model loads in 10-14 s on the first request and frees the GPU 1-2 s after a game starts.
- On a small test task Qwen took 95 s and Claude Sonnet 28 s: the local model saves subscription quota, not time.

With less VRAM, pick a smaller quant or context in [server/server.json](server/server.json).

## Repository layout

| Path | What |
|---|---|
| `server/llmctl.ps1` | start/stop/status of llama-server without llama-swap, for diagnostics |
| `manager/` | LLM Manager, a tray program in Rust and [Slint](https://slint.dev): owns llama-swap, watches for games, shows the window |
| `server/manager-core.ps1` | the llama-server command line for `llmctl.ps1`; `manager/src/core.rs` has the same rules |
| `server/test/` | manager tests: `core.ps1` runs anywhere, `manager-e2e.ps1` and `setup-e2e.ps1` (the first start) need a disposable Windows machine (CI) and the program |
| `server/catalog.json` | what LLM Manager downloads on a new server: addresses, sizes, SHA-256 |
| `server/server.json` | model files, context, slots, KV type, MTP, MCP, sampling for code and for the chat: edit for your machine |
| `server/install-shortcuts.ps1` | deploys everything to `C:\llm`, downloads LLM Manager from the latest release, creates the desktop and logon shortcuts, sets up `tailscale serve` |
| `server/media/` | ComfyUI behind llama-swap: `media-server.mjs` holds a request open until the file is ready, `workflows.mjs` has the graphs |
| `server/mcp/web.mjs` | MCP server for both chats: `web_search`, `web_fetch` |
| `server/bench.ps1` | decode, prefill, tool-call and vision checks |
| `harness/hooks/` | SessionStart (status + delegation policy), PreToolUse(Read) (big files -> shunt) |
| `harness/qexec/`, `harness/shunt/`, `harness/gen/` | the delegation tools and the generator of pictures, videos, 3D models and sounds; `harness/skills/` tells Claude how to use them |
| `harness/lib/backend.mjs` | finds a healthy endpoint, cached for 30 s |
| `harness/lib/queue.mjs` | waiting for a game to end, one task at a time, reports to LLM Manager |
| `client/` | `install.sh` puts LLM Manager on a Mac, `install-windows.ps1` (called by the program) on a Windows client; `ask`, its installer for the Mac, the Continue installer |
| `install.ps1` | installs or updates LLM Manager on Windows |
| `install.mjs` | installs hooks, status line and skills into `~/.claude` (`--uninstall` reverts) |
| `tools/llm-discovery.ps1` | read-only survey of a Windows machine before you start |

Everything except LLM Manager is plain Node (20+, no dependencies; 22+ to run the tests) or Windows PowerShell 5.1.
`npm test` runs the test suite. LLM Manager needs no compiler on the desktop: GitHub Actions builds it and publishes a
release when the version in `manager/Cargo.toml` changes, with the notes from [CHANGELOG.md](CHANGELOG.md). `cargo test` in `manager/` also works on macOS and Linux;
`manager/bundle-mac.sh` packs the application for the Mac.

## Setup

### 1. Model server (Windows desktop)

Needs an NVIDIA card (30 GB of VRAM for Qwen4 35B, 11 GB for Gemma 4 12B) and, for clients, [Tailscale](https://tailscale.com),
signed in. For Claude Code on the desktop itself also Node 22+. Paste this into PowerShell:

```powershell
irm https://raw.githubusercontent.com/SergeiPleshkov/llm-harness/main/install.ps1 | iex
```

LLM Manager opens and asks what the computer is. For a server it asks for the model, downloads llama.cpp, llama-swap and
the model into `C:\llm` (35 GB for Qwen, 8 GB for Gemma), checks their SHA-256, creates the API key, sets up the shortcuts,
Tailscale and Claude Code, and asks the model a first question. The download stops while a game runs and goes on after a
restart. The list of files is [server/catalog.json](server/catalog.json). The program is not signed, so Smart App Control
in Windows 11, where it is on, may refuse to start it.

A second Windows computer becomes a client the same way: choose "Клиент" and accept it on the desktop, as in step 3. It gets
the hooks, the skills, Qwen Code, `ask` (open a new terminal) and notifications about finished tasks. PowerShell 5.1 sends
Cyrillic text through a pipe as `?`; run `$OutputEncoding = [Text.Encoding]::UTF8` first or use `cmd`.

<details><summary>By hand</summary>

1. Install [Tailscale](https://tailscale.com) on the desktop and the laptop and sign in to the same tailnet.
2. Download a CUDA build of llama.cpp from its [releases](https://github.com/ggml-org/llama.cpp/releases)
   (`llama-<build>-bin-win-cuda-<ver>-x64.zip` and the matching `cudart-…` zip) and unpack both into
   `C:\llm\bin\<build>` (the path in `server.json`).
3. Download the model files listed in [server/server.json](server/server.json) into `C:\llm\models` (their
   exact addresses and SHA-256 are in [server/catalog.json](server/catalog.json); `server.json` has one entry per model under `profiles`, and
   `llmctl.ps1 up -Profile <name>` starts another one).
4. Create the API key, readable only by you (PowerShell):
   ```powershell
   New-Item -ItemType Directory -Force C:\llm\secrets | Out-Null
   $b = New-Object byte[] 32; [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($b)
   [IO.File]::WriteAllText('C:\llm\secrets\api-key.txt', [Convert]::ToBase64String($b).TrimEnd('=').Replace('+','-').Replace('/','_'))
   icacls C:\llm\secrets\api-key.txt /inheritance:r /grant:r "$($env:USERNAME):F"
   ```
5. Only if you want to run the model without LLM Manager, through `llmctl.ps1`: allow port 8080 from Tailscale only
   (PowerShell as administrator). With LLM Manager nothing listens outside 127.0.0.1, and `tailscale serve` needs no rule.
   ```powershell
   New-NetFirewallRule -DisplayName "llm-server 8080 (Tailscale only)" -Direction Inbound -Action Allow -Protocol TCP -LocalPort 8080 -RemoteAddress 100.64.0.0/10 -InterfaceAlias Tailscale
   ```
   If Windows asks whether to allow `llama-server.exe`, do not press Cancel: that creates block rules
   (`llmctl` warns when it finds them).
6. Download the Windows build of [llama-swap](https://github.com/mostlygeek/llama-swap/releases) (v285 or newer) and
   unpack it into `C:\llm\bin\llama-swap`.
7. Deploy and create the shortcuts:
   ```powershell
   powershell -ExecutionPolicy Bypass -File server\install-shortcuts.ps1
   ```
   `-Root D:\llm` installs elsewhere; then change the paths in `server.json` too, and after step 2 the `keyFile` in
   `~/.llm-harness/config.json`.
8. Open **LLM Manager** once; after that it starts in the tray at logon, without loading a model. It finds games by
   their Steam, Epic or Riot folder, and otherwise by a full-screen program that keeps the GPU busy for 5 seconds.
   Wrong guesses are fixed in the tray menu: "Это игра" / "Это не игра". Its log is `C:\llm\logs\manager.log`.
   The program is not signed, so Smart App Control in Windows 11, where it is on, may refuse to start it.

   llama-swap listens on this PC only, and `tailscale serve` passes the laptop's requests to it at the same address as
   before. The web chat is at `/upstream/heavy/` on that address; the browser asks for a login: any
   user name, with the API key as the password.

   To run the model without the manager, choose "Выход" in the tray and use
   `powershell -ExecutionPolicy Bypass -File C:\llm\llmctl.ps1 up|down|status|logs`. Nothing watches for games then.

</details>

### Optional: pictures, videos, 3D, music and sounds

1. Unpack `ComfyUI_windows_portable_nvidia.7z` from the [ComfyUI releases](https://github.com/Comfy-Org/ComfyUI/releases)
   (0.49.0 is tested) into `C:\llm\comfy`.
2. Put the files listed under `FILES` in [workflows.mjs](server/media/workflows.mjs) into
   `C:\llm\comfy\ComfyUI_windows_portable\ComfyUI\models\<folder>`. They are on Hugging Face.
   Without a login: Comfy-Org (Z-Image-Turbo, Wan 2.2, Pixal3D, MoGe, BiRefNet, FLUX.2 VAE, ACE-Music-V1-Flash, stable-audio-3) and
   black-forest-labs/FLUX.2-klein-4b-fp8. After signing in and accepting the license on the page of the model:
   [Lightricks/LTX-2.5](https://huggingface.co/Lightricks/LTX-2.5), whose license page also allows Lightricks to use your
   contact details for advertising, and
   [black-forest-labs/flux-3-image-klein-comfy](https://huggingface.co/black-forest-labs/flux-3-image-klein-comfy).
3. Restart LLM Manager. It adds the model `media` to llama-swap when that folder exists, and the chat offers it then.

| Task | Model | License |
|---|---|---|
| pictures | FLUX 3 Klein | FLUX Kommunity License: private use; pictures may be sold below $5M yearly revenue, after a check |
| pictures, `--model zimage` | Z-Image-Turbo | Apache 2.0 |
| picture edits | FLUX.2 Klein 4B | Apache 2.0 |
| videos with sound | LTX-2.5 | LTX-2.x Community License: free below $10M yearly revenue; published videos must be marked as made by AI |
| videos, `--model wan` | Wan 2.2 14B with the 4-step LoRA | Apache 2.0 |
| 3D | Pixal3D; `media-server` then turns the model upright | MIT, its DINOv3 encoder has its own license |
| songs and music | [ACE Music](https://acemusic.ai) V1 Flash | its Community License: free below $500,000 yearly revenue, not for a service that sells music; a program that uses it shows a link to ACE Music |
| sounds | Stable Audio 3 Medium; `--model small`: Small SFX | Stability AI Community License: free below $1M yearly revenue |

Only these fixed workflows are reachable from the network. ComfyUI itself listens on 127.0.0.1, without custom nodes.

### 2. Claude Code on the desktop

Needs Node 22+, git and Claude Code signed in. `install.mjs` edits `~/.claude/settings.json` and saves a timestamped
backup next to it first.

```bash
npm i -g @qwen-code/qwen-code@0.26.4
node install.mjs                       # hooks, status line, skills; config from C:\llm\server.json
node harness/lib/backend.mjs --fresh   # expect: qwen4-35b-a3b @ http://127.0.0.1:8080: ok
```

Start a new Claude Code session: the status line shows `● Qwen`.

Optional on the desktop: `node client/ask.mjs "question"` asks the model from a terminal; Continue is set up with
`node client/install-continue.mjs --url http://127.0.0.1:8080 --key-file C:\llm\secrets\api-key.txt`.

### 3. Laptop (macOS, Apple silicon)

Needs [Tailscale](https://tailscale.com), Node 22+ and Claude Code signed in. Leave LLM Manager running on the desktop and
paste this into the Terminal:

```bash
curl -fsSL https://raw.githubusercontent.com/SergeiPleshkov/llm-harness/main/client/install.sh | sh
```

LLM Manager opens, finds the desktop in your tailnet and asks it for the key. Compare the code and press "Подключить" on
the desktop. The key goes into the Keychain; then the hooks, the skills, Qwen Code and `ask` are installed. A laptop that is
set up already only gets the icon.

The application has no Apple developer signature. macOS blocks such programs when a browser downloads them, so use the
command and not the zip from the releases page.

<details><summary>By hand, without the application</summary>

Needs Node 22+, git and Claude Code signed in. Put the API key into the Keychain (paste it when asked):

```bash
security add-generic-password -a "$USER" -s llm-harness -w
```

Then:

```bash
git clone https://github.com/SergeiPleshkov/llm-harness.git ~/Projects/llm-harness
cd ~/Projects/llm-harness
npm i -g @qwen-code/qwen-code@0.26.4
node install.mjs --remote http://<desktop-tailscale-ip>:8080
node harness/lib/backend.mjs --fresh                         # expect: ... : ok
sh client/install-mac.sh http://<desktop-tailscale-ip>:8080  # the ask command
node client/install-continue.mjs                             # optional: Continue chat on Qwen
```

</details>

### 4. Updating

- **Windows, set up by LLM Manager**: run the command from step 1 again.
- **Laptop with LLM Manager**: run the command from step 3 again. If you installed by hand from a clone, the hooks point
  there: `git pull` in it too.
- **Desktop and a laptop set up by hand**: `git pull` in the repo; hooks and skills point into it.
- **Desktop**, when `server/` changed: run `server\install-shortcuts.ps1` again (step 1.7). Choose "Выход" in the tray
  first and open LLM Manager afterwards.
- **After a change of model**: run `node client/install-continue.mjs` again (with `--inline-key` if you used it before).
  On a laptop, `bash client/update-mac.sh` moves an install from the time of Qwen3.8 to the current model.
- **`ask` on a Mac** is a copy that updates of LLM Manager do not touch: run `sh client/install-mac.sh http://<desktop-tailscale-ip>:8080` when `client/ask.mjs`
  changed. On a Windows client it is updated with LLM Manager.

### One model, two sets of settings

`server.json` has them in the profile of the model, and llama-swap applies them by the name in the request, without loading
the model again:

- `sampling`: for everything that sends no values of its own, that is Qwen Code. The values are those of the [eval](eval/README.md).
- `chat`: for the model name `chat`, which the chat of LLM Manager uses, together with the adapter in `lora`.

A server that was set up before 1.7.0 keeps its `server.json`: copy `sampling`, `lora` and `chat` from
[server/server.json](server/server.json) into its profile, download the adapter (its address is in
[server/catalog.json](server/catalog.json)) and restart LLM Manager. Without them the chat works with the settings for code.

## Using it

- **Just work in Claude Code.** With `● Qwen` in the status line Claude follows the delegation policy: it says in one
  line what it hands to Qwen, runs `qexec`, reviews the diff and asks before merging. You can also ask directly
  (`/qexec`, `/shunt`, or "hand the implementation to Qwen"). Edit
  [delegation-policy.md](harness/hooks/delegation-policy.md) to change what gets delegated.
- **Which model answered.** qexec reports `executor: … via qwen-code` or `fallback: <reason>` (Sonnet did it);
  shunt answers end with `[shunt read: qwen4-35b-a3b, …]`; `ask` prints `[ask: local model unavailable …]` when it
  falls back. Logs are in `~/.llm-harness/logs/` (`delegations.jsonl`, `shunt.jsonl`, `hooks.jsonl`).
- **While you play**, the status line shows `○ Qwen: paused`. `qexec` tasks wait and start by themselves about 2 minutes
  after the game closes; the 20 minute limit counts only the run itself. Local tasks go one at a time. `ask` and
  `shunt` do not wait: `ask` goes to Claude Haiku, and Claude reads the files itself.
  `node harness/qexec/qexec.mjs list` shows `queued`, `running` and `interrupted` tasks. The waiting is done by the qexec
  process, so closing its session or rebooting interrupts the task: `qexec.mjs resume <id>` starts it again.
- **Pictures and videos in the chat**: "нарисуй…", "сделай видео на 8 секунд, как…", "оживи эту картинку", "сделай из неё 3D-модель". The language model
  writes the request and leaves the GPU to the media model, so the next question after that waits until it is loaded again.
- **Songs and sounds in the chat**: "сочини песню про …", "сделай спокойную музыку для видео", "сделай звук скрипящей двери". The model writes the
  words of a song itself unless you give them. A click on the result plays it. Music is made with [ACE Music](https://acemusic.ai).
- **`gen`**: ask Claude Code for a picture, a video, a 3D model, a song or a sound, or run `node harness/gen/gen.mjs image "a red cube"`
  (also `edit`, `video`, `3d`, `music`, `sound`).
- **`ask "question"`**, `cat log | ask "what failed?"`, `ask --image shot.png "what is wrong?"`, `ask --claude …`.
- **Web chat**: open `http://<desktop-tailscale-ip>:8080/upstream/heavy/` and sign in with any user name and the API
  key as the password. The model can search the web
  and read pages; calls are logged to `C:\llm\logs\web-mcp.jsonl`.
- **Editors**: install the Claude Code extension (VS Code or Cursor) and, optionally, Continue. Cursor's own chat
  cannot use the local model: Cursor sends model requests through its servers, which cannot reach Tailscale.

## Configuration

| File | Machine | Purpose |
|---|---|---|
| `C:\llm\server.json` | desktop | llama-server settings (deployed from `server/server.json`). Optional for the manager: `idleUnloadSeconds` (300), `gameCooldownSeconds` (120), `swapBin` |
| `~/.llm-harness/config.json` | both | endpoint(s) for hooks, qexec, shunt, gen and `ask`: `url`, `model`, `keyFile` / `keyCommand` / `keyEnv`; optional `context` (the slot size, for the limits of Qwen Code) and `tasksUrl` (LLM Manager's task list, by default the next port) |
| `~/.llm-harness/client.json` | both | endpoint for the Continue installer and, if it is there, for `ask` instead of the one in `config.json` |
| `harness/hooks/delegation-policy.md` | both | what Claude delegates while the local model is up |
| `~/.continue/config.yaml`, `.env` | both | Continue, written by `client/install-continue.mjs` |

## Security

- No secrets in the repo. The key lives in a file readable only by you (`C:\llm\secrets\api-key.txt` on the desktop,
  `~/.llm-harness/api-key.txt` on a Windows client) or in the Keychain (Mac) and
  reaches executors through environment variables, never the command line. Copies you create on purpose: Continue
  keeps it in `~/.continue/.env` (mode 600, or in `config.yaml` with `--inline-key`), and the web UI keeps it in
  the browser where you entered it.
- llama-swap and llama-server listen on 127.0.0.1 only; `tailscale serve` makes llama-swap reachable from your tailnet.
  Models, logs, metrics and the web chat need the key. `/health` and llama-swap's own page `/ui/` open without it, so
  share the tailnet only with devices you trust. `llmctl.ps1`, the way without the manager, also listens on the
  Tailscale address; the firewall rule limits that to the Tailscale interface and range.
- LLM Manager listens on the next port, 8081, in the same way: 127.0.0.1 plus `tailscale serve`. With the key it takes the
  title and state of `qexec` tasks, tells what its window shows, and accepts the window's button. Without the key any device
  in the tailnet can only see that it is there and ask to be connected: that opens a question on the desktop, never during a
  game, and the key is sent after you press "Подключить".
- `web_fetch` refuses localhost, private, link-local and Tailscale addresses, also after redirects and at connect
  time, so the model cannot reach services on your machines through it.
- **The executors are not sandboxed.** Qwen Code runs with `--approval-mode yolo` and the Sonnet fallback may use
  Bash, both as your user: they can run any command and touch files outside the repo. The separate git worktree only
  keeps their changes off your branch until you merge. Delegate only plans you would let a colleague run on your
  machine, and review the diff before merging.

## Things I learned the hard way

- Windows PowerShell 5.1 reads BOM-less scripts in the ANSI code page: keep `.ps1` files with non-ASCII text in
  UTF-8 with BOM.
- Processes started from Claude Code's shell tool on Windows live in a job object and are killed later. Start the
  server with the shortcut (or via `Win32_Process.Create`), not from an agent's shell.
- Pressing Cancel in the Windows "allow access" dialog silently adds inbound block rules.
- llama-server with a narrow `--cors-origins` also checks the Host header, so requests that arrive under the desktop's
  Tailscale address get 403. Behind llama-swap it therefore runs with `*`, and llama-swap limits the browser origins.
- An NVIDIA driver profile does not tell a game from other programs: Chrome, Explorer and Discord have one too.
- `taskkill` without `/f` does nothing to a windowless llama-server, so unloading would take 10 s instead of 1.
- Qwen4 35B slips Chinese, Korean or English words into Russian text, and neither sampling nor the prompt stops it. A
  [small LoRA for the last layer](https://huggingface.co/LPFchan/Qwen4-35B-A3B-Multilingual-Fix-LoRA) helps: 5 of 30 answers
  had such letters instead of 12 of 20, and 9 of 30 without thinking. A stronger adapter makes it worse. llama-server
  loads it switched off (`--lora-init-without-apply`), and only the model name `chat` turns it on, so code is written by
  the unchanged model.
- DuckDuckGo answers with a bot check after two or three searches in a row, and Bing's feed gives a program results that have
  nothing to do with the question. The search services for agents, Exa and Parallel, work without a key and return the text
  that answers it. Your searches go to them, not the conversation.

## Credits

The `shunt` idea comes from Spotify's [shunt plugin](https://github.com/spotify/portal-ai-plugins/tree/main/plugins/shunt).
Built on [llama.cpp](https://github.com/ggml-org/llama.cpp), [llama-swap](https://github.com/mostlygeek/llama-swap), [Qwen Code](https://github.com/QwenLM/qwen-code),
[ggml-org GGUFs](https://huggingface.co/ggml-org), [Tailscale](https://tailscale.com) and
[Continue](https://github.com/continuedev/continue). Most of the code was written with Claude Code.

## License

[MIT](LICENSE)
