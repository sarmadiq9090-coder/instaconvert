# Handover: branch status (integrator, 2026-11-05)

Source of truth: `origin/claude/train-2026-11-06`. Everything below is relative to it.
Nothing is merged to `main` except the first scaffold; the owner merges the train PR.

## On the train (merged, reviewed)

| Branch | What | Review |
|---|---|---|
| ui-screens, ui-review2, ui-marks, ui-info, ui-export-info | All screens; Review safety; info notes | code-review, 3 rounds |
| exporters-formats, exporters-fix, exporters-info | pptx, images, searchable PDF, letters/invoices, notes in review sheets | code-review + security focus |
| checks-extra, checks-gate, checks-r3 | words/tafqit, Hijri, columns, text order, duplicates, subtotals, outliers, invoices, letters, templates; separator/date conventions | code-review, 3 rounds |
| vision-ocr, vision-models-dir, vision-roundtrip | PP-OCR + Indic readers, models manifest (models-v1 release), layout, held-out gate, searchable-PDF round trip | code-review; quick gate: 0 silent numeric errors |
| platform-shell | AppContainer worker + Job, instance pipe, signed updater (fail-closed, no key yet), MSIX + Explorer menu, streaming convert, cancel, launch key | code-review security focus, 3 rounds |

## Ready to merge after their fixes land (do NOT merge as they are)

| Branch | Blocker |
|---|---|
| claude/vision-harvest | The third read is stored in `Cell::reads`, so later re-validations raise flags from it alone. Its suggestions have no typed args (Accept fails), are attached to unrelated warnings, and stale suggestions carry over without typed args. |
| claude/vision-speed | Silent-error path: the Western-agreement shortcut skips the Indic score, so a page with Arabic-Indic digits can be read Western-only with both readers agreeing on wrong values. |
| claude/vision-speed2 | In progress; not reviewed. |

## Must fix before the private beta (owner's own file)

- platform: limit and bound page-PNG decoding in the parent (sizes from IHDR must match the page; LRU cache); renumber worker flag ids before revalidate (a forged id can wrap and make a decision hit the wrong flag); run the re-check in `spawn_blocking`.
- platform (should): watchdog 60 s/page without the 30-min cap; output cap per page; watchdog join on `try_wait` errors; keep the worker's crash code.
- platform (before the minisign key is issued): updater recovery edge cases (stale `.update/old`, recovery without the mutex, restart after rollback).
- checks: outliers regression (median 10, values 15/500/1500: 1500 must be flagged) and a column where half the amounts lost their decimal point passes silently.

## Owner items

- minisign key + `release` environment secret (updater stays fail-closed until then).
- Partner Center identity for the MSIX (test identity `FastKiwi.InstaConvert.Test` until then).

## How to check a branch

```sh
cargo xtask sync --check && cargo xtask lint && cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -q --release -p models --features fetch --bin fetch-models -- core
cargo xtask bench --quick          # must pass against bench/gate/baseline-quick.json
```
