# Handover: branch status (integrator, 2026-11-05, final)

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

## Not on the train yet (state and exact next step)

| Branch (origin) | State | Next step |
|---|---|---|
| claude/vision-harvest 7944990 | fixes pushed by the vision worker, NOT re-reviewed | Re-review against the earlier blockers: the third read must not enter `Cell::reads`; suggestions must carry typed args (`suggestion_minor`/`scale`); suggestions only on the flags that triggered the third read; no stale carry-over in `revalidate`; templates only from cells with no open flag. Then run the quick gate. |
| claude/vision-speed b9a20a5 | fixes pushed, NOT re-reviewed | Re-review: the Western-agreement shortcut must not skip the Indic score when Indic glyphs may be present (silent-error path). Quick gate. |
| claude/vision-speed2 698a963 | WIP | Not reviewed. |
| claude/platform-worker-exe 9604199 | WIP, Windows CI pending | Review findings below; merge only on green Windows CI (`crates/app/tests/sandbox.rs`, msix job). |
| claude/qa-data, claude/qa-training | Based on an old train; their CI is red only for that reason | Rebase on the train before review. |

## Must fix before the private beta (owner's own file)

- platform: limit and bound page-PNG decoding in the parent (sizes from IHDR must match the page; LRU cache); renumber worker flag ids before revalidate (a forged id can wrap and make a decision hit the wrong flag); run the re-check in `spawn_blocking`.
- platform (should): watchdog 60 s/page without the 30-min cap; output cap per page; watchdog join on `try_wait` errors; keep the worker's crash code.
- platform (before the minisign key is issued): updater recovery edge cases (stale `.update/old`, recovery without the mutex, restart after rollback).
- checks: outliers regression (median 10, values 15/500/1500: 1500 must be flagged) and a column where half the amounts lost their decimal point passes silently.

## Open review findings: claude/platform-worker-exe (c8f5cd6)

Confirmed good: the worker exe is spawned only by full path and fails closed if it's missing; flag ids are renumbered (no wrong-flag decisions); the test-install.ps1 fix is correct.
Must fix before merge:
1. Exporters bypass the new PNG limits: `page_png()` hands the raw worker PNG to pdf-ocr (krilla `from_png`) and images (`jpeg_from_png`), which decode it in the parent unbounded. Route them through the checked decoder.
2. Private window station: `CreateWindowStationW` without `CWF_CREATE_ONLY` and with a predictable name opens a pre-created station (attacker DACL); any failure silently falls back to the user's desktop (cached as None). Create-only plus a random name, fail closed, and close `ws` on errors.
3. `SetProcessWindowStation` is process-wide: it races the GUI thread and WebView2 child processes. Use `STARTUPINFO.lpDesktop` with a pre-created station instead of switching the parent.
4. The untrusted `Progress::Start{pages}` raises the worker's own limits (8 h, 2 GiB). Derive the limits from the parent's own page count (pdfium/image header in the parent is not allowed, so take it from the input size, or cap by the request).
5. The output cap of 64 MiB + 4 MiB/page refuses large real scans (about 6 MB/page PNG). Use about 12 MiB/page.
6. OWNERS.toml: add `"crates/worker-bin/**" = "platform"` and mark `crates/worker-bin/src/linked.rs` as `*shared*` (otherwise `xtask owners` fails).
Should fix: the crop bbox uses unchecked u32 additions (`x + w + pad`); a mid-frame crash skips `worker_died`; the 3-page decode cache thrashes exports (decode once per page per export); duplicate SID-to-string code.

## Open findings in merged code (follow-ups)

- checks/outliers: regression (median 10, values 15/500/1500: 1500 must be flagged); a column with half its amounts missing the decimal point passes silently. Add both as synthetic regression tests.
- platform (before the minisign key is issued): updater recovery edge cases (stale `.update/old`, recovery while an old process exits, restart after a rollback in the new exe).

## CI status (origin/claude/train-2026-11-06 f33302d)

- Run 42091799970 (780bd1e): linux, screenshots and the held-out ACCURACY GATE are green (0 silent numeric errors against `bench/gate/baseline-quick.json`). windows fails `crates/app/tests/sandbox.rs`: the AppContainer worker exits 0xC0000142 (DLL init; fixed by claude/platform-worker-exe). msix fails in test-install.ps1 (fixed on the same branch). static failed on the shell-ext deny config path (fixed in f33302d).
- The last fully green Windows build before the sandbox: c64ec74 / 33d15ca.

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
