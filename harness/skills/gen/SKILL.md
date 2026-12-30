---
name: gen
description: Make pictures, edit pictures, make short videos with sound, textured 3D models (GLB), songs, music and sound effects with the local models on the user's desktop GPU. Use when the user asks to generate, draw or edit an image, animate a picture, make a video clip, turn a picture into a 3D model, or make a song, background music or a sound effect. Waits by itself while a game runs on the desktop.
---

# gen: pictures, videos, 3D, music and sounds on the desktop's GPU

Script: `"$HOME/.llm-harness/repo/harness/gen/gen.mjs"` (keep the double quotes so the shell expands `$HOME`).

```bash
node "$HOME/.llm-harness/repo/harness/gen/gen.mjs" image "<prompt>" --out logo.png [--size 1280x720]
node "$HOME/.llm-harness/repo/harness/gen/gen.mjs" edit "<what to change>" photo.png [second.png] --out new.png
node "$HOME/.llm-harness/repo/harness/gen/gen.mjs" video "<prompt>" [--image first-frame.png] [--seconds 5] --out clip.mp4
node "$HOME/.llm-harness/repo/harness/gen/gen.mjs" 3d object.png --out object.glb
node "$HOME/.llm-harness/repo/harness/gen/gen.mjs" views object.png --object "coffee mug" --front "printed logo" --out mug.png
node "$HOME/.llm-harness/repo/harness/gen/gen.mjs" 3d mug-front.png mug-left.png mug-back.png mug-right.png --out mug.glb
node "$HOME/.llm-harness/repo/harness/gen/gen.mjs" music "<style>" [--lyrics words.txt] [--seconds 180] --out song.mp3
node "$HOME/.llm-harness/repo/harness/gen/gen.mjs" sound "<what is heard>" [--seconds 5] --out door.mp3
```

`--seed N` repeats a result; the last line of the output names the seed. Pictures are up to 2048x2048, videos up to
10 seconds at 1280x704 with sound. Without `--out` the file lands in the current directory.

- Run it in the background: a picture takes seconds, a video or a 3D model minutes, plus the time to load the model.
  It also waits if a game runs on the desktop, possibly for hours: then tell the user that the job is queued.
- Write the prompt in English, as a description of the finished picture: subject, setting, light, style, framing. Put
  text that must appear in the picture in quotes. For a video describe the movement, the camera and
  the sound: what is heard, and spoken words in quotes with the voice. A picture is drawn best from a full description of
  the scene, so expand a short request yourself.
- For 3D use a picture of one whole object on a plain background, at eye level and turned slightly to the side. No such
  picture: make one with `image` first. The model is turned upright by itself; the back is guessed, so expect it to be rough.
- When the back matters, run `views` and look at all four pictures: the left view must face the left edge and the right view
  the right edge, the back must not repeat the front (a second face, a second handle), and all must show the same object.
  Only then build from the four. If one is wrong, try another `--seed` or a clearer `--front`, or stay with one picture.
- Music: describe the style in English (genre, mood, tempo in BPM, key, instruments, how the parts differ, the voice and the
  language of the lyrics). The lyrics go into a UTF-8 text file, in the language of the song, every part after a line like
  `[Verse]`, `[Chorus]`, `[Bridge]` or `[Outro]`; without the file there is no voice. Both together have at most 4000
  characters. `--seconds` (up to 600) is a limit: a song ends by itself when its words end. Do not imitate a real singer.
- Sounds: say in English what sounds, its material, near or far, the room, and how the sound begins and ends; 1 to 120
  seconds, 1 to 3 for a blow or a click. `sound` is not for music or speech.
- You cannot hear the result, so say that you have not checked how it sounds.
- `--model wan` keeps closer to the first frame of a video but is slower and silent; `--model zimage` is the other picture model.
- Look at the result yourself (Read opens pictures) before you show it. If it misses the request, change the prompt
  rather than the seed.
- The language model leaves the GPU meanwhile, so do not run `qexec` or `shunt` at the same time.
- When the user wants to publish a video, tell them that the licence of LTX-2.5 asks to mark it as made by AI.
- When the user publishes a program that makes music this way, the licence of ACE Music asks for a visible link to https://acemusic.ai.
  Songs themselves need no mark.
- Do not put a real person into a scene they were not in, and do not make sexual pictures.

Exit codes: 0 done, 1 generation failed (the message says why), 2 wrong arguments, 3 desktop unavailable or the models
are not installed there.
