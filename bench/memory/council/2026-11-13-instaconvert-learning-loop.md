# Council: InstaConvert "self-improving loop" (2026-11-13)

## ملخص بالعربي (6 أسطر)
1. نوافق على «ذاكرة الأشكال على الجهاز» (الجزء 1) و«التعلّم المجاني من الجداول المتّسقة» (الجزء 2) بشروط، ونبدأ بهما معاً كقارئ ثالث يقترح فقط ولا يغيّر أي قيمة ولا يزيل أي تنبيه.
2. الشرط الأهم: الذاكرة لا تدخل في القارئين الأساسيين ولا في تصويت الأغلبية (D-053) في المرحلة الأولى، لذلك لا يمكنها أن تُحدث خطأً صامتاً في الأرقام.
3. نتعلّم فقط من جداول «الرصيد الجاري» المتّسقة صفاً صفاً بفرق صفر وبلا أي تنبيه مفتوح، أو من قيمة كتبها المستخدم بيده؛ جداول «المجموع فقط» لا تُعلّم (الأخطاء المتعاكسة تختفي في المجموع).
4. الخصوصية: تُحفظ صور صغيرة لأرقام مفردة فقط، بلا ترتيب ولا ربط بمستند أو صف أو وقت، داخل مجلد البرنامج، مختومة بمفتاح DPAPI، مع زر «انسَ ما تعلّمته»، ولا تُصدَّر ولا تُرسل أبداً.
5. نرفض الآن التدريب على الجهاز (الجزء 3): نموذج مختلف على كل جهاز لا يمرّ ببوابة المجلس ولا بتواقيع sha256 للنماذج؛ ونوافق على الجزء 4 بشروط لأنه مبني أصلاً (D-054) وينتظر الخادم وموافقتك.
6. البناء الأول: محاكاة (يومان) ثم المرحلة 1 بحوالي 13-14 يوم عمل وكيل، بالتوازي مع عمل تقييم المالك دون لمس نفس الملفات؛ تحتاج موافقتك على تشغيلها افتراضياً مع «تعلّم التخطيطات».

## Scope and what was read

Read only, from `claude/train-2026-11-18` (c3c1cd3, the current source of truth per HANDOVER.md),
exported to a scratch copy; nothing in `/home/user/instaconvert` was edited.

- `engines/indic-digits/src/{lib,glyphs,harvest,render}.rs` (IndicA CRNN, IndicB cc+kNN, per-page templates)
- `crates/pipeline/src/{harvest,validate,assemble}.rs` (method 3 "page teaches itself", suggestion carry-over, Options)
- `crates/worker/src/lib.rs` (stdin/stdout protocol, caps), `crates/platform/src/{sandbox,data,keys,improve}.rs`
- `checks/templates/src/learned.rs` + `crates/server/src/routes/layouts.rs` (learned layouts, on by default, Forget)
- `checks/{agreement,balance}`, `crates/model/src/{summary,doc,registry}.rs`
- `xtask` bench, `bench/gate/baseline-quick.json`, `bench/train/**`, `packaging/improve-worker`
- `OWNERS.toml`, HANDOVER.md, docs/handover/local-progress.md, docs/privacy-improve-draft.md, brain D-016/D-053/D-054

### Facts that shape every verdict

1. **The proposal is half-built already.** `pipeline::harvest` (method 3) builds per-page glyph templates
   from cells both readers agreed on and gives a *third read* that (a) only attaches a typed suggestion to an
   open `agr_disagree` flag and (b) in High accuracy may *add* `pipe_third_read` flags; it never changes a
   value, never enters `Cell::reads`, never removes a flag. Part 1 is, in effect, "make page templates
   persist across documents on this PC". Part 4 is built too: `platform::improve` (D-054) already keeps
   opt-in single-character confusion pairs ("8 read as 3") and the receiver draft has a k-threshold of 5.
2. **The worker opens no files** (`worker/src/lib.rs` header; AppContainer without capabilities). It cannot
   read or write a memory file; everything must flow through stdin (parent → worker) and stdout (hostile).
3. **In the MSIX build a compromised worker can read and write the package data folder** (accepted known
   limit, local-progress.md). Anything stored there can be planted by an exploited worker.
4. **IndicB's feature is a picture.** `glyphs::feats` = a 20×20 area-averaged bitmap of the glyph plus 4
   geometry numbers (D = 404). "Features, not image" is not true in a privacy sense: it is a thumbnail.
5. **Gate status**: quick gate `indic_digits` flag rate 11.5 % (balance column 25 %, 7 wrong-but-flagged),
   0 silent errors; local-progress: with default Windows fonts the gate fails only on Indic flag rate
   (template fonts differ from the document font). That is exactly the domain shift a per-PC memory fixes.
6. Owner rulings in force: learned layouts on by default, on the PC only, with Forget (2026-11-10);
   owner's files never used for training, local or shipped (2026-11-06); a model enters only through the
   council's gate (D-016 rules v3); D-053 "a majority read that also reconciles wins" in High accuracy.

---

## Seat 1: ML engineer

| Part | Verdict |
|---|---|
| 1 Per-PC exemplar memory | **Approve with conditions** (phase 1 = third-read role only; phase 2 = inside IndicB only after evidence) |
| 2 Free labels from reconciliation | **Approve with conditions** (running-balance tables only, plus user-typed edits) |
| 3 On-device last-layer fine-tune | **Reject** for the product; synthetic-only spike on Kaggle allowed |
| 4 Central loop from confusion counts | **Approve with conditions** (train split only, capped reweighting) |

**Risks**

- *Loss of reader independence (the big one).* Zero silent errors rests on two *independent* readers
  agreeing. Memory labels come from cells where A and B agreed. Putting them into IndicB pulls B toward A's
  past decisions, so A and B start sharing errors. Shared errors are exactly the silent ones. Hence phase 1
  keeps memory out of `Slot::IndicB` and out of the D-053 majority entirely.
- *Self-training confirmation bias / echo.* A memory suggestion the user accepts must not become a new
  exemplar (memory teaches itself its own mistake). Only user-*typed* values and reconciled agreed cells teach.
- *Reconciled-but-wrong tables.* Totals-only tables: two opposite misreads (+100 / −100) cancel in a sum;
  `checks/agreement` already says so. They must never teach. Running balance: a misread amount breaks row i
  unless the balance is misread by the same δ, which then breaks row i+1 unless that balance is too, and so
  on to the closing balance. An unbroken chain of equal-δ misreads, each also agreed by two readers, is
  negligible for OCR. It is not negligible for a *crafted* document (see Seat 2: poisoning).
- *Segmentation misalignment.* `Templates::add_crop` stores only when component count equals label length,
  but a split glyph plus a merged pair can keep the count and shift labels. Arabic-Indic ٠ (a dot) is
  close to ٫/٬ and to speckle (`pts.len() < 6`, `0.12 * band`) and is the class most exposed.
- *kNN never abstains.* `classify` always returns a class. A memory vote on an out-of-distribution glyph
  (stamp, handwriting, another font) is noise. It needs a distance-based reject.
- *Part 3*: a few hundred local labels, a held-back local set of tens of cells, CTC gradients on CPU. That
  cannot show D-016's bound (≤ 5 silent per 10,000 cells, ≥ 10,000 cells for a release) on any single PC,
  so every PC would run an ungated model. Catastrophic forgetting on fonts the user has not seen yet. The
  non-parametric memory gives most of the font-adaptation gain, can be reversed at once and inspected.
- *Part 4*: early opt-in users are few and font-homogeneous; over-producing their confusions can overfit the
  generator to two or three banks' fonts; feeding counts into the gate split would bias the gate itself.

**Conditions (ML)**

- M1. Phase 1: memory is a third-read source only, with its own tag `pc-memory@v1`. It may attach a
  suggestion to an open `agr_disagree` flag when it sides with reader B against the value in effect (the
  same 2-of-3 rule and `MIN_SHARE = 0.8` as `harvest`), and in High accuracy it may *add* a flag when
  unanimous (`AUDIT_SHARE = 1.0`). It never changes a value, never enters `Cell::reads`, never removes a
  flag, never counts as a D-053 voter.
- M2. Memory is used where page templates are missing (fewer than `MIN_CELLS = 8` teachers on a page:
  short statements, poor scans) and merged with page templates where both exist, with `can_read` computed on
  the union.
- M3. Distance reject: a glyph votes from memory only when its nearest memory exemplar is within τ_d,
  calibrated on the calib split (never on the gate split), recorded next to `AUDIT_SHARE`.
- M4. Label-consistency guard at learning time: a glyph whose label is contradicted *unanimously* by the
  font templates (5/5 neighbours of another class) is not stored, unless the label was typed by the user.
- M5. Phase 2 (memory inside IndicB, the only step that lowers the flag rate) is a separate council item and
  needs: phase-1 data from at least 4 weeks of owner use; the sequential gate below with memory in B; and a
  new metric, the **shared-error rate** (cells where A and B are both wrong and equal), which must not rise
  against memory-off, per language and per role.
- M6. Part 3: no on-device training. A synthetic-only experiment on Kaggle may measure last-layer adaptation
  on held-out fonts; any resulting model goes through the normal council gate like r1–r5.
- M7. Part 4: confusion counts reweight only the **train** split, capped at 3× per pair, decayed over
  time; the gate split and `bench/gate/baseline*.json` are never derived from them.

## Seat 2: Privacy / security

| Part | Verdict |
|---|---|
| 1 | **Approve with conditions** |
| 2 | **Approve with conditions** |
| 3 | **Reject** (also a supply-chain change: per-PC unsigned model files) |
| 4 | **Approve with conditions** (already D-054; owner approval needed to set `ENDPOINT`) |

**Risks**

- *Thumbnails are personal data.* A 20×20 glyph is a picture from the user's document. One glyph with its
  label reveals one digit, which is harmless. Glyphs kept *in order*, or tied to a cell, row, document or
  time, spell out amounts. Handwritten ledgers make them handwriting samples. The font fingerprint weakly
  reveals which banks the user deals with.
- *Poisoning by a crafted document.* An attacker sends a statement whose glyphs look like "3" to a human,
  both readers read "8", and the arithmetic is made to reconcile. Memory learns "this 3-shape is 8". In the
  phase-1 role the harm is bounded: wrong suggestions on flagged cells (a careless user may accept them; that
  is not silent, but it is harm) and extra flags. In phase 2 it would be a persistent silent-error primer.
- *Poisoning by a compromised worker (MSIX).* It can write the data folder: plant or edit exemplars, or
  inflate the store until parsing is slow. This is the same gap `improve.rs` notes ("sign what is kept here
  with a DPAPI-held key").
- *Exfiltration paths.* Layout export/import exists (`learned.rs` `MAX_FILE_BYTES`). If exemplars rode along,
  a user sharing "my layout" would share glyph pictures, and import would be an injection path.
- *Parent-side pixel work.* The rule is "untrusted bytes are parsed only in the worker". The parent already
  decodes worker PNGs under limits (beta blockers). Running connected components on a bounded, already
  decoded crop is pixel arithmetic, not parsing. That is acceptable, and better than trusting worker-supplied
  features, which would let a compromised worker choose the features.

**Conditions (privacy/security)**

- P1. **What is stored**: per glyph only, `(class, quantized 408-byte feature (404 values))`. No cell, row, table, page,
  document, file name, account, amount, date or timestamp per exemplar. Within a class, exemplars are kept
  in **canonical order** (sorted by their bytes), so learning documents in any order gives a byte-identical
  file. A test proves it.
- P2. **Dedupe** of a document learned twice: a ring of at most 256 entries of
  `HMAC(install_key, source sha256)[..8]`, kept only to refuse a second learning. No other document identity.
- P3. **Quotas and quorum**: one document contributes at most 4 exemplars per class and 32 in all. A new
  exemplar enters `pending`. It becomes `active` only when a later, *different* document gives a
  near-duplicate (within τ_q) with the same label. Pending is capped at 128 per class, active at 256 per
  class, about 14 classes × 2 scripts, under 3 MB in all.
- P4. **Conflict quarantine**: a new exemplar within τ_q of an active one with a *different* label removes
  both and increments `conflicts`. Past 8 conflicts the memory stops learning and using itself until Forget
  (a sign of poisoning or bad segmentation). The UI says so in one line.
- P5. **Integrity**: the file is MACed (HMAC-SHA256) with a key protected by DPAPI (user scope), held by the
  parent, with its own entropy string, never sent to the worker. Build it as one helper shared with
  `improve` (its open follow-up). A bad MAC, unknown field, oversize file (> 4 MiB) or wrong `feat` version
  means the file is deleted and memory starts empty (fail closed, no error dialog). Add a `Probe` item and a
  test in `crates/app/tests/sandbox.rs`: the sandboxed worker must not be able to `CryptUnprotectData` the key
  blob. If Windows lets it, the MAC is defence in depth only. Safety still rests on M1, which needs no secret.
- P6. **Never leaves the PC**: not in layout export/import, not in `improve` payloads, not in crash reports
  or diagnostics, not under `Documents\InstaConvert` (often OneDrive-synced). Only in the data folder
  (`%LOCALAPPDATA%\InstaConvert\glyphs\`, MSIX LocalCache).
- P7. **Who learns what**: learning happens only in the parent, only from the user's reviewed document
  (same precondition as `learned::learn`: no open flag), only behind the "learn on this PC" switch. Forget
  removes layouts *and* glyphs in one action and also clears the dedupe ring.
- P8. **Disclosure**: the privacy draft must change before release. It says layouts never store an amount.
  It must now also say "small pictures of single digits, never a whole number, never in order". Default-on
  together with learned layouts needs the **owner's explicit approval** (a new data category).
- P9. **Owner-eval hygiene**: evaluation runs on the owner's real files run with memory **off** or with a
  fresh memory per run, using a prequential order (learn only from earlier documents, score later ones).
  Otherwise the eval measures memorization of the eval set. The owner's files never feed any shipped or
  central artifact (2026-11-06 ruling).
- P10. Part 4: no change to D-054's design. The receiver goes live only with the owner's approval of
  `ENDPOINT` and the DPAPI signing. The Kaggle side reads only the `*_public` k-thresholded views.

## Seat 3: Windows platform

| Part | Verdict |
|---|---|
| 1 | **Approve with conditions** |
| 2 | **Approve** (pure logic on `Document`; no platform surface) |
| 3 | **Reject** |
| 4 | **Approve with conditions** (as built; owner deploys the receiver) |

**Risks and facts**

- *Read path*: the worker cannot open the file, so the parent must load it, verify it and send it in the
  stdin `Request` (2–3 MB JSON line; `MAX_INPUT` is 512 MiB, so no cap problem). Old/new compatibility:
  a new optional field with `#[serde(default)]`.
- *OnceLock + rayon hang*: `Templates::build` once hung every fresh worker when it waited for pool work inside
  a `OnceLock`. Memory templates must be built before any rayon work and passed in `pipeline::Options`, never
  lazily from a global.
- *Write path*: single-instance mutex means one writer process; still use an in-process lock like
  `improve::LOCK`. Antivirus and indexers cause sharing violations on rename.
- *Part 3 on Windows*: the app is not resident, so idle training needs a background or StartupTask
  process, battery and EcoQoS handling, and training on untrusted pixels inside the worker. The worker cannot
  write, so the parent writes a model file that the next worker loads. That model has no entry in the
  sha256-pinned manifest (`packaging/models.json`, `crates/models`), so the fail-closed model loader would
  need a new, weaker trust path. Standard ORT has no training API; onnxruntime-training is a new native
  dependency (size, pins, notices).
- *Profiles*: DPAPI keys do not survive a Windows reinstall or profile move, so the file stops verifying.
  That is fine: the memory is a re-learnable cache and is dropped. One Windows account shared by several
  clerks shares one memory, which is acceptable and should be documented.
- *Uninstall*: MSIX removes LocalCache. The portable or unpackaged build leaves `%LOCALAPPDATA%\InstaConvert`.
  Forget clears it, and the uninstall doc must name the folder.

**Conditions (platform)**

- W1. One file `glyphs\memory.json` (not many small files), written as temp + `MoveFileExW(REPLACE_EXISTING |
  WRITE_THROUGH)` (`std::fs::rename` + `sync_all`), with 3 retries on sharing violations. On failure, skip
  the learning and log; never crash, never block the UI (spawn_blocking, like the re-check).
- W2. Read with `data::read_capped` (4 MiB), parse strictly, check every vector again. The parent keeps the
  decoded memory in RAM and re-reads only after its own writes.
- W3. Features are computed **in the parent** from the page PNG it already decodes under the checked decoder
  and budget (beta-blocker code), using the pure `components`/`feats` code. Never from features the worker
  reports.
- W4. Worker side: build memory `Templates` once per conversion before the pipeline starts (no `OnceLock`).
  Validate sizes (≤ 7,200 exemplars, exact 408-byte rows). Memory budget about 12 MB f32, inside the job cap.
- W5. Setting: reuse `learn_layouts` ("learn on this PC") if the owner approves P8, else a separate
  `learn_glyphs` (default off). While off, nothing in `glyphs\` is read, written or sent to the worker.

---

## Chair synthesis

### Decision

Build **parts 1 + 2 as one feature, "PC memory as a third reader"** (phase 1). It is the persistent form
of the owner-approved method 3, and by construction it cannot create a silent numeric error. Part 4 needs
no new product code: finish D-054's open items and add the generator reweighting on Kaggle. Part 3 is
rejected for the product. Phase 2 (memory inside IndicB) is a later council item, decided on evidence.

### What to build first (in order)

0. **Spike: simulation, no product code** (2 agent-days, qa + vision). In `bench/memory/` (new), generate
   *document streams*: 30–40 statements per "bank", each stream using one held-out gate font, with running
   balances. Replay them through the existing pipeline with a memory built in-process between documents.
   Measure: suggestions on disagreements (coverage, wrong suggestions), audit flags, and the *would-be*
   flag rate and shared-error rate if memory were inside IndicB. Go/no-go for phase 1 is a measurable gain
   (coverage up by 20 percentage points or more on pages under `MIN_CELLS`) and 0 wrong suggestions.
1. **`crates/glyphmem` (new, pure, vision)**: format, quantization, the trust rule (part 2), quotas, quorum,
   conflict quarantine, eviction, canonical order, conversion to `engine_indic_digits::Templates`. Plus a
   `FEAT_VERSION` const next to `glyphs::feats` (`engines/indic-digits`, one line).
2. **Platform store** (`crates/platform/src/glyphmem.rs`, new): capped read, MAC with the shared
   DPAPI-held key helper (`keys.rs`, the same helper `improve` needs), atomic write, forget, dedupe ring.
   **Server route** `crates/server/src/routes/glyphmem.rs` (new; `build.rs` registers it, no list edit):
   `GET /glyphs` (counts per class, state, conflicts; no pictures), `DELETE /glyphs`, and learning hooked to
   the existing `POST /docs/{id}/learn-layout` path. Forget in `layouts.rs` also clears glyphs (one line).
3. **Sequential memory gate** (qa + vision; see Tests) and the poisoning suite, before integration.
4. **Integration** (vision, one branch, after the D-053/owner-eval branch lands): `Request.memory`
   (`crates/worker`, platform), `pipeline::Options.memory`, `harvest` uses memory templates under M1/M2/M3,
   `validate::carry_suggestion` accepts the `pc-memory@v1` tag with the same re-check rules.
5. **UI** (ui): suggestion provenance "learned on this PC" (ar/en strings), Settings text, Forget copy,
   the "memory paused (conflicts)" line. **Docs** (integrator): `docs/API.md`, privacy draft (P8), README.

### Placement against the repo's rules

| Piece | Path | Owner (OWNERS.toml) | Self-registration |
|---|---|---|---|
| Format, trust rule, quorum, `Templates` conversion | `crates/glyphmem/**` (new) | needs one line `"crates/glyphmem/**" = "vision"` (integrator) | none: memory is data fed through `Options`, not an `Engine`/`Check`, so no `linkme` slot and no `cargo xtask sync` entry |
| Feature version const | `engines/indic-digits/src/glyphs.rs` | vision | n/a |
| Store, MAC key, atomic write | `crates/platform/src/glyphmem.rs` + `mod` line in `lib.rs`; helper in `keys.rs` | platform | n/a |
| HTTP routes | `crates/server/src/routes/glyphmem.rs` | platform | `server::ROUTES` + `build.rs` (automatic) |
| Worker protocol field | `crates/worker/src/lib.rs` `Request` | platform | additive `#[serde(default)]` |
| Pipeline use | `crates/pipeline/src/{assemble.rs (Options), harvest.rs, validate.rs}` | vision | n/a |
| Sequential gate driver | `crates/glyphmem/examples/memory_gate.rs` (dev-dep on `pipeline`) | vision | does not touch `ocr_gate.rs` |
| Stream generator, poisoning corpora, baseline | `bench/memory/**` (new) | qa | n/a |
| `cargo xtask bench --memory` | `xtask/src/main.rs` (one match arm) | integrator | n/a |
| UI | `ui/features/settings/**`, review strings | ui | feature.json unchanged |

The canonical document `instaconvert/doc@1` does **not** change: suggestions already carry
`suggested_by` in `Flag::args`. `tests/schema-v1.keys` stays as it is.

### Data format and versioning

`<data>\glyphs\memory.json`, at most 4 MiB, `deny_unknown_fields`:

```json
{
  "schema": "instaconvert/glyphmem@1",
  "feat": "cc-s20-geo4@1",
  "gen": 17,
  "scripts": {
    "arabic-indic": { "classes": { "0": { "active": "<b64 n×408>", "pending": "<b64 m×408>", "pending_docs": "<b64 m×u8>" } } },
    "western":      { "classes": { } }
  },
  "conflicts": 0,
  "seen": "<b64 ≤256×8 bytes, dedupe ring>",
  "mac": "<hex HMAC-SHA256 over the canonical serialization of every field above>"
}
```

- Row = 400 bytes of shape (`round(v·255)`) + 4 × i16 geometry (fixed point 1/256), 408 bytes per exemplar (404 values).
  Quantization must leave font-template `classify` results unchanged
  on ≥ 99.9 % of calib glyphs (test).
- `gen` is a write counter, not a time. Eviction when a class is full: drop one of the closest pair, which
  keeps diversity and needs no timestamps.
- **Versioning**: `schema` changes only additively. Any change to `components()`/`feats()` (S, D, geometry
  scale, thresholds) bumps `feat`. A mismatch discards the file: it is a re-learnable cache, so there is **no
  migration**. The frozen data root is unchanged; `glyphs\` is a new subfolder (additive).

### Trust rule (part 2), exact

A table teaches only when **all** hold:

1. The document has no open flag (the `learned::learn` precondition), and learning is switched on.
2. `table.shape == Shape::Balance`, `table_diff == Some(0)`, every data row's balance was checked (no
   `bal_direction`, no row skipped for an unreadable amount), and the opening and closing balances are present.
3. Totals-only and no-total tables never teach. Text-layer reads never teach (corrupted layers exist: 54
   silent errors in fast mode).

Within such a table a cell teaches when its two OCR reads are equal, the strict format holds, it has no fix,
and it never had an error flag. A cell with `FixBy::User` (typed) also teaches. A cell with `FixBy::Accepted`
whose suggestion came from `pc-memory@v1` never teaches; other accepted suggestions (balance repairs, page
templates) teach. Then P3 (quota and quorum), P4 (conflicts), M4 (label consistency) and the `add_crop`
one-to-one rule apply.

### Tests and the gate

Unit tests (`crates/glyphmem`, `crates/platform`):
- serde round trip; unknown field, oversize, bad MAC, wrong `feat` → empty memory and file deleted;
  key-set file `tests/glyphmem-v1.keys` (like `schema-v1.keys`).
- **order independence**: two documents learned in either order give byte-identical files (P1).
- no identifiers: the serialized file has no keys or strings other than the schema's.
- trust rule: totals-only → nothing; one unchecked balance row → nothing; any open flag → nothing; a
  memory-accepted fix → nothing; a typed edit in a reconciled table → taught; a text-layer cell → nothing.
- quota, quorum (a single document never activates anything), conflict quarantine, eviction bound, and
  pausing after 8 conflicts.
- quantization parity (≥ 99.9 %).
- harvest: memory suggestions leave `Cell::reads`, values and the flag count unchanged. This mirrors
  `the_third_read_can_suggest_but_stays_out_of_the_cell`, plus "no vote when it could not side with A" and
  the distance reject.
- worker: an old `Request` without `memory` parses, and an oversized memory is refused.
- Windows: atomic replace under a held file handle (retry), DPAPI unavailable → memory off, sandbox probe
  (P5) in `crates/app/tests/sandbox.rs`.

Gates:
- **No regression**: `cargo xtask bench --quick` with memory empty must give **byte-identical** documents
  to the current run (not just metrics within tolerance), so phase 1 is provably inert when it has nothing
  learned. The baseline does not change.
- **New `cargo xtask bench --memory`** (sequential, prequential): streams from `bench/memory`, memory
  carried across documents, an oracle user (types the truth on flags, accepts only correct suggestions) and a
  careless user (accepts every suggestion). It fails on any of these:
  - any silent numeric error at any position of any stream;
  - any wrong memory suggestion with the oracle user (target 0);
  - a flag rate above memory-off;
  - a lower `accepted_correct` than memory-off;
  - for the careless user, wrong values above memory-off's harvest-only figure.
  It reports suggestion coverage and the shared-error rate (for phase 2).
- **Poisoning suite** (in the same gate):
  - (a) crafted reconciled-but-wrong statements (glyph drawn as 3, both readers and the arithmetic say 8),
    10 documents: 0 silent errors, wrong suggestions bounded by the quota, quarantine engaged;
  - (b) compensating errors in totals-only tables: 0 exemplars;
  - (c) one document repeated 50 times: dedupe, nothing activated;
  - (d) a tampered file: dropped;
  - (e) a flood to the cap: bounded size and time;
  - (f) Forget: the next conversion equals a fresh install, byte for byte.
- CI: run `--memory` in the Linux job next to the quick gate (platform adds the step).

### Effort (agent-days)

| Item | Owner | Days |
|---|---|---|
| 0 Spike / simulation | qa 1.5, vision 0.5 | 2 |
| 1 `crates/glyphmem` + tests | vision | 2.5 |
| 2 Store, DPAPI MAC helper (shared with improve), routes, Forget | platform | 2 |
| 3 Sequential gate + poisoning suite + CI step | qa 2, platform 0.25, integrator 0.25 (xtask, OWNERS) | 2.5 |
| 4 Worker field + pipeline/harvest/validate integration | vision 1.5, platform 0.5 | 2 |
| 5 UI strings/settings; docs and privacy text | ui 0.5, integrator 0.5 | 1 |
| Reviews (code-review, security focus, 2 rounds) | integrator | 1.5 |
| **Phase 1 total** | | **≈ 13.5** (≈ 5–6 calendar days with 3–4 agents) |
| Part 4: generator reweighting on Kaggle (train split, ≤ 3×) | qa | 1.5 (blocked on the receiver going live) |
| Part 3: synthetic-only Kaggle spike (optional) | qa | 2 (not scheduled) |

### Running it beside the owner-eval work without collisions

The owner-eval / D-053 work (High-accuracy ensemble, Tesseract `Slot::NumC`, real-document checks on the
owner's PC) is most likely to touch `crates/pipeline/src/{assemble,harvest}.rs`, `crates/model` (Slot),
`engines/tesseract`, the worker-bin and `bench/gate/*`. So:

- **Steps 0–3 add only new files** (`bench/memory/**`, `crates/glyphmem/**`,
  `crates/platform/src/glyphmem.rs`, `crates/server/src/routes/glyphmem.rs`). They touch existing files
  with one-line edits only, in different owners' areas: `OWNERS.toml`, `platform/src/lib.rs` mod line,
  `keys.rs` helper, `glyphs.rs` const, the `xtask` arm. Branches: `claude/vision-glyphmem`,
  `claude/platform-glyphmem`, `claude/qa-memory-gate`, each in its own worktree with its own
  `CARGO_TARGET_DIR`, merged by the integrator into the next train branch.
- **Step 4 waits** until the D-053/owner-eval branch is merged into the train. Then one vision agent rebases
  and does all pipeline edits in one branch (`claude/vision-glyphmem-wire`), so `harvest.rs` and
  `assemble.rs` have one writer at a time.
- The integrator first lands the OWNERS line, so `cargo xtask owners` passes for the vision branch.
- Owner-eval runs keep memory off (P9). Neither effort changes `bench/gate/baseline-quick.json`.
- At most 2 concurrent git network operations; the integrator serializes pushes (repo rule).

### Owner decisions needed

1. Memory default: on together with "learned layouts" (P8, recommended once the privacy text is updated),
   or a separate switch off by default.
2. Confirm that per-PC glyph memory from the user's own reviewed documents falls under "learn from the
   user's corrections, on-device only" (2026-11-04), not under "never used for training" (2026-11-06).
3. Part 4: when to deploy `packaging/improve-worker` and set `ENDPOINT` (writes to a third-party system).
