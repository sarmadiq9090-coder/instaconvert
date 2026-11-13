# Arm F: arm E seed repeat (seed 8, fp32 and fp16), then the E/F weight soup (pre-registered 2026-11-13)

Queued by the training guide (section 6, items 1 to 3) and merged into one pre-registration by the council
(`fastkiwi-ai-brain/core/council/2026-11-13-max-arabic-accuracy.md`, Seat 1 Q1 and chair's plan item 6). The
manager assigned it to the local RTX 2070 on 2026-11-13. This file was written before any arm F run.

## Why
Arm E (`ARM_E.md`) is the DEV text reader anchor (armE05; council 4-0, 2026-11-13). One seed cannot tell
signal from noise: arm E's Arabic silent count is about 11, and its Poisson SD is about 3.3. Arm F measures the
seed noise of CER and of the AR silent count, gives the `--amp` (fp16) verdict, and supplies the second
ingredient of a weight soup.

## Recipe (identical to arm E except the seed, and the precision for F-amp)
Arm E's exact Kaggle RUN (kernel `fastkiwi/instaconvert-ablation-arme`, read back on 2026-11-13):
`dict(name='armE', data=['rec-armc', ['rec-r8', 20000], 'rec-real3'], base='ar5_r6.onnx', epochs=4,
lp_epochs=0, lr=5e-5, l2sp=5e-4, ema=0.999, bs=32, hours=3.5, workers=8, seed=7)`.
- Base: `ar5_r6.onnx` (raw r6, sha256 1a7456b5…), from `fastkiwi/instaconvert-base-r6raw`.
- Data: rec-armc 60k + rec-r8 first 20k + rec-real3 40,853 (in this order; 120,853 label lines, of which arm E
  kept 120,837 after the dictionary check). No new data.
- Epoch selection: the train-slice default (last 3,000 usable crops), as in arm E. No `--sel`.
- **F1 (`armF8`)**: seed 8, fp32. **F2 (`armF8amp`)**: seed 8, `--amp`. Nothing else changes.
- Hardware: both on the local RTX 2070 8 GB (`hardware: RTX 2070 local` in the results), F1 first, then F2,
  so the AMP verdict compares like with like. Arm E ran on a Kaggle T4.
  - A local run may differ from a T4 run only through nondeterminism (cuDNN kernels, float summation order).
    That is recorded and not corrected. The E vs F1 difference is therefore seed + hardware noise: an upper bound
    on seed noise.
  - Windows needs the module-level DataLoader dataset (finetune_rec.py `_Batches`); behaviour is unchanged.
  - `hours` is a safety cap only. Locally it is 12 so that all 4 epochs run, as they did on the T4
    (1.4 GPU h). If a run stops early, it is reported as incomplete and not evaluated.
- **Soup (`armEF`)**: on the CPU, the uniform average of the raw arm E weights (`ar5_armE.onnx`, sha256
  0e4976a7…) and the raw F1 weights (`blend_onnx.py ar5_armE.onnx ar5_armF8.onnx 0.5`). If F2 passes the AMP
  verdict below, a three-way soup (E, F1, F2 at 1/3 each) is also evaluated.
- Then a WiSE blend r1w07 ↔ {F1, soup} at alpha 0.4, 0.5, 0.6 and 0.7
  (`blend_text_eval.py r1w07.onnx <raw> <out> --alphas 0.4,0.5,0.6,0.7 --ref armE05.onnx`).

## Pre-run note (2026-11-14 00:13 local; no arm F result seen)
The recipe's batch of 32 needs more than the RTX 2070's 8 GB: attempt 1 spilled 3.1 GB into system RAM through the
Windows driver (very slow), and a 6.4 GB cap ran out of memory. F1 and F2 therefore run with `--micro 2`
(`finetune_rec.py`): each batch of 32 is the same padded tensor cut into 2 slices of 16, gradients are accumulated
and there is ONE optimiser step, so the update is the batch-32 update (frozen BatchNorm; checked: max gradient
difference 2.8e-6 against the full batch, i.e. float rounding). PyTorch is capped at 85% of VRAM
(`IC_CUDA_MEM_FRACTION`) so the driver never spills. Both F1 and F2 use the same settings, so the AMP timing
comparison stays like for like. Attempt 1 and the out-of-memory start are logged in `ic-data/runs/armF.log`.

## Criteria (each blend vs armE05; dev sets only; ARM_E's rule with armE05 as the reference)
A blend is eligible if all three hold:
1. **devf:** pooled CER per script is not higher than armE05's.
2. **No family worse:** no family on devf2 or devf worsens CER by more than max(1 pp, 2 SE) (paired bootstrap).
3. **devf2, realscan, realdev:** pooled CER per script is not higher than armE05's.

**Added (council 2026-11-13): the AR silent count and its CP95 upper bound**, reported next to every CER:
- Definition on dev (single-model reads, not the app path): a line is flagged when the candidate disagrees with
  t2 or the candidate's line confidence is below tau 0.90; silent = the candidate is wrong and the line is not
  flagged. Counted for Arabic on devf and on devf2 separately, with the one-sided 95% Clopper-Pearson upper
  bound (`gate_v3.cp_upper`) per 1 line.
- **Anchor rule:** an eligible pick replaces armE05 as the DEV anchor only if its AR silent count on
  devf + devf2 is not higher than armE05's. A CER win alone does not move the anchor.

**Pick:** the eligible blend with the largest mean relative CER gain on realscan + realdev (ties: lower alpha,
then F1 before the soup).

## Seed-noise and AMP reports (no pass/fail on seed noise)
- **Seed noise:** per dev set and script, CER(E raw) − CER(F1 raw), CER(armE05) − CER(WiSE r1w07↔F1 at 0.5),
  and the AR silent count of both, all reported.
- **AMP verdict:** fp16 becomes the default only if both hold:
  1. for every dev set and script, |CER(F2 raw) − CER(F1 raw)| ≤ max(|CER(E raw) − CER(F1 raw)|, 2 SE of the
     paired bootstrap); and
  2. F2's mean epoch time is at most 0.8 × F1's (same machine).
  Otherwise fp32 stays the default.

## Then
- No gateB look until O3b lands (council 2026-11-13). Development uses dev sets only.
- Results go to `results/armF_*.json`, each with its sha256 in a brain fact.
- If nothing is eligible, armE05 stays the anchor and the seed-noise numbers still inform the next arms.
