# Arm D: remove the suspected cause of the Arabic devf regression (pre-registered 2026-11-12)

Manager option (1), 2026-11-12: target the Arabic synthetic regression without relaxing the rule. This file
was written before the run.

## Hypothesis
Every r6w fine-tune that contained real3 regressed devf Arabic CER: r9, arm A, arm C and arm C2. In C2 the
regression got worse when real3 Arabic lines took a larger share of the batch. Real Arabic text-layer lines
(World Bank fonts and rendering) pull the Arabic head away from the synthetic font distribution, while real
English lines give the real-English gains.

## Recipe (vs arm C)
- **Real data: real3 ENGLISH lines only** (25,183 lines). real3's Arabic lines are dropped.
- **Synthetic Arabic replay:** rec-armc 60k + rec-r6 20k + rec-train 15k, so the replay share stays high.
- **Epoch selection on a devf subset** (`--sel`, STANDARD.md): the first 1,000 Arabic and 1,000 English devf
  lines (`rec-devfsel`). These 2,000 lines are left OUT of the devf criterion below.
- Unchanged from arm C: base r6w, seed 7, lr 5e-5, L2-SP 5e-4, EMA 0.999, batch size 32, 4 epochs,
  about 120k crops (the same steps as arm C), fp32 (`--amp` not used, to change one thing at a time).

## Criteria (vs r6w; dev sets only)
A candidate is **eligible as the text reader** if all of these hold:
1. **devf:** pooled CER per script is not higher on the devf lines outside rec-devfsel.
2. **No family worse:** no family on devf2 or devf worsens CER by more than max(1 pp, 2 SE) (paired bootstrap).
3. **devf2, realscan, realdev:** pooled CER per script is not higher.

If the raw model fails, WiSE r6w↔D at 0.3, 0.5 and 0.7 is checked under the same rule. Pick: the largest mean
relative CER gain on realscan + realdev; on a tie, the raw model, then the lower alpha. The pick gets one gateB
look (H1-T through the app path, paired with t2).

## Reading the result
- **Devf Arabic holds and real English still gains:** hypothesis supported.
- **Devf Arabic still regresses:** the cause is elsewhere (fine-tuning itself or the arm C pool), and the
  numbers go to the council.
