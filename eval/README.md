# eval: compare local models on the same tasks

A dependency-free benchmark (Node 20+, Python 3 for the sandbox) that runs identical tasks against any
llama.cpp (`/v1/chat/completions`) or Ollama (`/api/chat`) backend and scores them with programmatic checks.
No model judges another model.

```powershell
node eval/run.mjs --validate        # prove every hidden test is correct (reference solutions pass, empty ones fail)
node eval/run.mjs --list            # list tasks

# llama.cpp server, also behind llama-swap (Qwen4)
node eval/run.mjs --label qwen4 --kind llamacpp --base-url http://127.0.0.1:8080 --model qwen4-35b-a3b --key-file C:\llm\secrets\api-key.txt
# Ollama (any other model)
node eval/run.mjs --label other --kind ollama --base-url http://127.0.0.1:11434 --model <name:tag> --num-ctx 65536 --unload

node eval/report.mjs qwen4 other --md eval/results/compare.md
```

Options: `--suites code,reasoning,...`, `--only id1,id2`, `--samples N` (code, reasoning and hard only), `--resume`
(continue an interrupted run; `--samples 2 --resume` adds the second sample), `--no-think`.

## Suites

| suite | what it measures | grading |
|---|---|---|
| code | 8 spec-heavy Python tasks (parsers, cache with TTL, cron, topo sort, a debug task) | hidden unit tests, partial credit per test |
| reasoning | 6 predict-the-output traces + 6 math/logic puzzles | exact match against real python / brute force |
| instruct | 8 format and constraint prompts (JSON only, word limits, forbidden letters, tables) | regex / parsing |
| russian | 4 tasks in Russian (word problem, translation, extraction, logic) | answer + Cyrillic ratio / key ideas |
| tools | 7 single-turn tool-call checks + a 4-step search/read/calculate loop | argument-level checks |
| agentic | 3 mini repos: fix bugs, implement from tests, rename across files; tools: list/read/write/grep/run_tests | visible + hidden tests pass |
| longctx | 3 facts (one with a superseded distractor) hidden in ~8k / 32k / 64k tokens of filler | exact codes |
| hard | 6 harder Python tasks (regex engine, spreadsheet, cron, dependency resolver, Lisp, sequence tree); only with `--suites hard` | hidden tests, mostly against a brute-force oracle |
| vision | read an invoice, count shapes, read a bar chart, read a terminal error | exact fields |

Thinking mode is on for both backends (the models' default). Sampling is fixed (temperature 0.6, top_p 0.95,
top_k 20, seed = sample index + 1). Results are written to `eval/results/<label>.jsonl` (git-ignored).

## Results, December 2026 (RTX 5090)

| model | default suites | `hard`, 3 samples | tok/s |
|---|---:|---:|---:|
| Qwen4-35B-A3B | 96% | 52% | 222 |
| Ornith 1.5 35B-A3B Q4_K_M | 94% | 15% | 290 |

Ornith writes more tokens per second but thinks 2.4 times longer, so the default suites took it 9.4 minutes against
5.4. On the hard suite both usually hit the server's thinking limit (24576 tokens).

Smaller models on the five suites that all of them ran (code, instruct, russian, tools, agentic; one sample):

| model | score | tok/s | VRAM at 81920 context |
|---|---:|---:|---:|
| Qwen4-35B-A3B | 99% | 222 | |
| Gemma 4 12B | 97% | 137 | 9.1 GB |
| Qwen3.5-9B `--no-think` | 92% | 309 | 9.4 GB |
| Ornith 1.5 9B | 90% | 213 | 7.6 GB |
| Qwen3.5-9B | 89% | 309 | 9.4 GB |
| Qwen3.5-4B | 84% | 415 | 5.8 GB |

## Caveats

- The code tasks execute model-written Python on this machine (`python -I`, temp dir, 30 s timeout, no network
  isolation). Run them only against models you trust with a throwaway account's rights.
- A run compares *model + quantization + runtime*, not weights alone: llama.cpp and Ollama differ in kernels,
  context handling and offload. Speeds are only comparable on the same hardware.
- Qwen4-35B-A3B scores 96% on average, close to the ceiling. To compare it with another
  strong model, add `--suites hard --samples 3`.
- A game pauses the model: do not start a game during a run.
- One sample per task is noisy: a 5-point gap between two models is within noise. Use `--samples 3` for
  decisions that matter.
- `make-images.ps1` regenerates `assets/*.png` (needs Windows System.Drawing); the PNGs are committed.
