# CLAUDE.md — InstaConvert

## Owner & workflow (shared rules, same in every repo)

Owner: Sarmad (`sarmadiq9090-coder`). Writes Arabic, is not technical in English, and works only
through Claude sessions, with no fixed computer.

- Reply to the owner in Arabic. Keep code, identifiers, commit messages and PR titles in English,
  and give PR bodies an Arabic summary first.
- Never push to the default branch. Work on `claude/<topic>`, open a PR, and let the owner merge.
- One integrator session owns this repo. Other agents are its sub-agents (see "Parallel agents").
- The owner has no fixed computer: never ask them to keep files, keys or tools on a PC.
- **Daily release train (D-035, D-047).** Each app ships once a week on its day at 09:00 Asia/Baghdad:
  Sat InstaFind, Sun Remember Me, Mon Lemon, Tue InstaWords, Wed InstaConvert (only when complete),
  Thu QA, Fri rest. ALL of an app's finished, green features merge together on its day (D-032/D-034);
  nothing is merged on other days. An app not ready on its day rolls to the same day next week; its
  Store update ships the same day as the release. The site (fastkiwi.app) is exempt: it publishes
  when green (D-046). A critical security fix may go early with the owner's explicit approval.
- **One GitHub writer (D-040, core/GITHUB-SAFETY.md in the brain).** Only the manager session pushes,
  opens PRs, comments, merges or dispatches workflows; other sessions work locally and report to the
  manager. Serial writes >=2 s apart, <=15 per hour, <=150 per day, <=3 new PRs per repo per day, <=2
  workflow_dispatch per repo per day, 1 rerun max. On any 403/429/abuse/CAPTCHA signal: stop all
  writes and tell the owner.
- **Closed source (D-051, 2026-11-09).** FastKiwi apps are proprietary (free to use; pricing
  undecided). Don't add "open source"/MIT wording; keep third-party notices. Code published before
  2026-11-09 stays under its MIT licence.
- **Mirror.** `.github/workflows/mirror.yml` pushes main, tags and claude/* daily to GitLab
  (`fastkiwi1/instaconvert`), no force, no prune; it skips until the owner adds the `GITLAB_DEPLOY_KEY` secret.
- Things only the owner can do: repo settings, secrets, merging, money, licence rulings.
- Don't enable features that write to third-party systems or anything security-sensitive without
  the owner's explicit approval.
- Commit only your own files (`git add <paths>`).
- Commit trailer: end each commit with the `Co-Authored-By:` line (and `Claude-Session:` link, if
  any) that your own running session supplies; never copy a model name or session URL from this
  file or from another session.

## Coding discipline (shared, same in every repo)

Adapted from the "Karpathy guidelines" CLAUDE.md (github.com/multica-ai/andrej-karpathy-skills,
MIT). Recommended by the council on 2026-11-06. The owner's live message and the rules above win.

- **Think before coding.** State your assumptions. If a request can be read two ways, or a simpler
  path exists, say so and ask the integrator or the council instead of guessing; ask the owner
  only for owner-only matters (above). Stop when confused.
- **Simplicity first.** Write the least code that solves the request. No features, abstractions,
  settings or error handling that nobody asked for. If 200 lines could be 50, rewrite it.
- **Surgical changes.** Every changed line traces to the request. Match the existing style; don't
  reformat, rename or "improve" neighbouring code. Mention unrelated problems instead of fixing
  them. Remove only what your own change made unused.
- **Goal-driven.** Turn the task into a check first (a failing test, a command, a screenshot), then
  loop until it passes. Report what you verified and how.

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
- No CSV export. No SheetJS, MuPDF, Surya or AGPL code. InstaConvert itself is proprietary (owner, 2026-11-09; `LICENSE`).
  Third-party licences unchanged: Apache/MIT/BSD code, OFL fonts, Unicode-3.0 data (`deny.toml`). Models only from ONNX/safetensors/GGUF, never pickle.
  Tesseract traineddata (Apache-2.0, not pickle, sha256-pinned, parsed only in the worker) is the one exception to ONNX/safetensors/GGUF.
- Formula guard: `write_formula` only in `exporters/xlsx/src/formulas.rs`; never `write_url`;
  no Word fields or external relationships.
- Synthetic data only in tests and screenshots; never real financial data.
- Never invent accuracy or speed claims: the UI shows targets («الهدف») or figures from
  `bench/accuracy.json`, which only the CI gate writes.
- Untrusted bytes (PDF, images, models) are parsed only in the `--worker` process.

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
