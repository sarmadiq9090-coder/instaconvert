# Owner-documents round (pre-registered 2026-11-10; NOT run yet)

The owner's decision of 2026-11-10 (brain 20261110T162244Z, relayed by the manager) allows evaluation and
training on the owner's own documents. The round starts only after:
- the owner confirms in this session;
- the manager names the private Kaggle dataset (`fastkiwi-owner-docs`).

## Safeguards
- Data is read only inside this container or in private Kaggle notebooks.
- No document text, names, amounts or file names ever appear in logs, notebook output, commits, brain
  events or messages. Only counts and metrics are reported.
- `owner_lines.py`:
  - document ids are sha256(bytes)[:12];
  - no page renders are saved;
  - only line crops and their text are written, into a separate PRIVATE Kaggle dataset.
- Truth comes only from text-layer PDFs (pdf_labels strict rules). Scans and photos are only counted. They
  can be pseudo-labelled later under PSEUDO-LABELS.md, and every line with a digit is dropped unless it comes
  from a text-layer PDF.
- The split is by document. ownerdev holds about 30% of the documents (the truth-bearing PDFs with the most
  lines) and is never trained on.
- Owner-dev metrics are internal only: never published, never in bench/accuracy.json.

## Recipe
- Candidate: r6w, fine-tuned on ownertrain lines plus replay. Owner lines are at most 25% of each batch, so
  replay is at least 75%: armC pool, r6 data, real3.
- lr 2e-5, L2-SP 5e-4, EMA 0.999, seed 7; the same steps as arm C2.

## Criteria (vs r6w; written before the run)
The candidate is **eligible** if all of these hold:
1. **ownerdev:** pooled CER per script is lower than r6w's (the purpose of the round).
2. **devf:** pooled CER per script is not higher (this protects the numeric path).
3. **devf2, realscan, realdev:** pooled CER per script is not higher.
4. **No family worse:** no family on devf2 or devf worsens by more than max(1 pp, 2 SE) (paired bootstrap).

If the raw candidate fails, WiSE blends with r6w at 0.3, 0.5 and 0.7 are checked under the same rule
(`blend_text_eval.py` with ownerdev added). Pick: the largest mean relative CER gain on ownerdev + realscan +
realdev. The pick gets one gateB look (H1-T through the app path, paired with t2).
