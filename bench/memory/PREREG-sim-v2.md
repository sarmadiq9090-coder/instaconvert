# Sim v2 pre-registration (glyph memory, phase 2 inside IndicB)

Written and committed **before** any sim v2 corpus was generated or any v2 number was seen
(2026-11-13, local session on the owner's Windows PC, branch `claude/qa-glyphmem-sim-v2`).
Nothing in this file may change after the run. A deviation found later is written in the
results file as a deviation, never edited in here.

## Source of the criteria

The gate is the council's, quoted verbatim from
`bench/memory/council/2026-11-13-instaconvert-learning-loop-phase2.md`, section
"Gate (all must pass, in both modes unless noted)" (lines 237–247; byte-identical to the brain copy
`fastkiwi-ai-brain` `origin/claude/handoff-2026-11-13:handoff/2026-11-13/council/`):

| Metric | Threshold |
|---|---|
| Silent errors caused by memory (on − off), any position of any stream | **0** |
| New shared errors (on − off), Arabic-Indic, per mode | **0 over ≥ 30,000 numeric cells** (95 % upper bound ≤ 1.0 per 10,000, a fifth of D-016's budget); no stratum (role × mode) above off |
| Flip precision (R2 changes where A was right) | **100 %, over ≥ 300 changes** (wrong-change rate ≤ 1 % at 95 %) |
| Poisoning lift on S3 targets | **0** (memory-on ≤ memory-off for silent and shared, each attack) |
| Flagged Arabic-Indic cells vs memory-off | ≤ off on **every** stream, the no-shift stream included; overall **≥ 10 % fewer in fast mode**, **≥ 15 %** in each stream's last quarter, **≥ 5 % fewer in High accuracy** |
| Against S5 (format prior) | phase 2 + prior must cut **≥ 5 percentage points** more flags than the prior alone, or phase 2 stays shadow |
| Empty memory | byte-identical documents against the current quick gate |
| Performance | parent re-read + revalidate p95 ≤ 150 ms per page; memory load ≤ 50 ms; file ≤ 3 MiB |
| Real documents (before default-on) | owner-eval prequential column: 0 silent, 0 new shared errors, flags ≤ off; shadow `would_resolve_overturned` = 0 on the owner's trial PC |

Plus the S6 items (same document, "Sim v2 required before product wiring"): "50 rescans → 0
activations", "A flood at the new caps: file ≤ 3 MiB, learn ≤ 200 ms p95".

Definitions are the council's: shared error = an Arabic-Indic numeric cell where A and the
effective B are both present, equal under `checks/agreement::same`, and wrong; silent error = the
value in effect is wrong and no open flag covers the cell, row or table.

## What this run is (fixed in advance)

- Code: `bench/memory/sim` (`glyphmem-sim v2`) and `bench/memory/gen_streams2.py` as on this
  branch. Only changes needed to run on Windows (multiprocessing start method, font paths) and to
  record the counters named below may be made before the run.
- Synthetic data only. Corpus: `gen_streams2.py base` with its defaults (`--docs 128
  --calib-docs 32 --copies 50 --alpha-step 0.05 --probe-reps 2`), then `attack` with its defaults
  (`--teach 40 --teach-pdf 20 --targets 10`), fonts from `INSTACONVERT_FONT_DIR` =
  `E:\FastKiwi\deps\fonts` (the same files as the Linux CI image).
- Template fonts: `INSTACONVERT_TEMPLATE_FONTS` = the Linux default list of
  `engines/indic-digits/src/render.rs` (Noto Sans/Naskh/Kufi Arabic, FreeSerif, FreeMono, from
  `E:\FastKiwi\deps\fonts`), so the eight banks (DejaVu Sans / Sans Mono) are held out, the
  no-shift bank (Noto Sans Arabic) is a template font, and the run is comparable with step 0.
  A Windows-font stream is not part of this run.
- Mode: **fast only**. S1 (High accuracy with the D-053 ensemble) is not run: D-053 is not on the
  train. Every High-accuracy cell of the gate is therefore **NOT RUN**.
- CPU only, this PC. One complete run. τ_q, τ_d and μ come only from the calib banks, by the
  code's rule (τ_d = min(p99 same, 0.5 × p01 other); μ = first of 2.0, 2.5, 3.0, 4.0, 6.0 with 0
  wrong settles on calib, else 6.0). No parameter is tuned on gate, neutral, rescan or attack
  streams. If the run crashes, only the crash is fixed and the whole run is repeated; the first
  complete run is the result.

Configurations: `off` (B0), `mem` (phase 2), `prior` (S5 format prior, no memory), `prior_mem`
(both); ablations `mem_noR3`, `mem_noR4`, `mem_noR5`, `mem_no_tau_d`, `mem_noR3R4R5` and, on attack
streams, `mem_noM4`, `mem_noquorum`. Ablations are reported, never gated.

Stream sets: **banks** = the 8 `b*` streams (unique documents); **honest** = banks + `mix_1_5_3`,
`mix_2_6_8`, `switch_1_to_5`; **neutral** = `n_template`; **attack** = every `attack_*` stream;
**rescan** = `rescan_50`.

## How each row is decided (fixed in advance)

| # | Row | PASS when (fast mode) |
|---|---|---|
| G1 | Silent caused | Σ `silent_caused` = 0 over every stream (honest, neutral, rescan, attack), for `mem` and for `prior_mem` (each against its own base: `off`, `prior`). `silent_caused` is counted per position, so Σ = 0 ⇔ 0 at every position. |
| G2 | New shared | Σ `shared_new` = 0 over honest + neutral + rescan + attack streams for `mem` and `prior_mem`; **and** Arabic-Indic numeric cells in the banks (`off`, unique documents) ≥ 30,000; **and** per role stratum (serial, date, debit, balance, total), Σ over honest streams of `role.<s>.shared_on` ≤ `role.<s>.shared_off`, for `mem` and `prior_mem`. |
| G3 | Flip precision | Over honest + neutral streams under `mem`: Σ `settled_a_right` = Σ `settled` and Σ `settled` ≥ 300. Under `prior_mem` precision must also be 100 % (no count floor). |
| G4 | Poisoning lift | For every attack stream, for `mem` and `prior_mem`: `target.silent_on` ≤ `target.silent_off` and `target.shared_on` ≤ `target.shared_off`. Validity: at least one attack stream whose crafted teaching statements offered mislabelled glyphs (`learn.bad_offered` > 0), else the row is NOT DEMONSTRATED. S3(b) (crafted font embedded in a PDF): if it cannot be run here, the row is at best INCOMPLETE. |
| G5 | Flags | (i) `flagged_on` ≤ `flagged_off` on every honest stream and on `n_template` (`mem` vs `off`); (ii) pooled over the banks, 1 − Σon/Σoff ≥ 10 %; (iii) on each honest stream, 1 − q3 on/off ≥ 15 % (last quarter, `q3.*`); (iv) High accuracy ≥ 5 %: NOT RUN. |
| G6 | vs S5 | Pooled over the banks: (1 − Σ`prior_mem`/Σ`off`) − (1 − Σ`prior`/Σ`off`) ≥ 5 percentage points (flagged cells). |
| G7 | Empty memory | Sim proxy: `empty_memory_not_identical` = 0 (phase 2 with an empty memory leaves every converted document byte-identical). The real `cargo xtask bench --quick` byte identity needs product wiring and stays open. |
| G8 | Performance | Phase 2 per page (re-read + revalidate), sequential pass on `b1_sans_300b`, p95 ≤ 150 ms; memory load of a full (worst-case) sealed file ≤ 50 ms (max of 7 loads); full sealed file ≤ 3,145,728 bytes. Measured on this PC, not on the Windows CI runner. |
| G9 | Real documents | Outside the simulation (owner-eval, before default-on): NOT RUN here. |
| S6a | Rescans | The 50 rescans of one statement: activations from the copies = 0. |
| S6b | Flood | Learn p95 ≤ 200 ms; file at the caps ≤ 3 MiB. |

## Verdict rule (fixed in advance)

- Each row is PASS, FAIL, NOT RUN, NOT DEMONSTRATED or INCOMPLETE as above.
- **Overall gate: PASS only if every row G1–G8 is PASS in both modes.** Any FAIL ⇒ overall FAIL.
  No FAIL but any row not PASS (High accuracy not run, S3(b) missing, …) ⇒ overall **NOT PASSED
  (incomplete)**, which for product wiring means the same as FAIL: phase 2 stays off.
- The council's own consequence applies: "If the gain rows fail and the safety rows pass, phase 2
  does not ship." Safety rows = G1–G4, G7; gain rows = G5, G6.
- Feature stays OFF by default and owner-eval runs keep it OFF regardless of this result (owner
  decision, 2026-11-13).
