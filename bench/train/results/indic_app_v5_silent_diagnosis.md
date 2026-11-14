# INDIC_APP_V5: silent-cell diagnosis (read-only, 2026-11-14)

Data: the INDIC_APP_V5 harness runs (app df03f78, `--script indic`, one cell per document) on sealed set A. Set A's
one-shot decision (v1 stays) is unchanged. Nothing was trained or retuned. Details per cell, with each crop's replayed
degradations (every listed crop re-renders byte-identically from its seed): `indic_app_v5_silent_diagnosis.json`.

## Silent cells (accepted, wrong)
| run | non-empty silent | empty silent (both readers returned nothing) |
|---|---|---|
| v1, pinned OFL templates | 9 | 34 |
| v1, shipped Windows templates | 22 | 35 |
| v4-all | 14 | 24 |

Causes of the non-empty ones:
- **Fragments read as 0** (v1 4, shipped 3, v4 7): both readers return only "0", "00", "-000" or "2" from a degraded
  amount (thin ink, curl, stamp, low resolution); the value 0 passes every check.
- **Same wrong digit in both readers** (v1 2, shipped 16, v4 6), e.g. 422,571,394 -> 433,571,394; 21/02/2030 ->
  21/02/2020; 2002/03/27 -> 2002/02/27. With the shipped Windows templates IndicB copies IndicA's misreads far more
  often (16 vs 2).
- **Decimal mark lost by both** (v1 2, shipped 2): 459.512 -> 45512, 945.828 -> 945828 (IQD); legal integers.
- **Joint separator swap with a leading 0** (app5-0001033 in all three runs, and app5-0004080 in the shipped-template
  run, 542,250 USD -> `٠٥٤٢٫٢٥٠`): same pattern as the guard escape already with its author. Not worked on here.

## Would the real app flag them?
- **Empty reads: mostly not.** `checks/agreement/src/lib.rs:85-86` skips a cell whose reads are all empty.
  `checks/numbers/src/lib.rs:416-429` flags an empty money cell only for a Balance column, an Amount in a table that is
  not a balance table, or text-layer ink. An OCR cell has a tight-ink box (`crates/pipeline/src/assemble.rs:209-238`)
  but the ink is not recorded on the reads; only text layers get `text-layer-ink` / `pipe_cell_no_layer`
  (`assemble.rs:224-230`, `:830-851`). So an inked Debit, Credit, Date or Serial cell read as nothing is accepted
  blank in a real document too.
- **Non-empty: only where row context exists.** A wrong debit, credit or balance breaks the running balance
  (`checks/balance/src/lib.rs:29` `bal_row`), a wrong amount a printed total (`checks/totals/src/lib.rs:16`); dates can
  hit `date_back` / `date_outlier` (`checks/dates/src/lib.rs:43-45`), serials `ser_gap` / `ser_dup` / `ser_back`
  (`checks/serials/src/lib.rs:23-26`). None of this exists in a plain list without a total, and a misread date that
  stays in order passes.
- Tesseract cannot be the third vote for Arabic-Indic digits: its `ara` model prints only ٠ and ١
  (`crates/models/src/lib.rs:121-122`).

## Ranked flag-only fixes (catch = silent cells caught; cost = accepted-correct cells newly flagged)
Thresholds were not fitted on set A: A uses the app's existing `agreement::TAU` 0.90; B, C, D have no threshold.
Costs are also measured on the V4 selection set `indic_sel4` (4,000 crops, harness, pinned templates).

1. **C: ink present but every read empty -> flag** (OCR cells with a tight-ink box). Set A: catches 34/34 (v1),
   35/35 (shipped), 24/24 (v4) empty silent cells at 0 cost (every crop has a number); sel4: 3/3 at 0 cost. Needs a
   fresh blank-cell set (ruled cells with specks, ticks, stamps) to bound false alarms before shipping.
2. **D: an OCR amount whose value is 0 -> flag.** Set A: v1 3, shipped 2, v4 7 caught, cost 0; sel4 cost 0. Real zero
   amounts ("0.000") are rare but exist: needs a fresh check on statements with zero lines.
3. **A: agreed Indic read with IndicA p_min < 0.90 -> flag.** v4: catches 8 of 14 non-empty, costs 42 of 654
   auto-correct (6%; sel4: 14 of 475, 3%). v1: catches 9/9 (shipped 22/22) but costs 167 of 206 (81%; shipped 333/369;
   sel4 140/220): with v1 it turns almost every accepted cell into a flag. A+C+D with v4 leaves 2 silent cells (a date
   21/02/2030 -> 2020 at p 0.98 and a 12-digit serial), both of the kind row context can catch. The floor needs a fresh
   selection set before it is fixed.
4. **B: IndicA CTC alternatives present -> flag.** Weaker and dearer than A (v4: 7 caught, 91 lost). Not recommended.
5. **Tesseract third vote:** not viable for Arabic-Indic digits (above).

Shipping order suggested by the numbers: C (closes the largest class, the empty silent cells, at no measured cost),
then D, then A once IndicA is good enough for its cost (v4-like), each behind a fresh false-alarm measurement.
