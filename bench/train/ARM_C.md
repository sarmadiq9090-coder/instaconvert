# Arm C: domain-diverse synthetic text (spec, 2026-11-10)

Why: the owner says «لان الكثير من الناس سوف يستعملونه بمختلف الاختصاصات», so the app must read every
profession's tables, not only bank statements. The corpus ruling is the manager's message of 2026-11-10
11:35 UTC (approved sources below). Numbers stay 100% synthetic. Labels are exact (the generator's truth).

## 1. Document families (one template each under `synth/templates/`; mixed ar/en in every family)
Existing: statement and ledger, invoice, letter, memo. New:
- receipt: retail, restaurant, utility bill;
- price list and inventory;
- payroll and HR sheet;
- school grade sheet and timetable;
- lab results and prescription-style table (synthetic only);
- BOQ / quantity schedule;
- government form and certificate;
- academic table.

## 2. Field types
Already covered: amounts (Western and Arabic-Indic, separators, Dr/Cr, currencies), Gregorian dates, serials,
references. New:
- Hijri dates;
- times (24 h and ص/م);
- percentages (٪ and %);
- ranges (10–20, ١٠-٢٠);
- units: kg/كغم, m²/م², mg/dl, L/لتر, pcs/قطعة;
- fractions (½, 1/2, ٣/٤);
- codes and IDs (with check-digit shapes);
- grades (A+, ممتاز).

## 3. Vocabulary sources
Order follows the council priority. Each source is pinned (version, commit or date), with source and licence
in `bench/data/sources/corpora.json`; CC BY sources get attribution rows.
- Everyday: Tatoeba "Sentences (CC0)", Common Voice `server/data/ar` (CC0, pinned commit), Arabic Wikinews
  (CC BY 2.5, already in use), UN Parallel Corpus v1.0 (credit the UN, Ziemski et al. 2016).
- Names: Wikidata labels (CC0; given and family names recombined, never a real living person paired with
  transactions), GeoNames Arabic alternate names (CC BY 4.0), CLDR (Unicode-3.0).
- Profession terms: UN, CLDR, and Wikidata items (occupations, medical tests, units, products,
  construction items).

Rejected and never used: Wikipedia and Wikivoyage, Tanzil, OpenITI, Shamela, Hindawi, Tashkeela, KSUCCA,
Gigaword, FineWeb-2, OSCAR, CulturaX.

Disjointness: every corpus token that appears in HELDOUT_*, devf_vocab or gateB_vocab is removed, with an
assertion in `make_rec_data.py`.

## 4. Splits and metrics
- New dev slice `devf2`: devf fonts, fresh seeds (SEED_BASE 6,800,000), every family, about 600 lines per
  family and script.
- `metrics_v3.py --by doc_type` reports CER, WER, the digit error rate (Western and Arabic-Indic) and ECE per
  family and script, so a gain in one family never hides a loss in another.
- Silent numeric per 10k (H1) still comes from the deployed vote on gateB_num.
- The sealed gateB has no new families. A sealed `gateC` per family (gate fonts, fresh seeds) is proposed
  to the council once the generator is frozen, and is never looked at before.

## 5. Ablation and success criteria (written before the run)
- Arm A is the current data. Arm C is the same mix with 50% of the synthetic lines from the new families
  and vocabularies.
- Both arms use the same base, seeds, steps and replay.
- **Success:** on devf2, mean CER per script improves by at least 10% relative, and no family worsens by
  more than max(1 pp, 2 SE) in CER. On devf, no family worsens by more than max(1 pp, 2 SE). The deployed
  numeric H1 on gateB_num stays at 0 silent per language.
- The winner gets one gateB look. gateC comes after the council seals it.
