# H1-T text gate on gateB, app text path after O3 (2026-11-09)

App code: claude/separator-checks @ 6be7760 (ppocr db23350, numparse 22a904e), deployed harness, main reader r6 blend
(dbfdeb3c…14a8f) in the Text slot, voter single reads, flag = voter != app read or p_min < 0.90 (fixed on dev).
Rule (council 2026-11-09): per language, CP95 upper bound on silent/line <= 0.20% (gateB), <= 0.60% (gateB_vocab), flags <= 35%.

| pair | set | lang | N | silent | UB95 | flags | verdict |
|---|---|---|---|---|---|---|---|
| r6w+t2 | gateB | ar | 6028 | 10 | 0.281% | 28.3% | fail |
| r6w+t2 | gateB | en | 5972 | 6 | 0.198% | 17.8% | pass |
| r6w+t2 | vocab | ar | 1205 | 7 | 1.088% | 23.1% | fail |
| r6w+t2 | vocab | en | 1195 | 3 | 0.648% | 16.9% | fail |
| r6w+t3b | gateB | ar | 6028 | 10 | 0.281% | 28.6% | fail |
| r6w+t3b | gateB | en | 5972 | 5 | 0.176% | 18.0% | pass |
| r6w+t3b | vocab | ar | 1205 | 7 | 1.088% | 23.5% | fail |
| r6w+t3b | vocab | en | 1195 | 3 | 0.648% | 17.0% | fail |
| r6w+t1 (ref) | gateB | ar | 6028 | 12 | 0.322% | 28.2% | fail |
| r6w+t1 (ref) | gateB | en | 5972 | 7 | 0.220% | 17.7% | fail |
| r6w+t1 (ref) | vocab | ar | 1205 | 5 | 0.870% | 23.1% | fail |
| r6w+t1 (ref) | vocab | en | 1195 | 1 | 0.396% | 16.6% | pass |

Verdict: no pair passes H1-T; text stays "needs review". t3b does not beat t2: t2 stays the voter.
App text path, AR exact 78.4% -> 83.9% after O3 (model alone 89.1%); lines the model reads right but the app breaks:
AR 852 -> 465, EN 419. Classes: results/app_text_path_errors_o3.json (AR stray ا/١ inserted 211, extra trailing chars 121;
EN spaces dropped 199). Group reordering and the moved minus no longer appear.
