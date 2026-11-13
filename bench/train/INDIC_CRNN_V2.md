# INDIC_CRNN_V2: retrain the app's Arabic-Indic number reader (indic-crnn) for `٬` vs `٫` and 4-digit years
(pre-registered 2026-11-13; nothing trained)

## Why
Manager evidence (2026-11-13, app runs on clean Chromium-rendered statements and on phone screenshots):
- the thousands separator `٬` (U+066C) is read as the decimal mark `٫` (U+066B) in every Arabic-Indic amount
  (for example 218,000 → `٢١٨٫٠٠٠`); indic-knn reads it correctly, so the cells are flagged (`agr_disagree`),
  but only about 30% of the Indic pages come out correct;
- the leading `٢` of the year is lost in 43 dates (`١١/٠١/٢٠٢٥` → `١١/٠١/٠٢٥`).
These come from **indic-crnn** (IndicA, `indic_crnn_v1.onnx`, sha256 f5120093…a4e7; `engines/indic-digits`,
vocabulary `0-9 , . / -` where `,` prints as `٬` and `.` as `٫`, input height 32, width ≤ 320). They are flagged,
not silent, so H1 still holds; the cost is the flag rate and the review work.
The evidence pages are the owner's and stay on his PC: they are never trained on, uploaded or copied here.

## Recipe
- Code: the indic-crnn training script (`engines/indic-digits/train/crnn.py` per the model notes) is **not in this
  checkout**; it must be recovered from the `models-release` branch or its author before the run (open item 1).
- Data: synthetic only, TRAIN fonts (bench/train/fonts.json split "train"), fresh seeds, rendered like the app's
  cell crops (height 32, statement-style cells). Per 100k crops:
  - 35% grouped amounts with `٬` (1 to 4 groups), 15% with `٬` AND a `٫` decimal of 2 or 3 digits, 10% ungrouped
    amounts with a 3-digit `٫` decimal (the IQD fils form, the visual twin of a grouped thousand);
  - 30% dates in dd/mm/yyyy with 4-digit years 1990-2035 (plus 5% yyyy/mm/dd), right-padded and left-padded crops,
    including crops cut 1-3 px tight at the left and right edges (the dropped leading `٢` suggests edge loss);
  - 5% other (references, negatives with `-`), as v1.
- Training: from v1's weights, same architecture and export shape (so the app needs no code change), early
  stopping on a DEV set made with devf fonts and fresh seeds (never gate fonts).

## Criteria (dev only; frozen now)
On a new sealed synthetic dev set `indic_devf` (devf fonts, fresh seeds, same mix as above, at least 4,000 crops,
manifest sha recorded before training), v2 is eligible if ALL hold vs v1:
1. `٬` read as `٫` (or the reverse): ≤ 0.5% of separators (CP95 upper bound reported);
2. 4-digit years with a lost digit: ≤ 0.5% of dates;
3. exact crop accuracy not lower than v1's on every family of the mix, and Western-digit behaviour unchanged
   (v1 test vectors in `engines/indic-digits/tests` still pass).
Then, on the PC, the owner-eval / capture run (owner-side counters only, nothing leaves the PC) is repeated with v2
and must show a lower `agr_disagree` rate with **0 new silent numeric errors**. Shipping v2 is the app team's
release decision (a new `models-v2` release asset with its own sha256).

## Open items
1. Recover the training script (and v1's training data recipe) from the `models-release` branch.
2. Write the `indic_devf` generator and seal its manifest before training.
3. Hardware: the local RTX 2070 or the CPU (the model is 1.45 MB); no Kaggle hours needed.
