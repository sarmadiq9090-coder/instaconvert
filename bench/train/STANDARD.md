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
| Precision | fp16 mixed precision where the T4 supports it | `--amp` (2026-11-11): fp16 autocast forward, fp32 log-softmax + CTC, GradScaler; RUN key `amp` | validate on the next GPU run (same seed with and without, compare devf CER) before making it default |
| Model selection | Early stopping on devf | `--sel` (2026-11-11): epoch selection on a DEV set (asserted not calib/gate); RUN key `sel` = a private dataset of a devf/devf2 subset | upload the devf subset dataset and code.tar with the next run |
| Ablations | Same seeds, steps and data size across arms; success criteria written before the run | similar but not identical crop counts (t3, t3b, t4) | fix steps per arm; write criteria into the run's decision event first |
| Metrics each round | CER and WER per script on devf and the real dev set; digit error rate (Western and Arabic-Indic); H1 silent numeric per 10k under the deployed vote; ECE of the flag confidence | exact line accuracy, deployed silent / flags, H1, H1-T; since 2026-11-10 `metrics_v3.py` adds CER, WER, digit error rate and ECE per script (results/metrics/) | run it every round |
| Verdicts | One sealed gateB look per winner | rules v3; at most 5 candidates per gate | none |
| Records | Each result is a `fact` with its results file and sha; each recipe is a `decision` | brain events, logged locally | add the results file sha to every fact |

## Pre-registered runs (criteria written before each run; never changed after results)
- arm C: ARM_C.md · arm C2: ARM_C2.md · arm D: ARM_D.md · arm E: ARM_E.md (2026-11-12) · arm F: ARM_F.md (2026-11-13; seed 8 fp32/fp16 + E/F soup, vs armE05) · arm G: ARM_G.md (2026-11-13; Arabic-Indic digit boost, vs armE05) · arm V6M pilot: ARM_V6M.md (2026-11-13; PP-OCRv6-medium + Arabic head, 2 h pilot with stop rule) · VLM_STUDY.md (2026-11-13; teacher study, evaluation only) · arm B: ARM_B.md (draft, not yet pre-registered) · INDIC_CRNN_V2.md (2026-11-13; app indic-crnn `٬`/`٫` and 4-digit years) · INDIC_CRNN_V3.md (2026-11-14; 15 new font families, style augmentation, held-out-font selection, vs v1) · INDIC_CRNN_V4.md (2026-11-14; heavy faces, bold separator pairs, init v3; decided on the new sealed indic_devf_v4) · INDIC_APP_V5.md (2026-11-14; app-level adoption test v1 / v4-all / v4-dates on sealed set A, guard commit pinned before scoring) · owner round: OWNER_ROUND.md (not run)
