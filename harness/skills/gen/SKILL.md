---
name: gen
description: Make pictures, edit pictures, make short videos and textured 3D models (GLB) with the local models on the user's desktop GPU. Use when the user asks to generate, draw or edit an image, animate a picture, make a video clip or turn a picture into a 3D model. Waits by itself while a game runs on the desktop.
---

# gen: pictures, videos and 3D on the desktop's GPU

Script: `"$HOME/.llm-harness/repo/harness/gen/gen.mjs"` (keep the double quotes so the shell expands `$HOME`).

```bash
node "$HOME/.llm-harness/repo/harness/gen/gen.mjs" image "<prompt>" --out logo.png [--size 1280x720]
node "$HOME/.llm-harness/repo/harness/gen/gen.mjs" edit "<what to change>" photo.png [second.png] --out new.png
node "$HOME/.llm-harness/repo/harness/gen/gen.mjs" video "<prompt>" [--image first-frame.png] [--seconds 5] --out clip.mp4
node "$HOME/.llm-harness/repo/harness/gen/gen.mjs" 3d object.png --out object.glb
```

`--seed N` repeats a result; the last line of the output names the seed. Pictures are up to 2048x2048, videos up to
5 seconds at 1280x720 without sound. Without `--out` the file lands in the current directory.

- Run it in the background: a picture takes seconds, a video or a 3D model minutes, plus the time to load the model.
  It also waits if a game runs on the desktop, possibly for hours: then tell the user that the job is queued.
- Write the prompt in English, as a description of the finished picture: subject, setting, light, style, framing. Put
  text that must appear in the picture in quotes. For a video describe the movement and the camera.
- For 3D use a picture of one whole object on a plain background, at eye level and turned slightly to the side. The back is
  guessed from the picture, so expect it to be rough. No such picture: make one
  with `image` first.
- Look at the result yourself (Read opens pictures) before you show it. If it misses the request, change the prompt
  rather than the seed.
- The language model leaves the GPU meanwhile, so do not run `qexec` or `shunt` at the same time.
- Do not put a real person into a scene they were not in, and do not make sexual pictures.

Exit codes: 0 done, 1 generation failed (the message says why), 2 wrong arguments, 3 desktop unavailable or the models
are not installed there.
