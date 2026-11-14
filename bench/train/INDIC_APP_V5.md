# INDIC_APP_V5: app-level adoption test for the Arabic-Indic number reader (pre-registered 2026-11-14)

Council `core/council/2026-11-14-indic-separators.md`, decision D-063. Written before any set-A crop existed; no model
has read set A.

## Why the measure changes (said openly)
V4's results prompted this change. On the sealed indic_devf_v4, v4 passed the year rule (2/1,411 lost digits, CP95
0.45%) and every family, but failed the reader-level separator bar badly (1,143/4,106 = 27.8% swapped). The swaps sit
in two fonts that draw `٬` and `٫` as a small comma vs a small period (Alyamama, Firjar; IoU 0.48-0.61); v1 and v3
are no better there. A crop-level reader bar of <= 0.5% swaps is not reachable from glyph shape alone in such fonts.
The product rule is "zero silent errors", so V5 judges what the APP does with a reading: whether a wrong value is
accepted silently, flagged, or accepted right. Earlier verdicts (V2, V3, V4) are not changed by this file.

## Candidates (named in advance)
1. **v1** (control): `indic_crnn_v1.onnx`, sha256 f5120093edca3baa3cd81a7cbed1a0acdd45282eae0c3185704aac0c4518e4a7.
2. **v4-all**: `indic_crnn_v4.onnx`, sha256 ab6c29c79d966d0f38fb8cbfb3be5feaed8c89e9414c1455583cb636d7b76e7d, as IndicA
   on every cell.
3. **v4-dates**: v4 on Date cells only, v1 on everything else. The harness reads every crop independently and swaps
   indic-crnn per process, so this candidate is the per-kind merge of the v1 run (amount and serial cells) and the
   v4-all run (date cells), done in the scorer (approved by the manager).

**Decision order (one shot):** v4-all if it passes every bar; else v4-dates if it passes every bar; else v1 stays. Set A
is never used for tuning, selection or any later recipe decision.

## App version
A fixed instaconvert commit that includes the new flag-only `sep_hard_pair` guard (branch
`claude/indic-sep-hard-pair`, being built). **The commit is to be pinned before scoring; nothing is scored before it
is pinned.** The flag reason is `sep_hard_pair`. The harness runs the app's `agreement`, `numbers`, `dates`, `serials`
and `separators` checks plus the guard's check, wired at pin time (`--checks`, and the crate linked in
deployed-harness if the guard is its own crate). The wiring is fixed before scoring and changes neither the set nor the
bars. Harness (bench/train/deployed-harness, built in a worktree of the pinned commit): `--script indic`,
`--indic-crnn <candidate>`, default `--shape balance`, no `--tight-ink`, label `cur` = the column currency (this
commit adds it: `Column.cur` and `parse_value`).

## kNN templates (IndicB)
Pinned with `INSTACONVERT_TEMPLATE_FONTS` (an OS path list of font files; engines/indic-digits/src/render.rs on main
20fa271 keeps those with a `٣` glyph) to 8 fonts.json train files copied to `ic-data/fonts/knn_v5/`:
NotoSansArabic-400 (146b2193…), NotoSansArabic-700 (195e8d8e…), NotoNaskhArabic-500 (7a6a5f83…), NotoNaskhArabic-700
(76e7b3b1…), Cairo-400 (7ecb9b6a…), Cairo-700 (cad85643…), Amiri-400 (7f19c4a5…), Amiri-700 (65e3e6fe…). None shares
a family with set A. **This changes IndicB relative to shipped behaviour:** the app's default on Windows renders its
templates from 12 Windows fonts (arial, arialbd, tahoma, tahomabd, times, timesbd, trado, tradbdo, simpo, simpbdo,
segoeui, segoeuib). Set A excludes those families, so shipped IndicB would not see set A's fonts as its own templates.
Report-only: v1 is also run with the shipped default templates (variable unset), to show how optimistic the shipped
setup is.

## Sealed decision set A: `indic_app_v5` (bench/train/indic_app_v5.py `make`, 8,000 crops)
**Font selection rule** (written before any model output on these fonts exists; manifest
`bench/train/indic_app_v5_fonts.json` with sha256 of every file):
- **OFL** (manager decision 2026-11-14), each pinned with its OFL.txt:
  - Mikhak Regular + Black (aminabedi68/Mikhak release 3.4, zip sha256 1dbbf1cf…);
  - Noto Nastaliq Urdu 400 + 700 (google/fonts 29b4ec6d, instanced);
  - Awami Nastaliq Regular + Bold (silnrsi/font-awami release v3.500, zip sha256 d13960bf…);
  - **Souzanchi** design group = Shahab (font-store/ShahabFont @bbacdcfa) + Ganjnameh Sans (font-store/GanjnamehFont
    @a005bc1c): two looks, one group;
  - Gulzar (google/fonts 29b4ec6d): dates and serials only (no `٫`/`٬`).
  - Excluded: Kawkab Mono (Latin from Source Code Pro, a gate family), Noon, MiladAzad, VizhehAzad, Nika (empty `٤٥٦`),
    and every rastikerdar family (Samim, Shabnam, Nahid, Tanha, Gandom derive from Vazir, the origin of Vazirmatn in
    fonts.json; Sahel is calibB).
- **Windows system fonts** (real Iraqi statements are set in them; no model trained on them): every file in
  C:\Windows\Fonts of this PC with Arabic-Indic digits, EXCEPT
  - the families of the app's 12 default kNN template files (Arial, Tahoma, Times New Roman, Traditional Arabic,
    Simplified Arabic incl. Fixed, Segoe UI with all weights): those were used by the local quick gate on this PC
    (docs/handover/local-progress.md: "gate with default Windows fonts"); the synthetic capture pages were rendered by a
    browser whose default Arabic faces are among these, and they were not inspected (that folder is off-limits);
  - fonts whose Arabic comes from an excluded family (Segoe UI Historic, Sans Serif Collection);
  - none is in fonts.json, indic_v3_fonts.json, indic_v4_fonts.json or the pinned templates.
  Included (9 families): Aldhabi, Andalus (dates and serials only), Arabic Typesetting, Calibri (Regular, Bold, Light),
  Courier New (Regular, Bold), Sakkal Majalla (Regular, Bold), Microsoft Sans Serif, Microsoft Uighur (Regular, Bold),
  Urdu Typesetting (Regular, Bold). **Local evaluation only:** read in place, never copied into the repo, ic-data or any
  upload, never trained on, never used for a selection decision; their crops are never uploaded. The manifest records
  file names and sha256 only.
- **Separator-IoU strata** (IoU of `٬` vs `٫` at 64 px, per file): lt0.4 = all OFL looks, Arabic Typesetting, Urdu
  Typesetting Regular; **0.4-0.8** = Aldhabi 0.765, Microsoft Sans Serif 0.763, Courier New 0.585/0.722, Calibri
  0.44-0.58, Microsoft Uighur 0.585, Sakkal Majalla 0.403, Urdu Typesetting Bold 0.513; **ge0.8 = empty**: no qualifying
  font draws the two separators at IoU >= 0.8 (the only one found, Noon, uses a decorative star and lacks `/` and `-`;
  Tahoma at 0.70 is excluded above). Said openly: the ge0.8 stratum is not tested. Bar 3 therefore covers the
  families, the source (Windows / OFL) and the hard-pair stratum, plus the two filled IoU strata.
- 14 family groups in all (5 OFL incl. Gulzar, 9 Windows).

**Crops:**
- Seeds 28,000,000+ (`random.Random(28e6*7 + i*7919 + 17)`). For each crop: the text first, then a family uniformly
  among the families that can draw it (separator crops only in fonts with both `٫` and `٬`), then a file uniformly
  within the family.
- Text: crops with `i % 40 < 3` (600) are **hard pairs** `N٬NNN` / `N٫NNN` with the same digits and a labelled
  currency, uniform over IQD, USD, KWD; IQD and KWD 50/50 thousands vs decimal, USD thousands only (a 3-decimal USD
  amount is not a real value). The other 7,400 use V2's field mix (`indic_crnn.sample_text`): grouped and decimal
  amounts (kind amount), dd/mm/yyyy and yyyy/mm/dd dates (kind date), other numbers (kind serial; negatives kind
  amount). Amount currency by printed decimals: 3 -> IQD or KWD, 2 -> USD, 0 -> IQD or USD.
- Rendering: phone-capture degradations of `synth/render.py` `render_line(text, font, rng, lang="ar", hard=1.0)`,
  unchanged (perspective, curl, skew, blur, JPEG, uneven light, noise, low-dpi resampling, table rules, neighbour
  lines; its stamp/signature occlusion kept and reported as a stratum).
- Labels: id, text (Indic, logical), kind, cur, truth (amount: decimal string; date: ISO; serial: integer), stratum
  (grouped / decimal / date / other / hardpair), family, font, source, iou_stratum, occluded.
- **Manifest sha256 (set_manifest.py): recorded in the result commit that seals set A; the set is generated only after
  this file is committed.**

## Metrics per cell (deployed-harness output; one cell per crop)
- correct = the typed `value` equals the truth (amounts numerically, dates by ISO, serials as integers);
- **silent** = accepted (no flag) and not correct; **auto-correct** = accepted and correct;
- **flag rate** = not accepted; **false alarm** = not accepted although the shown value is correct.

## Bars (each candidate vs v1, on set A)
1. **0 silent** observed on set A, with **>= 3,000 accepted** cells, and 0 silent in the hard-pair stratum;
2. **auto-correct >= v1 + 10 points** (absolute share of all cells), and paired McNemar exact test on auto-correct
   p < 0.01;
3. **auto-correct not lower than v1** in any family group, either source (Windows / OFL), either filled IoU stratum,
   and the hard-pair stratum.

## Report-only
- Reader-level (IndicA raw vs truth): separator swaps (`٬`<->`٫`), 4-digit years with a lost digit (V3's corrected
  rule), and **joint swaps** (IndicA and IndicB both swap the same separator the same way).
- v1 with the shipped Windows default templates.
- Set B (deferred): about 40 synthetic Indic statement pages through the full pipeline (columns, separators, totals,
  running balance), including ambiguous IQD-fils and KWD columns, scored per cell and per page reconciliation. Building
  it needs the app's page path (worker CLI on page images with a pinned build) and a page generator; it is deferred
  until the guard commit is pinned and is not part of the decision.

## Set A sealed (2026-11-14, after the pre-registration commit cb03435; no model has read it)
`python bench/train/indic_app_v5.py make ic-data/indic_app_v5` -> `set_a`, 8,000 crops.
**Manifest sha256 (set_manifest.py): bbb22e665cb11b4a266e5d355f8a1839ddda6a43624fd29cd517f1bad994b9d9.**
Composition: grouped 3,728, date 2,625, decimal 705, hard pair 600 (KWD 232, USD 193, IQD 175), other 342; kinds amount
5,216, date 2,625, serial 159; Windows 5,300 / OFL 2,700; separator crops lt0.4 2,270, 0.4-0.8 2,763; 196-661 crops per
family group (Gulzar 196 and Andalus 212: dates and serials only); occluded (stamp or signature) 1,352.

## Pin (2026-11-14, before any model read set A)
- **App commit: instaconvert df03f78** (`claude/indic-sep-hard-pair`, PR #16, council MERGE), based on main 20fa271.
  Built in a separate worktree `E:\fast kiwi pro neq\ic-v5score` (detached at df03f78), own CARGO_TARGET_DIR
  `ic-data/v5score-target`, `cargo build --release --offline`.
- **Harness:** bench/train/deployed-harness as committed in cb03435, copied to `tools/deployed-harness`, **no compile
  fix needed**; only the environment-specific `[patch]` URL set to `file:///E:/fast kiwi pro neq/ic-v5score/crates/models`.
- **Guard:** check id `sep_hard_pair` (`check_separators::hard_pair::ID`, crate `check-separators`, already linked).
  Command: `deployed-harness --labels set_a/labels.jsonl --out <run>.jsonl --indic-crnn <candidate> --script indic
  --checks agreement,numbers,dates,serials,separators,sep_hard_pair --models-dir ic-data/v5score/models (empty)
  --data-dir ic-data/v5score/data --threads 4`.
- **Templates:** `INSTACONVERT_TEMPLATE_FONTS` = the 8 knn_v5 files (`;`-separated). Report-only run: variable unset
  (shipped Windows default list).
- **ONNX Runtime (deviation, same for every candidate):** the pinned `onnxruntime.dll` 1.23.2 (sha256 462ea8e8…) is not on
  this PC, and no binary is downloaded under the rules of this work. `ORT_DYLIB_PATH` (the app's own first lookup,
  engines/ocr-common) points to the ONNX Runtime 1.31.1 DLL already in ic-train's `.venv-train`
  (`onnxruntime/capi/onnxruntime.dll`, sha256 e45f61e50d86…). Operator kernels may differ in the last float bits.
- **Scorer:** `indic_app_v5.py score` (this commit), implementing the definitions above; the v4-dates candidate is the
  per-kind merge of the v1 and v4-all runs. A harness and scorer check ran on the discarded 120-crop scratch set from the
  generator check (not set A).
- Note for reading the result (seen on that scratch set, definitions unchanged): a cell whose readers both return
  nothing gets agreement `empty` and no flag in a one-cell document, so it counts as accepted and not correct (silent).
  The scorer also reports such cells separately (`silent_empty_shown`), report-only.

## Disclosure
Before this file: font coverage and separator geometry were measured; a 120-crop generator check rendered into a
scratch folder (discarded, no model run). No model has read any set-A crop or any set-A font.
