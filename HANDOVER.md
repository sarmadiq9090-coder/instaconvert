# Handover: branch status (integrator, 2026-11-10)

Source of truth: `claude/train-2026-11-18` (this train). Earlier trains are in its history.
Nothing is merged to `main` except the first scaffold; the owner merges the train PR.

## On the train (merged, reviewed)

| Branch | What | Review |
|---|---|---|
| ui-screens, ui-review2, ui-marks, ui-info, ui-export-info | All screens; Review safety; info notes | code-review, 3 rounds |
| exporters-formats, exporters-fix, exporters-info | pptx, images, searchable PDF, letters/invoices, notes in review sheets | code-review + security focus |
| checks-extra, checks-gate, checks-r3 | words/tafqit, Hijri, columns, text order, duplicates, subtotals, outliers, invoices, letters, templates; separator/date conventions | code-review, 3 rounds |
| vision-ocr, vision-models-dir, vision-roundtrip | PP-OCR + Indic readers, models manifest (models-v1 release), layout, held-out gate, searchable-PDF round trip | code-review; quick gate: 0 silent numeric errors |
| platform-shell | AppContainer worker + Job, instance pipe, signed updater (fail-closed, no key yet), MSIX + Explorer menu, streaming convert, cancel, launch key | code-review security focus, 3 rounds |
| checks-beta-blockers | Lost decimal points get the point back as a suggestion where plain; grouped amounts never treated as lost cents | code-review, fixed (2026-11-10) |
| platform-beta-blockers, platform-improve-stats | Page decode budget and locks, output cap per page, 60 s/page watchdog, re-check on the blocking pool, updater journal recovery; learned layouts on by default; opt-in improve statistics (D-054, endpoint empty) | code-review security focus, fixed (2026-11-10) |
| vision-beta-blockers | Text-layer pages: lines and cells with ink but no layer text are read or flagged, never dropped | code-review, fixed; full gate clean text layer 162 -> 0 silent numeric (2026-11-10) |
| vision-tesseract-engine | Tesseract 5 reader (D-053, first slice): built and tested, not registered; tessdata_best pinned | code-review, fixed (2026-11-10) |
| ui-hide-online, ui-improve-optin | Online reading UI hidden in v1 (`ONLINE_UI`); "Help improve" card, Settings row, "What we send" dialog | code-review, fixed (2026-11-10) |
| integrator-layout-1366, ui-review-1366 | The shell fills the window; Review shrinks down to 1024x600 | code-review, fixed (2026-11-10) |

## Must fix before the private beta (owner's own file)

Every item listed on 2026-11-05 is done:

- platform, page PNGs in the parent: IHDR must match the page and the decoder runs under limits
  (daaa98b); output cap per page image from its own header (0038ca0); one 384 MiB LRU budget for
  decoded pages across open documents (f2d7be2); decode lock per page (e83103e).
- platform: flag ids renumbered before the parent's re-validation (daaa98b); re-check after
  decisions, edits and pasted answers on the blocking pool (daaa98b, b1b28c6).
- platform (should): watchdog 60 s for every page with no lower cap (daaa98b, 9726906); output
  cap per page (0038ca0); watchdog always joined; the crash code is kept (daaa98b).
- updater (before the minisign key): durable journal, stale `.update/old`, recovery takes the
  mutex, restart after rollback (d3efc59); an unreadable journal puts missing files back first
  (d4efedd).
- checks: outliers regression (median 10, 15/500/1500) and a half lost-decimal column
  (1ec9b71, 3ce9bbb); lost-point suggestions and grouped amounts (ef74bb1, f33f2e0).
- vision, text-layer pages: lines and cells with ink but no layer text are read or flagged
  (7c42a81, 4780a8c, 4b087d5, e65d034, df1ad7e). Full gate corpus, clean layer: 162 -> 0 silent
  numeric errors in fast and accurate.

Still open (follow-ups, see docs/handover/local-progress.md):

- Corrupted text layer in fast mode: 54 silent numeric errors in table money cells with no
  reconciliation target (accurate mode: 0). Fix: fast mode re-reads those money cells.
- `platform::improve`: before `ENDPOINT` is set at the release, sign the kept counts with a
  DPAPI-held key (module header), and deploy the receiver (`packaging/improve-worker`, owner).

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
