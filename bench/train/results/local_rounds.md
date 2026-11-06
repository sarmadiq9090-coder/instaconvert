# Local rounds (RTX 2070). Rules v3: devf is single-configuration, gate-A and gate2 are reports; gateB and verdicts are the council's.
## local_1, declared before training (2026-11-06)
Base: HF normalised 95df45d3 (same outputs as shipped c1192e63). Data: data/r1, 300,000 crops, --phase 2 --phone 0.25 --occlude 0.15 --random 0.3 --boost indic=2,dots=2,zeros=2,bidi=2.
Flags: --full --amp --max-px 24000 --hours 3 --lr 1.5e-4 --l2sp 1e-3 --ema 0.999; checkpoint chosen by val_vocab. Pause and resume on. Early stop per rule 8 after epoch 1, single configuration.
