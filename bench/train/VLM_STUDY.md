# VLM_STUDY: which open readers can be pseudo-label teachers (evaluation only; pre-registered 2026-11-13)

Ordered by the manager on 2026-11-13 (pseudo-label plan, arm B, brought forward because r6w reads only 20.9% of
real Arabic scan lines exactly). Council plan item 7 (`core/council/2026-11-13-max-arabic-accuracy.md`) and the
council protocol in `PSEUDO-LABELS.md`. This file was written before any model was downloaded or run.
**No training happens in this study, and nothing in it can ship.**

## Readers (approved list in PSEUDO-LABELS.md; pinned 2026-11-13 from the Hugging Face API)
| reader | role | revision | card licence | format, size | runs as |
|---|---|---|---|---|---|
| `NAMAA-Space/Qari-OCR-v0.3-VL-2B-Instruct` | teacher candidate | `dabe11e3990176858b26eacfef3ee16fff1d5970` | apache-2.0 | safetensors, 4.43 GB | fp16 |
| `Qwen/Qwen3-VL-2B-Instruct` | teacher candidate | `89644892e4d85e24eaac8bacfd4f463576704203` | apache-2.0 | safetensors, 4.27 GB | fp16 |
| `Qwen/Qwen3-VL-4B-Instruct` | teacher candidate | `ebb281ec70b05090aa6165b016eac8ec08e71b17` | apache-2.0 | safetensors, 8.89 GB | 4-bit (nf4) to fit 8 GB |
| Tesseract 5 + tessdata_best 4.1.0 `ara`/`eng` | teacher candidate | UB-Mannheim build (version recorded); traineddata sha256 as in `results/realscan_PROVENANCE.md` | Apache-2.0 | traineddata | CPU, `--psm 7` |
| ~~`PaddlePaddle/PaddleOCR-VL`~~ | **comparator removed: requires remote code** (manager ruling 2026-11-14) | ~~`dae29965…`~~ | | | |

- Total download about 17.6 GB after the removal (19.7 GB noted before any download, per the manager's 10 GB rule; approved
  2026-11-14). Each model's card
  and LICENSE are saved next to it, with the sha256 of every weight file. safetensors only; no `.bin`/pickle.
- Hardware: the local RTX 2070 8 GB, only while ARM_F is not training on it. Budget: at most 6 GPU h in total.
- Fixed decoding for every VLM: greedy, `max_new_tokens` 160, one fixed prompt per language
  ("Read the text in this image exactly as written. Output only the text."; the same sentence in Arabic for Arabic
  lines), the crop at its stored size (height 48) upscaled ×2 with Lanczos. Prompts and settings never change
  after the first line is read.

## Amendment before the study (2026-11-14; nothing read yet)
- **Comparator removed: requires remote code.** PaddleOCR-VL ships its own Python model code (`modeling_paddleocr_vl.py`
  and three more files) and loads only with `trust_remote_code`. The manager refused running downloaded code on the
  owner's PC; it was only a comparator (the PaddleOCR family is never a teacher). Its downloaded files were deleted
  without being run.
- **Stock classes only.** Every remaining VLM must load with stock `transformers` classes and `trust_remote_code=False`,
  in one pinned environment (`ic-train/.venv-vlm`: transformers 4.57.6, accelerate 1.12.0, bitsandbytes 0.48.2,
  torch 2.9.1+cu128). Checked before the study: the configs name `Qwen2VLForConditionalGeneration` (Qari v0.3) and
  `Qwen3VLForConditionalGeneration` (Qwen3-VL-2B/4B), with no `auto_map` and no `.py` files in the repos. A model that
  fails to load that way is dropped and reported, not patched.
- **Load check done 2026-11-14 (CPU, offline, `trust_remote_code=False`):** Qari v0.3 → `Qwen2VLForConditionalGeneration`
  + `Qwen2VLProcessor`; Qwen3-VL-2B and -4B → `Qwen3VLForConditionalGeneration` + `Qwen3VLProcessor`; every checkpoint tensor
  loads (0 missing, 0 unexpected keys) for all three. No line was read. Record: `ic-data/models-vlm/native_load_check.json`.
- The study runs on the RTX 2070 only after ARM_F (F1, F2) and INDIC_CRNN_V2, never while a training run uses the GPU.

- **realscan** (all 1,975 lines: CORD 791 EN human truth, Yarmouk 1,184 AR auto-aligned). Caveat, decided now:
  the Yarmouk lines were accepted only where **Tesseract** matched the page truth, so Tesseract's realscan-AR
  numbers are biased upward. Tesseract is compared with the others on devf, and on realscan-EN (CORD), only.
- **devf subset:** the first 1,000 Arabic and the first 500 English devf + devf_vocab lines in sha256(id) order
  (fixed now; about 1.5 h per 2B VLM on the 2070 is the reason for a subset).

## Measures (per reader, per set and language)
- Exact line % and CER after the label normalisation of `make_rec_data.normalise` (tashkeel and tatweel removed),
  as `metrics_v3.py` scores our own readers. The same numbers for armE05, r6w and t2 on the same lines.
- **Pairwise agreement** for every pair of readers, on the protocol's comparison (NFC + whitespace cleanup only):
  - agreement rate (coverage) = share of lines where both read exactly the same;
  - agreed-and-wrong rate = share of agreed lines that differ from the truth, with its one-sided 95%
    Clopper-Pearson upper bound;
  - reported on all lines and on **digit-free lines** (no Western or Arabic-Indic digit, Dr/Cr or currency token),
    because arm B keeps only digit-free lines.
- Unrelated pairs (the only pairs that may teach): Tesseract × {Qari v0.3, Qwen3-VL-2B, Qwen3-VL-4B}.
  Qari v0.3 × Qwen3-VL are reported but treated as RELATED (the same Qwen-VL lineage).

## Pre-registered conclusion rule (the only output that feeds ARM_B)
An unrelated pair qualifies as arm B's teacher pair if, on digit-free Arabic lines of devf subset + realscan
(realscan-AR counted only for pairs without Tesseract, given the caveat above; with Tesseract, devf only):
1. agreed-and-wrong CP95 upper bound ≤ **1.0%**; and
2. agreement rate ≥ **20%** (otherwise too few lines get labels to be worth a GPU run).

Among qualifying pairs, the one with the highest agreement rate is chosen; ties go to the pair with the lower
agreed-and-wrong rate. If no pair qualifies, arm B is not run and the numbers go to the council.

## Records
`results/vlm_study.json` (per-reader and per-pair numbers, model revisions, file sha256s, prompt text, hardware,
wall time); a brain fact with its sha256. No gateB look, no gate data, no owner files, no online services.
