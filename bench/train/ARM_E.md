# Arm E: fine-tune the pre-blend r6 checkpoint on arm C data, then WiSE-blend (pre-registered 2026-11-12)

Approved by the manager on 2026-11-12 at 19:12 UTC; referenced from STANDARD.md. This file was written before
the run.

## Why
Arm D showed that no epoch of a further fine-tune beats r6w on devf, even without real Arabic lines. r6w is
itself a WiSE blend: r1w07 (r1 blend, sha256 2aa4427d…) with r6 (ar5_r6.onnx, sha256 1a7456b5…) at 0.6.
Fine-tuning a blend moves it off that point. Arm E repeats the recipe that made r6w: fine-tune the raw r6
checkpoint, then blend with the same anchor.

## Recipe
- Base: **ar5_r6.onnx** (the raw r6 fine-tune). Data and settings are exactly those of arm C:
  - rec-armc 60k, rec-r8 20k and rec-real3;
  - lr 5e-5, L2-SP 5e-4, EMA 0.999, batch size 32, 4 epochs, seed 7, fp32;
  - epoch selection on the train-slice default (as in arm C).
- Then WiSE-blend r1w07 ↔ E at alpha 0.4, 0.5, 0.6 and 0.7 (`blend_text_eval.py --ref r6w`).

## Criteria (each blend vs r6w; dev sets only; same rule as ARM_C2.md)
A blend is eligible if all three hold:
1. **devf:** pooled CER per script is not higher.
2. **No family worse:** no family on devf2 or devf worsens CER by more than max(1 pp, 2 SE).
3. **devf2, realscan, realdev:** pooled CER per script is not higher.

Pick: the eligible blend with the largest mean relative CER gain on realscan + realdev (ties: lower alpha).
It gets one gateB look (H1-T through the O3 app path, paired with t2). If none is eligible, the verdict is
recorded, r6w stays, and the next arm is planned.
