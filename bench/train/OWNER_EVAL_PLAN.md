# Plan: `instaconvert.exe --cli owner-eval` (council ruling 2026-11-13, step 1)

This replaces the Python eval kit (bench/train/kit, private Kaggle dataset fastkiwi/instaconvert-eval-kit).
Do NOT hand that kit over. Implementation goes on a local branch `claude/owner-eval`, cut from
`claude/offline-train` @ 78b069b. Nothing is pushed: the manager pushes through the serial writer after
InstaFind 1.0.

## Parts (crate, then what it does)
1. **crates/app (CLI)**
   - `--cli owner-eval` takes no path arguments. Input is only `%LOCALAPPDATA%\InstaConvert\owner-eval\in\`,
     read non-recursively and read-only.
   - Size caps: at most 500 files, 50 MB per file, 2 GB in total. Other files are skipped and counted
     (bucketed only).
   - At start: delete any leftover `owner-eval\work\*`. Create `work\run-<random>`, set
     INSTACONVERT_DATA_DIR to it for the run and for children, and remove it on success, on error and from a
     panic hook.
   - The panic hook prints a fixed code only (`OE-PANIC`). RUST_BACKTRACE is removed from the environment of
     the process and its children.
   - Writes `owner-eval\out\owner-eval-metrics.json` atomically. Nothing else is written.
   - `--cli verify-metrics [path]` re-checks schema, size, value types, rounding, buckets and that no free
     strings are present. Exit 0 or a fixed code.
   - Creates `owner-eval\LOCK` while it runs. The screenshot scripts (`packaging`, `ui` tooling) refuse to run
     when the LOCK exists: one check in each script, plus a test.
2. **crates/worker** gets a new request kind, `owner_eval`. Bytes are parsed only in the `--worker` process
   (sandbox unchanged). For each PDF:
   - (a) The text-layer document is built by the pipeline as today. A page counts only if it passes Unicode
     sanity (pdf trust rules) and the `checks` totals and running balance reconcile (difference 0).
     Otherwise it counts as `gt_unusable`.
   - (b) The same pages are rendered and read with OCR forced (a pipeline flag
     `force_ocr: true`), using the deployed engine slots.
   - (c) Cells are matched by table position. Per cell: digit script, field type (amount, date, serial or
     text) and engine; whether the value matches; the error category (fixed list: digit substitution, digit
     dropped, digit added, separator, sign or Dr/Cr, script mix, other); and the 10×10 digit-confusion
     increments.
   - The worker returns only these counters, never strings. The parent sums them across documents.
3. **crates/model**, new metrics contract `owner-eval-metrics@1`:
   - a serde struct with `deny_unknown_fields`;
   - rates rounded to 3 decimals;
   - counts only as fixed-category error counts;
   - volume buckets: docs 5–19 / 20–49 / 50+, cells <1k / 1k–10k / >10k;
   - breakdowns by digit script, field type and engine only;
   - `too_small` below 5 documents or 1,000 cells;
   - serialised size asserted ≤ 4 KB.
4. **Tests**, all synthetic: generate text-layer statement PDFs with the existing fixtures, put them in a temp
   LOCALAPPDATA and run owner-eval end to end. Then assert that:
   - the output passes `verify-metrics`;
   - no fixture string (amount, date, name, file name) appears anywhere in the output, stdout or stderr;
   - the work dir is gone after success, error and panic;
   - `too_small` is written below the thresholds;
   - the LOCK makes the screenshot script refuse.
5. **Rule text** for instaconvert/CLAUDE.md, section "Owner-eval exception": the only path where the owner's
   real documents are read; local-only; schema-limited output; never trained on.
6. **`owner-layout-stats@1`** (step 2 (ii)), the same pattern with fixed categories:
   - number format and negative style;
   - date shape;
   - column-role sequence;
   - ruling lines;
   - font-size bucket;
   - nearest open-licence font id.

   Second milestone, after step 1 is reviewed.

## Estimate
About 2–3 agent-days for step 1:
- worker request and forced OCR plus matching: 1 day;
- CLI lifecycle, schema and verify: 0.5 day;
- tests and the LOCK: 0.5–1 day.

The branch is "ready to push" when `cargo test --workspace`, clippy, fmt, `xtask sync --check` and `lint`
pass locally. A Windows cross-check is done with `cargo check --target x86_64-pc-windows-msvc`.

## Open points for the manager
- File ownership: crates/app, worker, model and pipeline belong to other module owners (OWNERS.toml). Is this
  session allowed to edit them on the local branch, or should a sub-agent with those globs do it?
- Forced OCR on text-layer pages needs a small pipeline flag. Is that an additive contract change (model::SCHEMA
  untouched)?
