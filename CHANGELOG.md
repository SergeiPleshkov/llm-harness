# Changelog

Versions are those of LLM Manager (`manager/Cargo.toml`); a new one makes a [release](https://github.com/SergeiPleshkov/llm-harness/releases).
Changes to the rest of the repository are listed under the version they came with. New entries go under "Unreleased", and
the section gets its number and date together with the version.

## Unreleased

## 1.10.0 - 2026-12-30

- The chat makes songs, music and sounds when it is asked to: "сочини весёлую песню про кота", "сделай звук дождя по крыше". Songs are up to 10
  minutes long, with words in Russian and 29 other languages. A click plays the result, "Сохранить в «Загрузки»" keeps a copy.
- `gen music` and `gen sound` do the same for Claude Code and the terminal.
- It needs two more models on the desktop, ACE Music V1 Flash and Stable Audio 3: see README. Update the desktop before the clients:
  an older version does not know these files.

## 1.9.0 - 2026-12-24

- Pictures, videos and 3D models stay on the computer where they were added or asked for. Other computers get the conversation
  only, and show such a file as "на другом компьютере" with the button "Скачать", which brings a copy. If the other computer
  is off, the copy comes when it is on again and LLM Manager still runs here. Copies made by earlier versions stay.
- Update the desktop and the clients: an older version goes on copying all files.

## 1.8.1 - 2026-12-24

- Videos, pictures and 3D models that did not come with their conversation are fetched later. That happened when a client got the
  conversation before it was updated to 1.8.
- A client that does not have such a file yet keeps it in the conversation. Before, going on there deleted it everywhere.

## 1.8.0 - 2026-12-24

- The chat makes pictures, videos with sound and 3D models, and changes pictures, when it is asked to in plain words: "сделай видео,
  как кот бежит по снегу", then "а теперь ночью". A picture of the conversation can become a video or a 3D model. The result appears in the
  conversation: a click opens it, "Сохранить в «Загрузки»" keeps a copy. A game stops the work, and it starts again
  after the game. It needs the media models on the desktop, the same as `gen`.
- Videos and 3D models are part of the shared history. Update the desktop before the clients: an older one refuses these files.
- `media-server` sends a frame of a video with it, for the chat. Without the new one the chat shows a video without a picture.

## 1.7.0 - 2026-12-24

- The chat has settings of its own, apart from those for code: a calmer sampling, a prompt that asks for one language and for
  checked facts, and an adapter against Chinese, Korean and English words in Russian answers: letters that do not belong
  there were in 12 of 20 answers before and in 5 of 30 now. Code is still written by the unchanged model. An older server needs three lines in its `server.json`: see README.
- The chat searches the web and reads pages before it answers questions about facts, and shows what it is doing.
- Switches in the chat: whether the model thinks before it answers and whether it may use the web. Each computer keeps its own.
- `web_search` asks Exa, and Parallel or DuckDuckGo when that one refuses: no key, and the results come with the text that
  answers the question. DuckDuckGo alone gave up after two or three searches in a row. Wikipedia opens again.
- The text cursor in the empty chat field no longer stands on top of the word "Сообщение".

## 1.6.0 - 2026-12-23

- One chat history for all computers: the server keeps every conversation with its pictures, a client has a copy that can be
  read while the server is off, and changes appear on the other computers within seconds. Conversations from before are put
  together. One that went on in two places at once becomes two, so nothing is lost.

## 1.5.0 - 2026-12-23

- Pictures in the chat: from the clipboard, as a copied file or dropped into the window, up to five in a question. They are
  saved with the conversation. Big ones are made smaller before they are sent.
- Copy, cut, paste and select all work in the chat with the Russian keyboard layout too.

## 1.4.0 - 2026-12-23

- The chat keeps its conversations on the disk, in `~/.llm-harness/chats` of the computer where they were held. "История" in
  its window opens an old one to go on with it, or deletes it. After a restart the chat goes on with the latest one.

## 1.3.0 - 2026-12-23

- A chat with the local model in LLM Manager, on Windows and the Mac: the button "Чат" in the window, on Windows also in the
  tray menu. It shows formatted text, code and tables, and keeps the conversation until the program ends. A question asked
  during a game waits and is answered after it.
- This changelog. The notes of a release are taken from it, and the tests fail for a version that is not in it.
- README: the client for Windows, where its key is, the place of the MTP file, who needs the firewall rule.
- `gen video`: LTX-2.5 makes videos with sound, up to 10 seconds, about four times faster than Wan 2.2, which stays as `--model wan`.
- `gen image`: FLUX 3 Klein draws the pictures; Z-Image-Turbo stays as `--model zimage`. Edits stay with FLUX.2 Klein.
- `gen 3d`: models no longer lean; a finished model is turned upright by its own flat surfaces or the plane it stands on.
- `gen views` draws an object from four sides; after a look at them `gen 3d` can build from all four, which shows it the back.
- The server needs new model files for this, two of them after accepting a license: see README.

## 1.2.1 - 2026-12-22

- Client for Windows: the `ask` command in PowerShell and cmd, notifications about finished tasks.
- `ask` uses the endpoint in `~/.llm-harness/config.json` when there is no `client.json`.
- Mac: the window appears where it was left at once, without a flash in the centre of the screen.

## 1.2.0 - 2026-12-22

- Windows: the first start asks whether the computer is a server or a client. For a server it asks for the model (Qwen4 35B
  or Gemma 4 12B), downloads everything, checks SHA-256 and sets it up. The download stops during games.
- Client for Windows, connected like the one on a Mac.
- `install.ps1`: one command that installs or updates LLM Manager on Windows.

## 1.1.4 - 2026-12-22

- The window is only as high as what it shows.

## 1.1.3 - 2026-12-22

- Windows: the window opens next to the tray.
- The PowerShell version of LLM Manager is removed.

## 1.1.2 - 2026-12-22

- Mac: there is only one window; a click on the icon opens it and puts it away. Command-W and Esc work with every keyboard
  layout.

## 1.1.1 - 2026-12-22

- Mac: an ordinary window that can be moved, opens where it was left and goes away into the menu bar; the icon is no longer
  hidden behind the notch.
- A Steam library is counted once when its path is written in different cases.

## 1.1.0 - 2026-12-22

- LLM Manager for the Mac: shows the state of the desktop in the menu bar, frees its GPU, says when a task is done, and
  connects a new laptop after a confirmation on the desktop.

## 1.0.0 - 2026-12-22

- LLM Manager is a native program in Rust and Slint instead of a PowerShell script.

## Before the versions

### 2026-12-22

- `gen`: pictures, picture edits, videos and 3D models on the desktop's GPU, with a skill for Claude Code.
- `qexec` tasks wait while a game runs and start over if a game interrupts them; `qexec.mjs resume`. LLM Manager lists the
  tasks of both machines.
- A harder eval suite and the results of Qwen4, Ornith 1.5 and smaller models.

### 2026-12-21

- LLM Manager loads models on request through llama-swap, unloads them when a game starts, and has one button.

### 2026-12-10

- The vision projector runs on the GPU: a screenshot answer takes about 1 s instead of 17-19 s.
- `llmctl`: the setting `corsOrigin`.

### 2026-12-07

- The first LLM Manager, a dashboard in PowerShell.

### 2026-12-05

- The local model is Qwen4-35B-A3B instead of Qwen3.8-27B; the eval suite.

### 2026-11-11

- `qexec --executor qwen` never falls back to Claude; Agent mode in Continue.

### 2026-11-05

- The first version: `qexec`, `shunt`, `ask`, hooks and skills for Claude Code, llama-server on the desktop, Tailscale.
