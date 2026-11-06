# deployed-harness

Runs InstaConvert's deployed numeric-cell reading on line crops, so `bench/train/rec_gate.py` can
score a candidate NumB recogniser as deployed, not as a bare model. The harness calls the app's
own engine crates, `numparse` and the real checks (no reimplementation). It mirrors only the
pipeline glue, which is private to `crates/pipeline`. The table below gives file:line references
for every mirrored part, against commit `911c35d` (`claude/train-2026-11-06`).

## Build and run

```sh
export PATH=/root/.cargo/bin:$PATH CARGO_TARGET_DIR=/home/user/ic-models/deployed/target
# pinned models (sha256-checked by the app's own downloader) into the harness cache
(cd /home/user/ic-deployed-wt && cargo build -p models --features fetch --bin fetch-models)
INSTACONVERT_MODELS_DIR=/home/user/ic-models/deployed/models \
  $CARGO_TARGET_DIR/debug/fetch-models ppocr-v6-small-rec ppocr-v5-ar-rec indic-crnn onnxruntime
# the harness (own cargo workspace; not a member of the app's)
cd /home/user/ic-deployed-wt/tools/deployed-harness && cargo build --release
$CARGO_TARGET_DIR/release/deployed-harness \
  --labels /home/user/ic-models/data/rec/gate/labels.jsonl \
  --numb /home/user/ic-models/out_r2/ar5_r2.onnx \
  --out /home/user/ic-models/deployed/runs/gate_r2.jsonl
```

Options: `--numb` / `--v6s` / `--indic-crnn <onnx>` (default: the pinned files in `--models-dir`,
default `/home/user/ic-models/deployed/models`). `--data-dir` (sets `INSTACONVERT_DATA_DIR`,
default `/home/user/ic-models/deployed/data`). `--script detect|label|western|indic|both`
(default `detect`). `--shape balance|totals_only|no_total` (default `balance`). `--tight-ink`.
`--kinds amount,date,serial`. `--limit`, `--offset`, `--threads`. `--chunk N`: output is written
and flushed every N crops (default 500), in label order, with a progress line on stderr.

### `--reuse <prev.jsonl>`: only re-run what depends on NumB

NumA, IndicA and IndicB do not depend on `--numb`, so `--reuse` takes their reads from a previous
run's output. A cached read is used only when the crop id matches, the bbox matches, and the
sha256 matches whenever the old line has one. NumB and the script-detection Text probe always
run, because the Text slot is the same v5-ar file. A slot the cache lacks, for example because
the old run never called it, is run fresh. Agreement, flags, value and `accepted` are then
recomputed as in a fresh run, and the output schema is the same.

Reads round-trip exactly: serde_json writes an `f32` in its shortest form, so parsing it back
gives the same value. The cache is not a full shortcut: the Text probe can itself call v6 and the
Indic readers on spans of the line (`read_v5_text` → `splice_spans`), and that cost stays.

Verification: 500 `gateB_num` crops, 2 threads. A fresh run with `ar5_r2` as NumB (64.3 s) and a
`--reuse` run from a pinned-model run (30.0 s) gave byte-identical files: 2.1× faster.

### `--text`: the Text slot on every line

With `--text`, every crop goes through the app's Text slot, with no kind filter. The path is
engine `ppocr-v5ar` → `read_one` → `read_v5_text` (`engines/ppocr/src/lib.rs:150`, `:172`). A
single cell never takes the Latin-first batch path, which needs more than 3 cells. The output
line has `id`, `sha`, `kind`, `gt`, `bbox`, `reader` and `raw`. `raw` is the logical-order string
the app keeps. The line also has `p_min` (for an Arabic line this is `kept_confidence` combined
with the span reads) and `alts`.

The engine does not expose the visual-order string. It is internal to `read_v5_text` and
`splice_spans` (`compose(false)`), and the visual form is discarded once `visual_to_logical` has
run. `--text-visual` adds `visual_v5_line`, which is v5-ar's unmasked whole-line decode before
`visual_to_logical` and before any splicing. It costs one extra model run per crop. It equals
the visual form of `raw` only when `reader` is exactly `ppocr-v5ar@…`. For the v6 reader
(Latin-only lines) and the spliced `ppocr-v5ar+ppocr-v6s` reader it is just the first-pass
reading.

The harness also writes `<out>.meta.json`, which records the models actually loaded (path,
sha256, whether each one is the pinned file), the engine id per slot, the options and the
throughput.

### How the NumB swap works

The app looks up models by manifest name (`models::present`, `crates/models/src/lib.rs:206`). That
function searches `models::dirs()` (`:143`; `INSTACONVERT_MODELS_DIR` is the app's own folder
override) and accepts a file only when its sha256 matches the pinned one. A candidate never
matches, so `Cargo.toml` `[patch]`es `models` with `models-shim/`. The shim compiles the
unchanged upstream `lib.rs` through `#[path]` and replaces only `present()`: under
`HARNESS_MODEL_OVERRIDE="ppocr-v5-ar-rec=<file>"` (the harness sets this from `--numb`), that one
name resolves to `<file>`. Every other model still goes through the pinned-sha256 check.

The `[patch]` key is an absolute `file://` URL. If the worktree moves, edit that URL.

## Output: one JSON line per crop

| field | meaning |
|---|---|
| `id`, `kind`, `gt`, `indic_label` | from labels.jsonl |
| `sha` | sha256 of the crop PNG bytes |
| `script` | `western` / `indic` / `both` (`empty_crop` when `--tight-ink` finds no ink) |
| `script_evidence` | with `--script detect`: the Text-probe raw text and `p_min`, `indic_shapes`, and the Western/Indic pair agreement (0/1) |
| `num_a`, `num_b`, `indic_a`, `indic_b` | `{reader, raw, p_min, alts}`, or `null` when that slot was not called for this crop |
| `reads_order` | the reads in the cell, in the app's order. The first one is the value |
| `missing_slots` | slots the route needed whose engine was unavailable or failed |
| `agreement` | `agree` / `disagree` / `single` / `low_conf` / `single_ok` (one read, not flagged) / `empty` |
| `shown` | `Cell::raw`, the text the app shows (= the first read) |
| `value` | the typed value from the strict parser (`null` = unparsable, so the app flags it) |
| `flags` | flags on this cell from `agreement`, `numbers`, `dates` and `serials` (`check`, `reason`, `severity`, `args`) |
| `accepted` | no flag at all: the cell would not block green |
| `error_flags` | how many of those flags have severity `error` |

**About `p_min`:** it is `Decoded::p_min` (`engines/ocr-common/src/lib.rs:462-464`). This value
already accounts for deletions: a likely dropped character (a class that peaks at a blank frame)
lowers it. The engines expose no other per-frame value, and the `Read` contract carries only
`p_min`.

## The pipeline it mirrors

| Step | App code | Harness |
|---|---|---|
| Slots for a numeric role | `crates/pipeline/src/read.rs:42-48` `slots_for` | Western = `[NumA, NumB]`, Indic = `[IndicA, IndicB]` |
| Calling an engine on a cell | `read.rs:14-39` `run` (`Hints{digits}`, one `CellJob`, a missing or failed slot gives no read) | `run_slot`, identical arguments (dpi 300) |
| Script choice | `crates/pipeline/src/assemble.rs:504-602` `detect_digits`: Text probe with `Role::Other` (`:578-584`), Western pair agreement at `p ≥ 0.9`, Indic pair agreement at `p ≥ 0` (`:588-590`), decision (`:594-601`) | same rule and thresholds, with this one cell as the whole sample (`n = 1`). Early outs for missing slots kept (`:513-519`) |
| Reads per cell and their order | `assemble.rs:229-247`: `Both` reads the Indic pair, then the Western pair | same order. Reads from script detection are reused, as the app's `ReadCache` does |
| Cell value | `assemble.rs:319` `raw = reads.first().raw` | `shown` |
| Typed value | `assemble.rs:1109` → `crates/pipeline/src/validate.rs:9` `parse_value`, `:23` `column_dmy` | copied verbatim (private in `pipeline`), applied to a one-cell column |
| NumA / NumB reading | `engines/ppocr/src/lib.rs:495-530` `read`. `read_one` `:150` with the `numeric_char` mask, or `date_char` for `Role::Date` (`:514`). Resize to h=48, max width 1600, 160-px buckets (`:80-112`) | the real engine through `model::engine(slot)` |
| IndicA / IndicB | `engines/indic-digits/src/lib.rs:49` `read_crnn`, `:137` kNN on font templates | the real engines |
| Agreement decision | `checks/agreement/src/lib.rs:75-110` (TAU = 0.90 `:19`, `needs_two` `:100`) | the real `Check::run` on a one-cell `Document` |
| Number, date and serial format flags | `checks/numbers`, `checks/dates`, `checks/serials` | the real checks, same document |

## What is NOT mirrored exactly

1. **Script is chosen per crop, not per table.** The app samples up to 12 money cells of a
   table (`script_sample`, `assemble.rs:612`) and applies one script to every column, dates and
   serials included. The harness decides with only the crop itself, using the same rule. With
   `n = 1` the margins differ: a single Indic-pair agreement makes the crop `indic`, and any doubt
   makes it `both`. Use `--script label` for a "table script known" upper bound.
2. **No page context.** There is no deskew (`assemble.rs:190`), no grid detection and no header
   or role inference. The role comes from the label `kind` (amount → `Role::Amount`, date →
   `Role::Date`, serial → `Role::Serial`). There are no column currencies (`cur = None`) and no
   multi-row column rules: `numbers` decimals-differ and sparse-column, `dates` order votes, and
   `serials` gap, duplicate and back-step need other rows, so they never fire here.
3. **Crop.** The app crops each grid cell with `layout::tight_ink` (`assemble.rs:204`). The gate
   crops are already line crops, so by default the whole PNG is the cell box. `--tight-ink` runs
   the real `tight_ink` on the PNG, but that function was written for a ruled cell: it drops
   components that touch the box border. On the gate crops it empties 7 of 200.
4. **Table shape.** `agreement` treats a lone read differently by shape. The default `balance`
   sends a lone read through the `low_conf` test, and the other shapes flag it as `single`. Every
   route normally gives at least two reads (the engines return an empty read rather than none),
   so this only matters when a slot is missing.
5. **Not run:** the text layer (`text-layer` reads skip agreement entirely), the Accurate-mode
   `second_reads` (text-layer and text-column numbers only), the harvest "method 3" third read
   (`crates/pipeline/src/harvest.rs`, which only adds suggestions and never changes a value), the
   online readers, the page-rotation retry, `pipe_*` page flags, and totals and balance
   reconciliation.
6. **IndicB templates depend on the machine's fonts.** On Linux they come from
   `/usr/share/fonts/truetype` (`engines/indic-digits/src/render.rs:35-50`). On this box only
   FreeSerif and FreeMono exist, because the Noto Arabic fonts are missing. On Windows the app
   uses the user's Windows fonts. Set `INSTACONVERT_TEMPLATE_FONTS` for a different set.
7. **NumB and Text are one file.** `V5_AR` (`engines/ppocr/src/lib.rs:117`) serves NumB, the Text
   slot and the Text shape probe. A candidate NumB therefore also changes the script probe, as it
   would in the app if the file were replaced. Under the Western route, the shown value is NumA's.
   NumB only decides agree or disagree.
8. **Threading.** Crops run in parallel with rayon over cells, the same way `read` runs a column's
   cells with `par_iter`. The session pools are the app's (`max_sessions` = cores clamped to 2..6).
   Throughput is measured after a one-crop warm-up.
