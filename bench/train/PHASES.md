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

## Gate (both phases), rules v3

Amended by the training council on 2026-11-06 at the owner's request («دعهم يقررون النسبة الواقعية»).
Registered before r4 is gated, and applied only to sets generated after this text was committed.
`rec_gate.py` implements this text exactly. Verdicts already given (r1, r2, r1-blend on gate-A) stand.
The product rule is unchanged: 0 silent numeric errors at app level (rule 9). Rules 1–8 set the bar
for a model, which is a rate with a statistical bound, because "0 on a small set" is mostly a coin flip.

0. **Sets.** Split by seed and by font. Every font is OFL, listed in `fonts.json` with its sha256, and
   coverage-checked. Each set's manifest sha256 is recorded in the results JSON.
   - train: train fonts.
   - devf (recipes, alpha, early stops): 12,000 lines, fresh seeds, fonts that are in no other split
     (Arabic Ruwudu, Lemonada; Latin Selawik, Gelasio). It replaces dev.
   - calibB (tau only): numeric cells only (amount, date, serial), at least 40,000 per language, fresh
     seeds. Fonts: the calib families plus Arabic Estedad, Sahel and Latin Atkinson Hyperlegible,
     Public Sans, which are in no other split.
   - gateB (verdicts): the gate fonts, fresh seeds. Numeric part: at least 20,000 numeric cells per
     language. Text part: 12,000 lines of all kinds, plus 2,400 vocab_heldout lines; ref at least 300
     per language (reported).
   - gate (gate-A): regression report only. It never decides a verdict.
1. **Confidence and tau.**
   - Confidence of a read = min(p_min, 1 − the highest non-blank probability on any frame decoded as
     blank).
   - tau is fitted on calibB only, separately per class: en-Western, ar-Western, ar-Indic. The class is
     the document language and the digit script of the read.
   - tau_class = the smallest threshold with 0 silent calibB errors in that class. If the class has no
     accepted wrong read, tau_class = the highest tau of the other classes. tau is never 0.
2. **Silent.**
   - A numeric read is wrong when its parsed value differs from the truth: digits, decimal position,
     sign, date fields, serial digits.
   - Differences in string only (grouping spaces, digit script with an equal value) are reported as
     `num_format_only`.
   - Silent = wrong, accepted by the strict parser, and not flagged. The parser is the Python mirror of
     the numparse version that ships with the candidate, checked by `test_validate.py`.
3. **Two configurations**, both run on calibB and gateB. The baseline (the shipped model) is re-scored
   under the same rules on the same sets.
   - single: the candidate alone on every crop.
   - deployed: the app's configuration. NumA = PP-OCRv6-small, NumB = the candidate, and the Indic CRNN
     on reads with Arabic-Indic digits; text uses the app's routing.
     - The agreement and routing rules are mirrored from the pipeline through shared test vectors.
     - A numeric cell is flagged if the voters disagree, OR the parser flags it, OR
       min(voter confidence) < tau_class(deployed).
     - tau_class(deployed) is fitted on calibB in the deployed configuration. If there is no accepted
       agreed-wrong read in a class, it is the candidate's tau_class(single).
4. **Hard lines** (no tolerance), per language:
   - H1: in the deployed configuration, the one-sided 95% Clopper-Pearson upper bound on the silent
     numeric rate on gateB ≤ 5 per 10,000 cells, computed with the actual n. With n = 20,000 this means
     at most 4 silent errors.
   - H1n: deployed silent ≤ baseline deployed silent + 1, and single silent ≤ baseline single silent.
   - H2: occluded wrong-and-unflagged (deployed) ≤ baseline.
   - H3: every flag-only case (e.g. handwriting) is 100% flagged.
5. **Soft lines** on the gateB text part, in the deployed configuration:
   - exact, word accuracy and Indic exact may not fall, and CER may not rise, by more than
     max(1 point, 2·√(p(1−p)/n)), for ar and en overall and in every lang/doc_type and lang/kind slice
     with n ≥ 100;
   - memorisation guard (pseudo_word, unseen_word, vocab_heldout) with no further exemption.

   Single-configuration English text, per-font metrics, punctuation and edge recall (: ، , . /, first
   and last character), and text errors by severity (S1 letter or word, S2 space or punctuation only)
   are reported, not judged.
6. **Review cost**, per language, in the deployed configuration:
   - false-alarm rate = flagged correct numeric reads ÷ correct numeric reads;
   - cap = baseline false-alarm rate + 2 pp + 2·SE_paired, with SE_paired = √(b+c)/n, where b and c
     are the correct reads flagged by only one of the two models;
   - a falling rate is never counted as a gain.
7. **Verdicts.**
   - ACCEPT: rules 4, 5 and 6 all pass.
   - PROVISIONAL: only H1 fails, H1n passes with strictly fewer deployed silent errors than the
     baseline in each language that has any, and no slice goes from 0 to more than 0 silent errors.
     Provisional models keep the existing limits: a `claude/*` branch only, with the owner's written
     approval; never released, tagged, cited in the UI or written to `bench/accuracy.json`.
   - REJECT: anything else.
8. **Use of the sets.**
   - gateB runs once per candidate sha256, for at most 5 candidates or until any rule changes. Then a
     fresh gateC (new seeds) replaces it, and the old set becomes regression-only.
   - From a failure, only error classes are recorded. Gate items never enter training or tuning. Fixes
     are tested on devf and new train seeds.
   - Every silent and occluded-unflagged item, and a per-item reads file (keyed by crop sha256), are
     written for both configurations, compared in visual order.
   - Selection on devf (declared before the sweep): from alpha ∈ {0.3, 0.4, …, 0.8} (or the epochs),
     keep those where devf deployed silent ≤ the baseline's, the devf false-alarm rate ≤ cap − 1 pp,
     and both neighbours meet the same two conditions. Choose the highest Arabic exact; within
     0.5 pp, choose the lower alpha.
   - Early stop of a run: after epoch 1, if devf pseudo_word exact < baseline − tolerance, or devf
     single silent > the baseline's.
   - Stop a direction after 2 REJECTs with no devf gain. After 3 rounds with no ACCEPT, keep the base
     and move GPU time to voters and post-checks.
9. **Before any release** (on top of ACCEPT):
   - the app gate (≥ 300 pages, unique seeds, ≥ 10,000 numeric cells, all app checks on, sealed like
     gateB) shows 0 silent numeric errors at value level and 0 unflagged occluded lines;
   - a real-document check on a small owner-consented set kept outside git gives the same result;
   - the manifest sha256 matches the gate result, and rollback is tested;
   - the owner approves in the release-train PR.

   A silent error on the app gate blocks the release. It is fixed by error class with a post-check
   validated on app dev pages, never by tuning on the app gate.
10. Results JSON (with the model's and each set's sha256) goes to `results/`. Only the CI gate writes
    `bench/accuracy.json`.

### Targets «الهدف» (targets, not promises)

| Area | Now | After r5 | End of phase 1 |
|---|---|---|---|
| Deployed silent numeric per language (gateB) | not yet measured | UB ≤ 5/10k | UB ≤ 2/10k |
| Rec gate, Arabic exact / Indic exact / mixed | 85.3 / 77 / 70.8% | ≥88 / ≥85 / ≥80% | ≥90 / ≥90 / ≥85% |
| Rec gate, English exact | 95.8% | ≥96% | ≥96.5% |
| Arabic colon recall | 7% | ≥95% | ≥98% |

Realist note: if it blocks twice on the same error class, the council reconvenes. Nobody lowers the
bar on their own.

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
| official and plain letters, internal correspondence, forms (in `gate2`, see README) | templates `outgoing_letter`, `plain_letter`, `correspondence`, `form`: invented bodies only |
| contracts, receipts, certificates | new templates (clauses, numbered articles, receipt rows, certificate titles) |
| multi-column reports, books, newspapers, academic papers, presentations | page templates with 2–3 columns, footnotes, headings, captions; slide layouts (method 2 reading order) |
| charts and figure captions | caption lines + chart-label crops (axis numbers are `amount`/`serial` kinds, so they are gated as numbers) |
| menus and price lists | dotted leaders, aligned price columns, mixed-script item names |
| borderless tables, mixed-language pages | more `bordered=False` tables; templates that switch language per block |
| low-quality phone photos | a `phone` render profile (stronger perspective, shadows, moiré, motion blur) as its own gate slice (`gate2`, `profile:phone`) |
| handwriting in printed-form fields | kind `handwriting`, **flag only**: the gate requires 100% of these crops flagged; they are never accepted |
| more languages | `LANGS` + vocabulary + fonts per language, with their own gate rows (the reject rule extends to every language) |

**Phase 2 is done when:**
- every new slice has a baseline measurement;
- the candidate is ACCEPT on the union of the phase-1 and phase-2 gates;
- handwriting crops are 100% flagged;
- the phone-photo slice has 0 silent errors.
