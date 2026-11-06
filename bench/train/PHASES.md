# Training phases (owner decision 2026-11-04)

Arabic and English are **equal** priorities. Every model is judged on a held-out gate, and is
rejected if it regresses on **either** language on **any** metric, or adds **any** silent error.

## Hard lines (both phases)

- Training data: synthetic (this folder) or clearly licensed. Never user files. Never outputs of
  ChatGPT, Gemini or Claude used as documents or labels. Vocabulary in `synth/content.py` is
  hand-listed common terms and formulaic phrases, combined at random by a seeded RNG.
- Fonts: OFL-1.1 only (`fonts.json` records source, licence and sha256 of each file).
- Models: ONNX in, ONNX out (no pickle, no Paddle checkpoints). Weights and datasets are never
  committed: they live outside git (`/home/user/ic-models/` here; a Kaggle dataset on a GPU box).
- The gate split is by **seed and by font**. Gate fonts never appear in training data or in
  calibration. Calib fonts are used only to choose the confidence threshold.

## How the pieces fit (no rewrite between phases)

```
synth/content.py        vocabulary, amounts, dates, references (ar + en)
synth/templates/*.py    ONE FILE PER DOC TYPE: DOC_TYPE, PHASE, LANGS, build(rng, lang) -> block tree
synth/render.py         line rendering + degradations (scan, photo, stamps, signatures, low dpi)
synth/validate.py       strict parsers (port of crates/numparse) -> accept | flag
synth/order.py          visual/logical reading order for RTL lines
fonts.py / fonts.json   font manifest and the train / calib / gate split by font
make_rec_data.py        block tree -> line crops + labels.jsonl (split by seed and font)
rec_gate.py             calib -> tau, gate metrics per slice, ACCEPT / REJECT vs a baseline
finetune_rec.py         method 1 (recogniser fine-tune, CPU)
layout/                 method 2 (page generator with reading order + table structure, recipe)
```

Templates are discovered automatically: a new doc type is a new file in `synth/templates/` with
`PHASE = 2`. The gate slices itself by every label field (`lang`, `doc_type`, `kind`, `style`,
`indic`, `occluded`), so a new template or kind gets its own gate rows with no code change.
`make_rec_data.py --phase 2` includes phase-1 and phase-2 templates. The phase-1 gate set is
kept frozen, so phase-2 models are also checked against phase 1.

## Gate (both phases)

Amended by the training council (training, accuracy and product leads) on 2026-11-06, at the
owner's request. `rec_gate.py` implements this text exactly.

1. Run the model on **calib**. Confidence of a line = min(p_min, 1 − the highest non-blank
   probability on any frame decoded as blank). p_min alone cannot see a confident **deletion**
   (a dropped comma or zero emits nothing); the second term can. tau = the smallest threshold
   with 0 silent errors on calib numeric cells (amount, date, serial). Silent = wrong, accepted by
   the strict parser, and confidence >= tau. tau is fitted on calib only and never on the gate. The
   baseline is always re-scored with the same confidence rule (`--conf`; the gate refuses a
   baseline scored with another rule).
2. Run on **gate** with that tau. Comparisons happen in visual order, which is the recogniser's
   native output (see `synth/order.py`).
3. Metrics, reported for Arabic and English side by side, overall, per `doc_type` and per `kind`:
   - exact (line/cell exact match), CER, word accuracy;
   - Arabic-Indic exact (lines that contain ٠-٩);
   - numeric silent errors and numeric flag rate;
   - occluded slice (stamp or signature over text): wrong and not flagged;
   - `vocab_heldout` slice: real words that appear in no training list, plus random-letter
     pseudo-words, so text gains cannot come from a memorised vocabulary (`make_rec_data.py`
     asserts the lists are disjoint).
4. Verdicts: **ACCEPT**, **PROVISIONAL** or **REJECT**.
   - **Hard lines** (no tolerance): H1 0 gate numeric silent errors. H2 occluded wrong-and-unflagged
     <= baseline, per language. H3 every flag-only case (e.g. `handwriting`) is 100% flagged.
   - **Soft lines**: exact, word accuracy and Indic exact may not fall, and CER may not rise, by more
     than max(1 point, 2·√(p(1−p)/n)) (p = baseline value, n = slice size), for `ar` and `en`
     overall and in every `lang/doc_type` and `lang/kind` slice. Slices with n < 100 are judged only
     inside their language total. Smaller drops are listed in the results JSON
     (`drops_within_tolerance`).
   - **Memorisation guard**: `kind:pseudo_word`, `kind:unseen_word` and `vocab_heldout` get no
     exemption beyond that tolerance. A pull toward known vocabulary is the mechanism behind
     confident substitutions.
   - **Review cost**: numeric flag rate per language may not exceed the baseline by more than the
     same tolerance. A falling flag rate is never counted as a gain.
   - **ACCEPT**: all hard and soft lines pass.
   - **PROVISIONAL**: only H1 fails, the candidate has strictly fewer silent errors than the
     baseline in each language that has any, and no slice goes from 0 to > 0 silent errors. A
     provisional model may be tried on a `claude/*` branch with the owner's written approval. It is
     never released or tagged, never cited in the UI, never written to `bench/accuracy.json`, and does
     not complete a phase. Its remaining silent errors are run end-to-end through the app's checks
     and the outcome is recorded. It is replaced by the next ACCEPT or a safer PROVISIONAL.
   - **REJECT**: anything else.
   - **Gate use**: recipes are tuned on a **dev** split (calib fonts, fresh seeds) that mirrors every
     gate slice. The gate is run once per candidate, identified by its sha256.
   - **Before any release** (on top of ACCEPT): a real-document check on a small owner-consented set
     kept outside git (0 silent numeric errors, every occluded line flagged), the manifest sha256
     matches the gate result, rollback to the previous sha256 is tested, and the owner approves in
     the release-train PR.
5. Results JSON (with the model's sha256) goes to `results/`. Only the CI gate writes
   `bench/accuracy.json`.

## Phase 1 (now): statements/tables, official letters, memos, invoices; Arabic + English

| Template | Content |
|---|---|
| statement | header block; account, period and customer fields; table (serial, date, details, debit, credit, balance) or (serial, date, details, amount); totals |
| letter | letterhead (state / ministry / directorate); «العدد / التاريخ»; «م/» subject; «إلى/ … المحترم»; long paragraph lines; list; closing; signature block; «نسخة منه إلى»; English: Ref/Date/To/Subject/Dear …/Yours sincerely |
| memo | title; من/إلى/الموضوع/التاريخ; From/To/CC/Date/Subject; body; optional small table; signature |
| invoice | seller block; invoice number, date and tax ID; item table (item, qty, unit price, amount); subtotal, VAT and total |

**Coverage:**
- Amounts: 1,234.56 | 1.234,56 (flagged as ambiguous) | 1234.56 | ١٬٢٣٤٫٥٦ | ١,٢٣٤.٥٦ | negatives with
  -, (), trailing - and Cr/Dr | currency codes and symbols.
- Dates: dd/mm/yyyy, mm/dd/yyyy (ambiguous ones flagged), ISO, 2-digit years, dash and dot forms,
  English month names, Levantine/Iraqi and Gulf/Egyptian Arabic month names, and Hijri with or
  without «هـ».
- Arabic: hamza forms, ة/ه, ى/ي, لا/لله, tatweel and sparse tashkeel on the image (not in the
  label), and mixed Arabic/Latin runs.
- Accounting vocabulary: Gulf and Iraqi terms.

**Fonts:** 31 Arabic families (Naskh, Kufi, Ruq'a, sans, display) and 31 Latin families (serif,
sans, mono, condensed). Gate fonts: Scheherazade New, Markazi Text, IBM Plex Sans Arabic,
Almarai, Noto Kufi Arabic; Tinos, Libre Baskerville, Carlito, IBM Plex Sans Condensed, Source Code Pro.

**Degradations:**
- 8–28 pt at 150–300 dpi;
- scanner noise, blur, JPEG, low-dpi resampling;
- skew, perspective and curl;
- table rules, neighbour-line intrusion;
- stamps and signatures over text, marked occluded.

**Phase 1 is done when:**
1. The method-1 recogniser candidate is **ACCEPT** on the phase-1 gate against the shipped model,
   with 0 gate silent errors, and the vision worker has wired it through the model manifest (sha256).
2. Method 2 has its generator, recipe and baseline evaluation (`layout/`, `results/layout_baseline.json`).
   - The generator covers letters, memos, invoices and statements: reading order, paragraphs,
     alignment, the header block, bilingual side-by-side letterheads, and bordered or borderless
     tables.
   - Gate metrics, per language and per doc_type: share of pages whose reading order is exactly
     right, Kendall tau, and table row/column exactness (bordered and borderless).
   - Measured ceiling: true block boxes plus block-level XY-cut give 100% exact order for both
     languages. The best rules without blocks reach 76% (ar) and 92% (en).
   - So the model to train is a block detector (PP-DocLayout-S on `coco_layout.json`, GPU notebook).
     It ships only if its predicted blocks, ordered the same way, reach at least the best baseline
     in every `lang/doc_type` slice and beat it overall in both languages.
3. Results are in `results/`, and model sizes, sha256 and CPU/GPU time are reported.

## Phase 2 (after phase 1 passes): everything else

Each item is added as templates + data + gate slices. Nothing in the pipeline is rewritten.

| Area | What gets added |
|---|---|
| contracts, forms, receipts, certificates | new templates (clauses, numbered articles, form fields with boxes, receipt rows, certificate titles) |
| multi-column reports, books, newspapers, academic papers, presentations | page templates with 2–3 columns, footnotes, headings, captions; slide layouts (method 2 reading order) |
| charts and figure captions | caption lines + chart-label crops (axis numbers are `amount`/`serial` kinds, so they are gated as numbers) |
| menus and price lists | dotted leaders, aligned price columns, mixed-script item names |
| borderless tables, mixed-language pages | more `bordered=False` tables; templates that switch language per block |
| low-quality phone photos | a `phone` render profile (stronger perspective, shadows, moiré, motion blur) as its own gate slice |
| handwriting in printed-form fields | kind `handwriting`, **flag only**: the gate requires 100% of these crops flagged; they are never accepted |
| more languages | `LANGS` + vocabulary + fonts per language, with their own gate rows (the reject rule extends to every language) |

**Phase 2 is done when:**
- every new slice has a baseline measurement;
- the candidate is ACCEPT on the union of the phase-1 and phase-2 gates;
- handwriting crops are 100% flagged;
- the phone-photo slice has 0 silent errors.
