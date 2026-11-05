# Cloud → local handover: final state (2026-11-05)

The cloud agents have stopped. Everything they wrote is on origin, on the branches below. None of these branches is merged into `claude/train-2026-11-06` (train head f33302d at handover).

## Branches

| Branch | Head | Base | State |
|---|---|---|---|
| `claude/platform-worker-exe` | 9604199 | train f33302d | Done; Linux tests and clippy green. Windows clippy and the Windows tests have not run yet. |
| `claude/vision-speed` | b9a20a5 | 6f4fe6c → vision-roundtrip | Silent-error path fixed (see below). |
| `claude/vision-harvest` | 7944990 | models-dir | Review fixes a–e done. |
| `claude/vision-speed2` | 698a963 | b9a20a5 | WIP: clippy and tests were not finished. |

Suggested merge order: platform-worker-exe → vision-speed → vision-harvest (both touch `assemble.rs`, in different functions) → vision-speed2 (only after its checks pass).

## platform-worker-exe: next steps on Windows

READ FIRST: the integrator's review of c8f5cd6 found 6 must-fix items. They are in HANDOVER.md on `claude/integrator-handover` (ee61457):
- the pdf-ocr and images exporters bypass the PNG limits;
- the window station is not created with CWF_CREATE_ONLY and silently falls back to the user desktop;
- SetProcessWindowStation is called process-wide;
- an untrusted page count raises the worker's own limits;
- the OWNERS entry for `crates/worker-bin` is missing;
- and the rest, listed in that file.
Fix them before merging.


What is in it:
- c8f5cd6: a GUI-free `instaconvert-worker.exe` in `crates/worker-bin`, with a private window station and desktop for the worker.
- PNG IHDR checks, decode limits and an LRU cache.
- Flag-id renumbering before revalidate; `distrust_worker_answer` runs in `spawn_blocking`.
- Watchdog and output caps; the crash exit code is kept.
- `test-install.ps1` fix.
- f463126: `Cargo.lock`.
- 9604199: updater rollback, mutex and restart fixes.

Steps:
1. OWNERS.toml: add `"crates/worker-bin/**" = "platform"` and `"crates/worker-bin/src/linked.rs" = "*shared*"`. Until then, `cargo xtask owners` fails.
2. Run clippy twice:
   - `cargo clippy -p app -p worker-bin --all-targets -- -D warnings`
   - the same with `-p app --no-default-features --features store`
3. Build and test:
   - `cargo build -p app -p worker-bin`
   - `cargo test -p worker-bin`. `tests/sandbox.rs` must show level == AppContainer with every probe denied, and `tests/imports.rs` must find no USER32 or GDI32 imports.
   - `cargo test --release -p worker-bin --test imports`
4. If `sandbox.rs` still fails with 0xC0000142, check `worker_desktop()` in `crates/platform/src/sandbox.rs`, which returns None on failure. Win32k lockdown is not possible because `pdfium.dll` imports USER32 and GDI32.
5. `instaconvert.exe --selftest` must print `ok   instaconvert-worker.exe next to the app` and the AppContainer and probe lines.
6. MSIX: run `powershell.exe -File packaging/msix/test-install.ps1`. `Sign-Copy` now returns a single string.
7. Outside platform's own files:
   - checked arithmetic for `next_id` in `pipeline::revalidate`;
   - a UI ar/en string for the error code `timeout`;
   - `review.js:1019` must use `r.accepted.length`.

## Vision

- **vision-speed b9a20a5:** the Western shortcut now needs a shape probe that finds no Arabic-Indic or Arabic glyphs, plus Western agreement with p ≥ 0.9. Text reads containing Indic digits stay with v5-ar. The new test `crates/pipeline/tests/indic_guard.rs` fails on the old shortcut and passes now.
- **vision-harvest 7944990:**
  - the third read is no longer stored in `Cell::reads`;
  - suggestions carry typed args, and Accept works;
  - a suggestion attaches only to the same cell's `agr_disagree` flag;
  - revalidate carries over only typed template suggestions;
  - templates are never trained on cells with any open flag.
  - Gate: flagged cells unchanged (Western 19, Indic 42); Indic suggestions 3 → 8, correct ones 1 → 6; 0 silent errors.
- **vision-speed2 698a963 (WIP):**
  - The column pass reuses the detection reads.
  - Layout fix: scan specks are no longer read as text, line bands can't grow into a whole-page segment, and titles are no longer read as stamps.
  - English text batches switch to v6 first.
  - Model runs per page fell from 334.5 to 210.3.
  - Steps to finish it:
    1. Run `cargo clippy --release -p layout -p pipeline -p engine-ppocr -p ocr-common --all-targets -- -D warnings`.
    2. Run `cargo test --release` on the same crates plus `-p pdf`, then `cargo xtask lint`.
    3. Split the layout fix into its own commit.
    4. Re-run the quick gate with `--baseline bench/gate/baseline-quick.json`.

Quick gate on synthetic held-out pages (identical for b9a20a5, 7944990 and 698a963):

| Group | Accuracy | Flag rate | Silent |
|---|---|---|---|
| Western digits | 99.73% | 2.56% | 0 |
| Arabic-Indic digits | 96.98% | 9.34% | 0 |
| Arabic text | 99.17% | 12.1% | 1 text |
| English text | 100% | 2.1% | 0 |
| Mixed ar+en | 50% | 60.7% | 2 text |

Still open:
- 3 high-confidence Arabic dot-confusion text errors;
- the weak mixed ar+en group;
- letter, memo and invoice pages in the gate corpus;
- `check_templates::hints`.

## Checks (from the integrator's review, not fixed yet)

- Outliers regression: with median 10 and values 15/500/1500, 1500 must be flagged.
- The "column half wrong" case currently passes silently.

Add both as synthetic regression tests.

## Still in the cloud

Only the manager session and the weekly Friday train reminder, kept there with the owner's approval. Kaggle training and GitHub CI never ran on Claude's cloud.
