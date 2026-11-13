# CLAUDE.md — InstaConvert

## Owner & workflow (shared rules, same in every repo)

Owner: Sarmad (`sarmadiq9090-coder`). Writes Arabic, is not technical in English, and works only
through Claude sessions, with no fixed computer.

- Reply to the owner in Arabic. Keep code, identifiers, commit messages and PR titles in English,
  and give PR bodies an Arabic summary first.
- Never push to the default branch. Work on `claude/<topic>`, open a PR, and let the owner merge.
- One integrator session owns this repo. Other agents are its sub-agents (see "Parallel agents").
- The owner has no fixed computer: never ask them to keep files, keys or tools on a PC.
- Weekly release train (Friday 09:00 Baghdad). This app is released only when complete (owner,
  2026-11-04); until then nothing bumps the version on main. `release.yml` publishes a GitHub
  pre-release automatically when the workspace version in `Cargo.toml` changes on main, so bump it
  only on release day, in the train PR.
- Things only the owner can do: repo settings, secrets, merging, money, licence rulings.
- Don't enable features that write to third-party systems or anything security-sensitive without
  the owner's explicit approval.
- Commit only your own files (`git add <paths>`). Commit trailer:
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## What this is

InstaConvert: an offline Windows app that converts PDFs and images (bank statements, ledgers,
scanned tables, phone photos; Arabic, English, mixed) into Excel, Word, PowerPoint, JPG/PNG page
images, text and searchable PDF (never CSV) with **zero silent errors on numbers**: every uncertain value is flagged, totals and running balances are reconciled,
and the original is always shown next to any fix.

## Frozen names (never rename; they are compatibility contracts)

All in `crates/model/src/registry.rs` (`model::ids`) and `model::SCHEMA`:
repo `sarmadiq9090-coder/instaconvert`; `instaconvert.exe` (`--worker`, `--cli`, `--serve`,
`--selftest`); `instaconvert-worker.exe` (GUI-free sandboxed worker); `instaconvert-shell.dll`; data `%LOCALAPPDATA%\InstaConvert\` (override
`INSTACONVERT_DATA_DIR`); mutex `Local\FastKiwi.InstaConvert.SingleInstance`; pipe
`\\.\pipe\FastKiwi.InstaConvert.<SID>`; schema `instaconvert/doc@1`; MSIX test identity
`FastKiwi.InstaConvert.Test`; AppContainer `FastKiwi.InstaConvert.Worker`; Explorer menu CLSID
`{44161E1D-BD2A-4125-92BC-4C063ADC9DDB}`; StartupTask `InstaConvertStartup`. The marketing name lives ONLY in `model::APP_NAME` (the UI reads it
from `/api/app/info`).

## Layout

```
crates/   model (contract + traits + registries)  numparse  ooxml  layout  pdf  pipeline
          worker (sandboxed process)  platform  server (axum)  app (instaconvert.exe)
checks/   one crate per check (numbers dates serials totals balance agreement completeness …)
exporters/ one crate per format (xlsx docx pptx images txt pdf-ocr)
engines/  one crate per reader (text layer is in pipeline; OCR readers here)
ui/       index.html main.js core/ (shared)  features/<name>/{feature.json,<name>.js,.css,strings.js}
bench/    synthetic corpus generator, calibration and held-out gate, accuracy.json
xtask/    cargo xtask sync | owners | lint
```

Data flow: file → `worker` (child process: pdfium/image decode → `pipeline`) → canonical JSON +
page PNGs → `server` keeps it in memory → UI Review → `model::apply_decision` → exporters.

## Contracts

- Canonical document `instaconvert/doc@1` (`crates/model/src/doc.rs`). Additive changes only
  (new optional fields with `#[serde(default)]`); `tests/schema-v1.keys` must keep passing.
  Money is integer minor units as strings; never floats in the model.
- Only `model::apply_decision` writes `Cell::fix`, and it always keeps `original`.
- Checks are pure: `fn run(&Document) -> Vec<Flag>`; they never change values.
- Green («متّسق») needs a reconciliation target, difference 0 and no open flags
  (`model::recompute_summary`). Never use the words "verified"/«موثّق» (lint enforces).

## Self-registration (no central lists)

- A check/exporter/engine registers with `#[linkme::distributed_slice(model::CHECKS|EXPORTERS|ENGINES)]`.
- New crate under `checks/`, `exporters/` or `engines/` → run `cargo xtask sync` (regenerates the
  dependency block in `crates/app/Cargo.toml` and `crates/app/src/linked.rs`). CI runs `--check`.
- Server routes: a new file in `crates/server/src/routes/` registers in `server::ROUTES`;
  `build.rs` adds the `mod` line.
- UI features: a new folder `ui/features/<name>/` with `feature.json` is discovered by the server
  build and loaded by `main.js`. Strings go in the feature's `strings.js` with `ar` and `en`
  (keys are global: prefix them). Reason texts for flags live next to their check in Rust.

## Rules

- Strings: every user-visible string in ar and en (`cargo xtask lint` checks parity).
- No CSV export. No SheetJS, MuPDF, Surya or AGPL code. Licences: Apache/MIT/BSD code, OFL fonts,
  Unicode-3.0 data (`deny.toml`). Models only from ONNX/safetensors/GGUF, never pickle.
- Formula guard: `write_formula` only in `exporters/xlsx/src/formulas.rs`; never `write_url`;
  no Word fields or external relationships.
- Synthetic data only in tests and screenshots; never real financial data.
- Never invent accuracy or speed claims: the UI shows targets («الهدف») or figures from
  `bench/accuracy.json`, which only the CI gate writes.
- Untrusted bytes (PDF, images, models) are parsed only in the `--worker` process.

## Owner-eval exception

- `instaconvert.exe --cli owner-eval` is the ONLY path where the owner's real documents are read.
  Everything else (tests, bench, training, screenshots) stays synthetic-only.
- Local-only: it reads `%LOCALAPPDATA%\InstaConvert\owner-eval\in\` (non-recursive, read-only) on the
  owner's PC. No network, no upload, no telemetry; nothing from it is committed, logged or sent.
- Bytes are parsed only in the `--worker` process (sandbox unchanged); the worker returns fixed-category
  counters (`model::owner_eval::OwnerEvalCounters`), never strings, values or identifiers.
- The one output is `owner-eval\out\owner-eval-metrics.json`, schema `owner-eval-metrics@1`
  (`model::owner_eval`): ≤ 4 KB, 3-decimal rates, buckets, fixed keys only, `too_small` below 5 docs or
  1,000 cells. `--cli verify-metrics` must pass before anyone reads it.
- Scratch goes to `owner-eval\work\run-*` and is deleted on success, error and panic (`OE-PANIC` only).
- `owner-eval\LOCK` blocks every screenshot/UI-capture script while present.
- The owner's documents and anything derived from them are never trained on and never leave the PC.

## Build, test, check

```sh
cargo test --workspace
cargo xtask sync --check && cargo xtask lint && cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p app -- --serve 8791          # prints http://127.0.0.1:8791/?k=<key> token=<token>; open that URL
INSTACONVERT_DATA_DIR=<tmp> …             # keep tests away from real user data
```

PDF tests need pdfium next to the test binary or in `PDFIUM_DIR` (CI fetches the sha256-pinned
build listed in `packaging/pins.toml`). Cross-check Windows code from Linux with
`cargo check --target x86_64-pc-windows-msvc`.

## Parallel agents

- Each agent works in its own git worktree on `claude/<module>-<topic>` with its own
  `CARGO_TARGET_DIR`, and edits only its owner's globs (`OWNERS.toml`; `cargo xtask owners`).
- Contract changes go through the integrator. The integrator merges module branches into
  `claude/train-<date>` and opens one PR, Arabic summary first. Nobody pushes to main.
- At most 2 concurrent git network operations through the session proxy; the integrator
  serialises pushes.
