# Arm V6M: PP-OCRv6-medium with a trained Arabic head, 2-hour PILOT only (pre-registered 2026-11-13)

Ranked #4 in the council plan (`fastkiwi-ai-brain/core/council/2026-11-13-max-arabic-accuracy.md`). Only the pilot
is pre-registered here; the full run (6 to 8 GPU h) needs the pilot to pass its stop rule and its own
pre-registration. This file was written before any V6M work.

## Licence (checked 2026-11-13, before anything else)
- Weights: `PaddlePaddle/PP-OCRv6_medium_rec_onnx` on Hugging Face, the official PaddlePaddle organisation,
  revision `50c7eacafc52fa7bcf4194e8cd08e46f8558504b` (last modified 2026-06-18). The model card YAML says
  `license: apache-2.0`. File `inference.onnx`, 76,554,979 bytes, sha256
  `9c09abf0957f7968c7586464b7397b84ad2387a0497a351af40e9acc71b673ba` (from the HF LFS pointer; re-checked after
  download).
- The Paddle-format card `PaddlePaddle/PP-OCRv6_medium_rec` (revision `e5a92bcbc5cc1b494628e458d267778f0704fd7c`)
  also says `license: apache-2.0`; its card links the PaddleOCR repo (Apache-2.0) and the technical report
  arXiv 2606.13108.
- ONNX only (no pickle), as CLAUDE.md requires. The card and LICENSE are snapshotted next to the downloaded file
  when it is fetched.
- The model has **no Arabic head**: its dictionary is Chinese/English. The Arabic head is ours.

## Pilot recipe (Kaggle T4, about 2 GPU h)
1. **Head:** replace the CTC head's last MatMul + bias with one column per class of `base_ar5.onnx`'s
   `character` list (blank + the PP-OCRv5 Arabic dictionary + space), initialised N(0, 0.01), bias 0; the blank
   column copies the original blank column. A small tool `replace_head.py` (to be written and reviewed before the
   pilot; same idea as `extend_vocab.py`) does this and sets the `character` metadata. The logits tensor name is
   read from the graph and recorded.
2. **Run** (the t1 recipe, which already trained a new-dictionary head well):
   `RUN = dict(name='v6m_pilot', data=[['rec-r8', 80000], ['rec-armc', 60000], ['rec-train', 60000]],
   base='v6m_ar.onnx', logits='<from step 1>', epochs=6, lp_epochs=1, lr=2e-4, l2sp=1e-4, ema=0.999, bs=32,
   hours=1.6, workers=8, seed=5)`
   - `hours=1.6` stops after the epoch that passes 1.6 h, so the pilot ends near 2 GPU h. Epoch selection: the
     train-slice default.
   - fp32 unless ARM_F's AMP verdict has passed by then (then `amp=True`, stated in the launch file).
   - Train data only: rec-r8, rec-armc and rec-train hold TRAIN fonts and TRAIN seeds. No dev, calib or gate data.
3. A model dataset `fastkiwi/instaconvert-v6m-base` (private) holds `v6m_ar.onnx`, its sha256, the card and the
   Apache-2.0 notice.

## Stop rule (decided now; never changed after the pilot)
The full V6M run may be pre-registered only if **both** hold for the pilot's exported model, evaluated on the
PC CPU with `metrics_v3.py` on devf:
1. Arabic pooled CER ≤ **0.08214**, which is t2's devf Arabic CER (`results/metrics/t2_devf.json`; t2 is the
   current independent text voter); and
2. the val exact score rose in the last pilot epoch (the model was still learning when the pilot stopped).

Otherwise V6M stops here, and the result is recorded with its numbers.

**Report regardless of the outcome (no criterion):**
- devf and devf2 Arabic CER, exact line accuracy, and digit error (Western and Arabic-Indic);
- CPU latency per line (4 threads) next to armE05's;
- the error overlap with armE05 on devf Arabic: the share of armE05's wrong lines that V6M also reads wrong.
  This is the decorrelation the council wants from a voter;
- AR silent count and CP95 UB of armE05 voted with V6M instead of t2 (devf and devf2, tau 0.90), next to armE05 + t2.

## Then
- No gateB look (O3b first; council 2026-11-13).
- A full run would be about 6 to 8 GPU h: it needs its own pre-registration file and a free quota week.
