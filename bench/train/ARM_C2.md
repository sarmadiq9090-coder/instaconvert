# Arm C2: arm C with a lower learning rate and more replay of old data (pre-registered 2026-11-10)

Approved by the manager on 2026-11-10 at 15:50 UTC: one variant, about 1.5 GPU h, same criteria as before.
This file was written before the run.

## Recipe (only two changes from arm C)
- Base: r6w (`r6_a0.6.onnx`, sha256 dbfdeb3c…14a8f). Seed 7. EMA 0.999. L2-SP 5e-4. Batch size 32.
  All unchanged.
- **Learning rate 2e-5** (arm C: 5e-5).
- **Replay of the data r6 was trained on:** rec-r6 30k, rec-r4 15k and rec-train 15k (60k in total), next to
  rec-armc 60k and real3 (40.8k). rec-r8 is dropped.
- About 161k crops for 3 epochs, which equals arm C's 120.8k for 4 epochs, so the steps are the same.

## Criteria (vs the anchor r6w; dev sets only)
A model is **eligible as the text reader** if all three hold:
1. **devf does not regress.** Pooled CER per script on devf is not higher than r6w's. This rule protects the
   numeric path (manager, 2026-11-10).
2. **No family is worse** on devf2 or devf by more than max(1 pp, 2 SE) in CER (paired bootstrap).
3. **Pooled CER per script is not higher** on devf2, realscan and realdev.

The raw arm C2 model is checked first. If it fails, WiSE blends r6w↔C2 at 0.3, 0.5 and 0.7 are checked with
the same rule (`blend_text_eval.py`, whose rule also covers 1 to 3). Pick: among eligible candidates, the one
with the largest mean relative CER gain on realscan + realdev; on a tie, the raw model and then the lower alpha.

## Then
- The pick gets **one** gateB look: H1-T through the O3 app path, paired with t2.
- Per-family devf2 and realscan metrics are reported whatever the outcome.
- If no candidate is eligible, the trade-off numbers go to the manager and the council (manager decision 2).
