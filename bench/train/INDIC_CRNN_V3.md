# INDIC_CRNN_V3: indic-crnn with more fonts, style augmentation, clean separator labels and held-out-font selection
(pre-registered 2026-11-14, before any V3 training data was generated and before any V3 training)

Manager decision D-061 (brain, 2026-11-14): ARM_F, ARM_G and INDIC_CRNN_V2 are not adopted; V3 = options 1 + 2 of the
V2 diagnosis (`results/indic_crnn_v2_diagnosis.json`). Option 3 (a format check) is deferred: the owner's capture test
shows every Indic error flagged (0 silent).

## Why (V2 diagnosis, read-only)
- v1 is weak everywhere (indic_sel 25.4%, indic_devf 20.9% exact). v2 learned the 26 train-font files (indic_sel 94.3%)
  but not the 4 devf files (25.0%): the gap is fonts, not the renderer (every crop's seed replays to the same PNG).
- Not a crop-edge or width problem: median 3.8 CTC frames per character, >= 2 for 99.8% of crops; no effect of edge
  cuts or padding.
- Lemonada's `١` leans like `/` (lean +0.15..0.17; every train font leans <= 0) and is read as `/`
  (`1995` -> `/995`). Ruwudu draws `٬` at mid-height (0.27..0.73 of the digit band; no train font does) and it is read
  as `٫`. Five train fonts draw `٬` and `٫` (near) identically (IoU >= 0.8): Alexandria, PlaypenSansArabic, Rubik
  (1.0), Lalezar (0.86), Rakkas (0.80); their separator labels can only be learned from context.
- V2 selected its epoch on indic_sel, which uses the train fonts, so selection measured memorisation.

## Fonts (`bench/train/indic_v3_fonts.json`)
15 new families from github.com/google/fonts at commit 29b4ec6df2522a8aee279414b78a07910b065874 (raw files, OFL-1.1,
each family's OFL.txt kept beside it; sha256 of every font, source file and licence file in the manifest). Files in
`$IC_FONTS/indic_v3/`; variable fonts instantiated with `fontTools.varLib.instancer` (wght 300/400/700; CairoPlay
also slnt -11 = `SlantR`, right-leaning `١` like Lemonada's, and slnt +11 = `SlantL`).
- **Split by design group** (a variant joins its base family's group):
  - **train** (new): Alkalami (mid-height `٬`, like Ruwudu), AmiriQuran (Amiri group), ArefRuqaaInk 400/700
    (ArefRuqaa group), CairoPlay 300/400/700 + SlantR + SlantL (Cairo group), Handjet 300/400/700, Qahiri,
    ReemKufiFun 400/700 and ReemKufiInk (ReemKufi group); plus V2's 26 train files.
  - **sel** (new, held out, used only to choose the epoch): Fustat 300/400/700, BadeenDisplay, Vibes, Jomhuria
    (upper-mid `٬`), Blaka, BlakaHollow, BlakaInk (Blaka group). No sel group is in train or devf.
  - **sealed devf**: Lemonada and Ruwudu, unchanged; never in train or sel. Calib and gate fonts are not used.
- AmiriQuran, ArefRuqaaInk, Blaka*, Qahiri and ReemKufi* lack `٫`/`٬` (U+066B/C): they render only crops without
  separators (dates, other).

## Recipe changes vs V2 (`indic_crnn.py`, splits `train3` and `indic_sel3`; V2's paths are byte-identical)
1. **Fonts:** as above.
2. **Style augmentation (train3 only):** horizontal shear |s| <= 0.35 both ways (p 0.4), erode/dilate 3x3 (p 0.3),
   rotation +-2 deg with vertical scale 0.9-1.1 (p 0.3); reverted if it removes more than half the ink.
3. **Separator labels:** crops containing `٬` or `٫` are never drawn in a font whose two separators overlap at IoU >= 0.8
   (the 5 train fonts above) or that lacks them; those fonts render dates and other crops only.
4. **Hard pairs (text mix):** 25% grouped, 15% grouped + decimal, 10% IQD fils (`N٫NNN`), 10% hard pairs (`N٬NNN` vs
   `N٫NNN` with the same digits, 50/50), 30% dd/mm/yyyy (half the years 1990-1999, half the days/months holding a `١`
   next to `/`), 5% yyyy/mm/dd, 5% other.
5. **Data:** `train3` 200,000 crops, seeds 23,000,000+; `indic_sel3` 4,000 crops, seeds 24,000,000+, rendered without the
   style augmentation (like indic_devf).
6. **Training:** `indic_crnn.py train DATA OUT.onnx --init indic_crnn_v1.onnx --train-split train3 --sel indic_sel3
   --epochs 12 --bs 128 --lr 1e-3 --seed 1` on the local RTX 2070 (< 7 GB VRAM; stop and report if > 3 GPU h). The epoch
   with the best indic_sel3 exact is exported.

## Scorer
`scores()` keeps V2's `year_digit_lost` and adds the corrected `year_digit_lost_v3`: a 4-digit year counts as lost one
digit iff it is absent from the read's `/`-`-` tokens and some token equals the year with exactly one digit deleted
(V2's rule also matched any prefix token, including an empty one). `year_first_digit_dropped` is reported too.
Baselines on indic_devf, measured before this file: v1 old 259 / corrected 134 / first-dropped 26 of 1,453; v2 old
285 / corrected 112 / first-dropped 48.

## Criteria (dev only; unchanged from V2)
On the sealed `indic_devf` (4,000 crops, manifest **75ca6d19b49a080a731ff98ef14a01b725adb4a7a84d34e44a6053835bcf13d7**),
V3 is eligible if ALL hold vs v1:
1. `٬` read as `٫` (or the reverse) <= 0.5% of separators (CP95 upper bound reported);
2. 4-digit years with a lost digit <= 0.5% of dates. Judged with the **corrected** `year_digit_lost_v3`; V2's
   `year_digit_lost` is reported beside it so V2 and V3 compare;
3. exact crop accuracy not lower than v1's on every family of the mix, and Western-digit behaviour unchanged
   (v1 test vectors in `engines/indic-digits/tests` still pass).
Then the owner-side run as in INDIC_CRNN_V2.md. Also reported: exact per devf font, and indic_sel3 per epoch.

## Report-only: app crops of the synthetic capture pages (`C:\BahthTest\capture`)
Checked before this file: the app's `--cli` (crates/app/src/main.rs) converts a file and prints the document JSON; it
has no option to dump the indic-digits cell crops, and this branch does not contain the indic-digits crop code. Getting
those crops needs a code change, so this measure is **not performed** for V3 (to be done by the app team with a crop
dump). Those pages are synthetic and would be used for scoring only, never for training.

## Disclosure
Before this file: a pipeline check rendered 300 train3 and 100 indic_sel3 crops into a scratch folder (discarded;
nothing trained or scored on them) and re-rendered 200 indic_devf crops byte-identically; v1/v2 were re-scored on
indic_devf with the corrected year rule (baselines above).
