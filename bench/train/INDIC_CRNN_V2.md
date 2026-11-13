# INDIC_CRNN_V2: retrain the app's Arabic-Indic number reader (indic-crnn) for `٬` vs `٫` and 4-digit years
(pre-registered 2026-11-13; recipe filled in 2026-11-14 before the real training run)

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
- Code: v1's training script is not in the repo (`origin/models-release` holds only the ONNX; manager 2026-11-14).
  **`bench/train/indic_crnn.py`** rebuilds the network from the v1 ONNX graph: 4 conv blocks (32/64/96/128, pools
  2x2, 2x2, 2x1, 4x1), BiLSTM 128→96×2, Linear 192→15, input [n,1,32,320] ink, output [n,80,15] logits, blank = class
  14 (as `engines/indic-digits` decodes). `indic_crnn.py parity` loads v1's weights into the rebuild: max |diff| vs
  v1 = 3.8e-6, and the re-export matches the same way, so v2 is a drop-in file for the app.
- Data: synthetic only, TRAIN fonts (bench/train/fonts.json split "train"), fresh seeds, rendered like the app's
  cell crops (height 32, statement-style cells). Per 100k crops:
  - 35% grouped amounts with `٬` (1 to 4 groups), 15% with `٬` AND a `٫` decimal of 2 or 3 digits, 10% ungrouped
    amounts with a 3-digit `٫` decimal (the IQD fils form, the visual twin of a grouped thousand);
  - 30% dates in dd/mm/yyyy with 4-digit years 1990-2035 (plus 5% yyyy/mm/dd), right-padded and left-padded crops,
    including crops cut 1-3 px tight at the left and right edges (the dropped leading `٢` suggests edge loss);
  - 5% other (references, negatives with `-`), as v1.
- Data (`indic_crnn.py data`): `train` 200,000 crops (TRAIN fonts with Arabic-Indic glyphs, seeds 20,000,000+);
  `indic_sel` 4,000 crops for epoch selection (TRAIN fonts, seeds 22,000,000+). Rendering: 14-40 px text, tight or
  loose padding, 15% of crops cut 1-3 px at one edge, blur, JPEG, downscale, noise; preprocessing as the app
  (height 32, width clamped to 320, ink = 1 − gray/255).
- Training (`indic_crnn.py train DATA OUT.onnx --init indic_crnn_v1.onnx --epochs 8 --bs 128 --lr 1e-3 --seed 1`):
  from v1's weights, AdamW + OneCycle, CTC; the epoch with the best `indic_sel` exact is exported.
- Hardware: the local RTX 2070 after ARM_F (F1, F2), before VLM_STUDY (manager order 2026-11-14).

## Criteria (dev only; frozen now)
On the sealed synthetic dev set `indic_devf` (4,000 crops, devf fonts with Arabic-Indic glyphs, seeds 21,000,000+,
same mix; `set_manifest.py` sha **75ca6d19b49a080a731ff98ef14a01b725adb4a7a84d34e44a6053835bcf13d7**, recorded before any
training), with the counting rules of `scores()` in `indic_crnn.py` as committed with this file, v2 is eligible if
ALL hold vs v1:
1. `٬` read as `٫` (or the reverse): ≤ 0.5% of separators (CP95 upper bound reported);
2. 4-digit years with a lost digit: ≤ 0.5% of dates;
3. exact crop accuracy not lower than v1's on every family of the mix, and Western-digit behaviour unchanged
   (v1 test vectors in `engines/indic-digits/tests` still pass).
Then, on the PC, the owner-eval / capture run (owner-side counters only, nothing leaves the PC) is repeated with v2
and must show a lower `agr_disagree` rate with **0 new silent numeric errors**. Shipping v2 is the app team's
release decision (a new `models-v2` release asset with its own sha256).

**v1 baseline on indic_devf (measured 2026-11-14, before training):** exact 20.9%; separators swapped 329 of 4,010
(8.2%); 4-digit years with a lost digit 259 of 1,453 (17.8%); exact by family: date 27.7%, grouped 17.0%,
decimal 13.9%, other 22.8%. The synthetic set reproduces both field errors.
Disclosure: a 2-epoch CPU smoke model (2,000 crops, pipeline test only) was scored once on indic_devf (exact 33.6%);
no setting was chosen from it, and it is not a candidate.

## Open items
1. If the cloud session finds v1's original script, compare its data recipe with this one; the criteria do not
   change.
2. The 4 devf fonts with Arabic-Indic glyphs are few (Ruwudu and Lemonada, 2 weights each): the result is checked
   again on the owner-side run, as above.
