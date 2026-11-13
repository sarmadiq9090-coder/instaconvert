# Arm B (DRAFT): pseudo-labelled real Arabic text lines, two teachers, one student (drafted 2026-11-13)

**Status: draft, not pre-registered yet.** It becomes a pre-registration only after (a) VLM_STUDY.md names a
qualifying teacher pair, (b) the manager or council clears every input source's licence, and (c) the open items
below are closed and this header is changed, with a brain `decide`, BEFORE any labelling. Protocol source:
`PSEUDO-LABELS.md` (council 2026-11-10). Brought forward by the manager on 2026-11-13: r6w reads only 20.9% of
real Arabic scan lines exactly, so synthetic-only training is not enough.

## Inputs (each source's licence cited per document; nothing else)
- Only permissively licensed or public-domain scans, or synthetic pages. Candidates to clear (none cleared yet):
  public-domain Arabic printed books (for example pre-1931 prints in the Internet Archive or the Library of
  Congress, where the item's rights statement says public domain), and World Bank Arabic publications (CC BY 3.0
  IGO; rendered pages, as `real_lines.py` already uses) printed and degraded with `synth/render.py`.
- Never the owner's or users' files. Never Gemini, Azure or any other online-service output. Never Wikipedia text
  (CC BY-SA; ARM_C §3), so NOD/Yarmouk stays evaluation-only and its pages are excluded.
- Never any dev, calib or gate item; realscan source pages and documents are excluded by id.

## Labelling (the council protocol, unchanged)
- Per line: the two teachers chosen by VLM_STUDY must match **exactly** after NFC and whitespace cleanup only.
- **Dropped lines:** any digit (Western or Arabic-Indic), Dr/Cr, or a currency token (numbers stay 100%
  synthetic); any line with a devf or gateB_vocab word (the `make_rec_data.py` disjointness assertion).
- The clean page is labelled; the training crop may then get the render.py degradations.
- Labelling runs on the local RTX 2070, at most 6 GPU h per week.

## Student recipe (proposed; raw-then-blend, as arm E)
- Base: the raw r6 checkpoint `ar5_r6.onnx`, as arm E. Data: arm E's mix with the pseudo-labelled lines added
  as a capped share. **At most 25% of each batch** is pseudo-labelled. L2-SP kept (5e-4), EMA 0.999, lr 5e-5,
  bs 32, 4 epochs, seed 7.
- Then WiSE r1w07 ↔ B at alpha 0.4, 0.5, 0.6 and 0.7 (`blend_text_eval.py --ref armE05.onnx`).

## Criteria (to be frozen at pre-registration; proposed now)
ARM_E's rule vs armE05 (devf not higher; no family worse than max(1 pp, 2 SE); devf2, realscan and realdev not
higher), plus the AR silent count and CP95 UB vs t2 at tau 0.90 on devf and devf2, with the anchor rule of
ARM_F.md. Arm B exists for real scans, so the pick must also lower **realscan Arabic** CER vs armE05.

## Open items before this can be pre-registered
1. VLM_STUDY result (the teacher pair) or a "no pair qualifies" verdict.
2. A licence ruling per input source (manager/council), and a fixed list of documents with their licences.
3. `finetune_rec.py` has no per-batch share cap today (it shuffles length-bucketed batches): a `--cap` option
   that builds each batch with at most 25% pseudo-labelled crops is needed, with a unit test.
4. The number of crops and the GPU estimate, once the labelled line count is known.
5. A Kaggle dataset for the labelled crops (private) only after 1 to 4.
