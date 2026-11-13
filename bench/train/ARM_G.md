# Arm G: Arabic-Indic digit boost on the raw-then-blend recipe (pre-registered 2026-11-13)

Queued by the training guide (section 6, item 4) and ranked #3 by the council
(`fastkiwi-ai-brain/core/council/2026-11-13-max-arabic-accuracy.md`, chair's plan). The manager assigned it to
the Kaggle T4 launch after the 2026-11-14 00:00 UTC quota reset. This file was written before the data was made
and before any run.

## Why
On devf, r6w's Arabic-Indic digit error rate is 7.29% vs 0.55% for Western digits in Arabic lines (about 13×;
`results/metrics/r6w_devf.json`). It is the largest synthetic-only lever left (guide section 5).

## Data (new: `fastkiwi/instaconvert-rec-armg`, private)
Arm C's generator command with only the `indic` and `zeros` boosts raised (arm C: `zeros=1.5,indic=1.5`):
```
IC_VOCAB=<vocab.json rebuilt on 2026-11-13> python bench/train/make_rec_data.py OUT train 60000 --start 1900000 \
  --phase 3 --random 0.2 --aug 0.6 --max-ratio 20 --boost mixed=3,bidi=2,field=3,text=2,zeros=2,indic=3 --workers 14
```
- TRAIN fonts and fresh TRAIN seeds 1,900,000 to 1,959,999 (seeds used before go up to 1,869,999).
- Vocabulary: rebuilt from the approved sources (`corpora_fetch.py` + `corpora_build.py`), its provenance and
  sha256 shipped as `corpora_provenance.json` in the dataset. Wikidata drifts over time, so the counts differ
  slightly from `corpora/provenance.json` (2026-11-10); the drift is recorded in the dataset LICENCES.md.
- Font note: Google Fonts now serves a different build of the train-only font IBMPlexMono-400 (sha256 5cbc4288…
  instead of a7fdc993…). It is used as served and recorded in LICENCES.md. No dev, calib or gate font changes.
- Never any calib, gate or dev crops; held-out words removed (asserted by the generator).
- The dataset is uploaded only after this file is committed.

## Recipe (arm E's, with only the 60k synthetic set changed)
`RUN = dict(name='armG', data=['rec-armg', ['rec-r8', 20000], 'rec-real3'], base='ar5_r6.onnx', epochs=4,
lp_epochs=0, lr=5e-5, l2sp=5e-4, ema=0.999, bs=32, hours=3.5, workers=8, seed=7)`
- Base: raw r6 `ar5_r6.onnx` (sha256 1a7456b5…), as in arm E: train the RAW checkpoint, then blend (guide
  section 5). Same seed as arm E (7), so G vs E isolates the data change.
- fp32 (the AMP verdict of ARM_F is not in yet). Epoch selection: the train-slice default, as in arm E.
- Hardware: Kaggle T4, about 1.4 to 1.5 GPU h (arm E took 1.40 h for the same crop count and epochs).
- Then a WiSE blend r1w07 ↔ G at alpha 0.4, 0.5, 0.6 and 0.7
  (`blend_text_eval.py r1w07.onnx ar5_armG.onnx <out> --alphas 0.4,0.5,0.6,0.7 --ref armE05.onnx`).

## Criteria (each blend vs armE05; dev sets only; ARM_E's rule with armE05 as the reference)
A blend is eligible if all three hold:
1. **devf:** pooled CER per script is not higher than armE05's.
2. **No family worse:** no family on devf2 or devf worsens CER by more than max(1 pp, 2 SE) (paired bootstrap).
3. **devf2, realscan, realdev:** pooled CER per script is not higher than armE05's.

**Added (council 2026-11-13): the AR silent count and its CP95 upper bound**, reported next to every CER, with
the ARM_F.md definition (candidate vs t2 single reads on devf and devf2, tau 0.90; silent = wrong and not
flagged; one-sided 95% Clopper-Pearson upper bound via `gate_v3.cp_upper`).
- **Anchor rule:** an eligible pick replaces armE05 as the DEV anchor only if its AR silent count on
  devf + devf2 is not higher than armE05's. A CER win alone does not move the anchor.
- **Digit report (not a criterion):** `metrics_v3.py` digit_err_indic and digit_err_western for Arabic lines on
  devf and devf2, for the pick, armE05 and r6w. The council's guess is 7.3% → 4–5% Indic digit error.

**Pick:** the eligible blend with the largest mean relative CER gain on realscan + realdev (ties: lower alpha).

## Amendment before the run (2026-11-13 23:20 local, data made, nothing trained)
Manager evidence (2026-11-13): in the app, Arabic-Indic amounts lose the thousands separator `٬` (read as the
decimal mark `٫`), and the leading `٢` of 4-digit years is dropped in some dates.
- **Which model makes these errors:** the app's Indic number slot is `indic-crnn` (IndicA, `indic_crnn_v1.onnx`,
  `engines/indic-digits`), checked by `indic-knn` (IndicB). Arm G trains the PP-OCRv5 Arabic LINE reader (the
  armE05 family), not indic-crnn, so arm G cannot fix that slot. The indic-crnn fix is pre-registered separately in
  `INDIC_CRNN_V2.md`.
- **Data audit of rec-armg (done before upload):** of 12,568 lines with Arabic-Indic digits, 1,996 contain `٬`
  as a thousands separator (1,328 more group with `,`), 4,573 contain `٫`, and 1,292 contain `٫` followed by exactly
  3 digits (the IQD fils form that looks like a grouped thousand), so the `٬`/`٫` contrast is present. 1,075 lines
  hold full dd/mm/yyyy Indic dates with 4-digit years (for example `١٤/٠٨/٢٠٢٢`). No change to the recipe or data.
- **Added reports (not criteria):** on devf and devf2 Arabic lines, for the pick, armE05 and r6w: the count of `٬`
  read as `٫` (and the reverse), and the count of 4-digit Indic years whose first digit is dropped.

## Then
- No gateB look until O3b lands (council 2026-11-13).
- If G is eligible and ARM_F's AMP verdict passes, a later G repeat may run with `amp=True`; that would need its
  own short pre-registration.
- If nothing is eligible, armE05 stays the anchor and the per-family and digit numbers go to the council.
