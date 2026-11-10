# Pseudo-labels from open readers: candidates and protocol (DRAFT, 2026-11-10)

Status: preparation only. The licence ruling belongs to the manager and the council (owner delegation
2026-11-10). No labelling run starts before the approved list arrives. Commercial OCR/LLM services and
Gemini outputs are excluded (owner, 2026-11-10).

## Candidates (format, size, T4 throughput)

Sources: the Hugging Face API and model cards, read 2026-11-10 (revision = repo sha). The licence tags are
**not verified here**. The council verifies them. "est." means a memory-bandwidth estimate for a T4 in fp16
(T4 has no bf16 or FP8, so 7-8B models need 4-bit). Page = a dense A4 page; line = one cropped line.

| reader (revision) | HF licence tag | format | params | T4 per page / per line | Arabic evidence (card) |
|---|---|---|---|---|---|
| Nuqta-Arabic-OCR-4B (`6a8cdd62`), base Qwen3.5-4B | apache-2.0 | safetensors, GGUF | 4.75 B | est. 3-5 s/page batched; 5-15 lines/s | KITAB-Bench CER 0.106 |
| absir-arabic-ocr-1.6B (`71761668`), base LFM2.5-VL | `lfm1.0` (custom) | safetensors | 1.6 B | est. 1-2 s/page | KITAB CER 0.046 (no tags) / 0.073 |
| PaddleOCR-VL-1.6 (`132c45f5`), base ERNIE-4.5-0.3B | apache-2.0 | safetensors | 0.96 B | est. 1-2 s/page; 30-80 lines/s | "multilingual"; Arabic not confirmed in card |
| Qari-OCR-0.4.0-VL-4B (`aa65b4a4`), base Qwen3-VL-4B | apache-2.0 | safetensors (+1 .bin to check) | 4.4 B | est. 3-5 s/page | CER 0.122 own set; printed Islamic texts only |
| arabic_PP-OCRv5_mobile_rec (`33d91636`) | apache-2.0 | safetensors / pdiparams | 5.6 M | est. 500-2,000 lines/s | line acc. 81.3% (weak; fast second vote) |
| Qwen3-VL-4B/8B, Qwen3.5-4B/9B | apache-2.0 | safetensors | 4-9 B | 8-9B need 4-bit | Qari card: Qwen3-VL-4B CER 0.49 (weak) |

Excluded by format or obvious licence: MinerU2.5 (AGPL), arabic-large-nougat (GPL-3.0), Nougat and
Baseer-Nakba (non-commercial), HunyuanOCR (custom), Qwen2.5-VL-3B/72B and their fine-tunes (Qwen custom
licences), EasyOCR (pickle only). docTR has no Arabic model, and olmOCR-2 is English-only and FP8.
**No card reports Arabic-Indic digit (٠-٩) accuracy**, so it is measured here first (step 2).

## Protocol

1. **Inputs.** Allowed: synthetic pages from `bench/train` (OFL fonts), and public-domain or permissively
   licensed scans whose source licence is recorded per document (as in `real_lines.py`: World Bank CC BY 3.0
   IGO, IRS public domain). Never the owner's or users' files, and never any gate or dev item.
2. **Calibrate before use.** Run each approved labeller on a fresh **labelled** synthetic set (new seeds,
   devf fonts; not calibB or gateB). Measure line exact accuracy, and Western and Arabic-Indic digits
   separately. Then measure the precision of the **agreeing pair**: among lines where both labellers agree,
   the share that is wrong. Use a pair only if that share is ≤ 0.2% per language and digit class
   (CP95 upper bound).
3. **Acceptance per line.** Keep a line only if both conditions hold:
   - (a) two **independent** labellers from different model families agree exactly after `normalise()`
     (for example Nuqta-4B [Qwen] with PaddleOCR-VL [ERNIE] or PP-OCRv5);
   - (b) for numeric content, `numparse` gives the same value from both reads, and the page's totals and
     running-balance checks reconcile, or the line holds no number.

   Our own models (r6w, t2 ...) are never labellers, because they would learn their own errors.
   Disagreement means the line is dropped, never voted or majority-picked.
4. **Provenance.** Every accepted line records the labeller ids and revisions, the sha256 of each labeller's
   weights, the source document, its licence and the page. Datasets are private on Kaggle, with a
   LICENCES.md.
5. **Use.** Pseudo-labelled lines are training data only. The dev sets stay labelled by the generator or the
   PDF text layer. Selection happens on devf and realdev. Verdicts come only from sealed gateB: the deployed
   H1 rule for numbers and H1-T for text, both unchanged. Nothing is ever tuned on a gate set.
6. **Budget.** Estimate: Nuqta-4B labels about 700-1,200 pages per T4 hour, and PP-OCRv5 adds very little.
   Throughput is measured on 50 pages before any batch is sized.
