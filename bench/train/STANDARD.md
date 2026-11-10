# Training standard for InstaConvert recognisers (2026-11-10)

Owner, 2026-11-10: «دربه حسب الستاندر لكي تكون كفائته عاليه». Every round follows this page. Gate rules v3
(PHASES.md), H1-T (council 2026-11-09) and the pseudo-label protocol (PSEUDO-LABELS.md) still apply.
"Now" is what the code does today. "Gap" is what must change before the next round counts as standard.

| Area | Standard | Now | Gap / fix |
|---|---|---|---|
| Start point | Fine-tune the strongest permissively licensed pretrained recogniser; never train from scratch | PP-OCRv5 Arabic (Apache-2.0); voter from PP-OCRv3 Arabic; L2-SP on | none |
| Synthetic data | OFL fonts; realistic degradations; balanced by script and field type; exact labels | `synth/render.py`: blur, motion blur, JPEG, noise, low-dpi resample, skew, phone perspective, curl, binarisation (fax), shading; `--boost` by kind and tag (amount, date, indic, zeros, bidi, Dr/Cr) | publish the per-batch balance table in each data LICENCES.md |
| Real data | Licence-cleared, labelled by a human or by a trusted text layer | `real_lines.py`: text-layer PDFs (CC BY 3.0 IGO, public domain); split by document | a human-verified real-SCAN dev set (council order, step 3) |
| Splits | Fixed before training; fonts, vocab and seeds disjoint and asserted | SEED_BASE per split; FONT_POOL; vocab disjointness assert; sets sealed (`sets_v3.tsv`) | none |
| Optimiser | Fixed seeds; warm-up then cosine decay; EMA or checkpoint averaging | AdamW, OneCycle (10% warm-up, cosine); EMA 0.999; WiSE-FT blends; `--seed` | none |
| Precision | fp16 mixed precision where the T4 supports it | fp32 | add `torch.autocast(fp16)` + GradScaler, CTC in fp32; check parity before use |
| Model selection | Early stopping on devf | best epoch on a train-font val slice; devf used afterwards (alpha sweep, dev comparison) | select the epoch on a devf subset (devf only, never calibB or gateB) |
| Ablations | Same seeds, steps and data size across arms; success criteria written before the run | similar but not identical crop counts (t3, t3b, t4) | fix steps per arm; write criteria into the run's decision event first |
| Metrics each round | CER and WER per script on devf and the real dev set; digit error rate (Western and Arabic-Indic); H1 silent numeric per 10k under the deployed vote; ECE of the flag confidence | exact line accuracy, deployed silent / flags, H1, H1-T; since 2026-11-10 `metrics_v3.py` adds CER, WER, digit error rate and ECE per script (results/metrics/) | run it every round |
| Verdicts | One sealed gateB look per winner | rules v3; at most 5 candidates per gate | none |
| Records | Each result is a `fact` with its results file and sha; each recipe is a `decision` | brain events, logged locally | add the results file sha to every fact |
