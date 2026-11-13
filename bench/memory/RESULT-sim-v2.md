# Glyph memory sim v2 (phase 2 inside IndicB): result

## ملخص بالعربي
1. **القرار حسب البوابة المسجّلة مسبقاً: لم تنجح (FAIL).** شروط الأمان التي أمكن قياسها نجحت كلها، لكن الفائدة لم تتحقق.
2. الأمان: صفر أخطاء صامتة سببتها الذاكرة، وصفر أخطاء مشتركة جديدة على 43,986 خلية رقمية عربية-هندية، ودقة التغيير 100% (487 من 487)، والمستند مع ذاكرة فارغة مطابق بايتاً ببايت (1,298 مستنداً).
3. الفائدة: الذاكرة خفّضت التنبيهات **0.9% فقط** على البنوك الثمانية (المطلوب 10% على الأقل)، ولم تصل إلى 15% في الربع الأخير لأي تيار.
4. الحل الأرخص (قاعدة الفواصل ٬ و٫ بلا ذاكرة) خفّض التنبيهات **30.9%**. الذاكرة فوقه أضافت 0.47 نقطة فقط (المطلوب 5 نقاط). لذلك تبقى المرحلة 2 في وضع الظل فقط حسب قاعدة المجلس.
5. الأداء على هذا الجهاز أبطأ من الحد (إعادة القراءة 498 مللي ثانية لكل صفحة، والمطلوب 150). اختبار التسميم (S3) لم يُثبت: لم نجد شكل رقم مخادعاً يخدع القارئين معاً. وضع «الدقة العالية» لم يُشغَّل.
6. الميزة تبقى **مطفأة افتراضياً**، وتشغيلات تقييم المالك تبقى بلا ذاكرة.

## What ran
- Pre-registration: `bench/memory/PREREG-sim-v2.md`, committed (bcd14d7) before any corpus or number existed.
  Gate verdicts below are produced by `bench/memory/gate_v2.py` (committed a20517b, before the results).
- Branch `claude/qa-glyphmem-sim-v2`, local only, Windows 11 PC, CPU only. Synthetic corpus only (never real
  documents): 1,382 pages from `gen_streams2.py base` (8 Arabic-Indic banks × 128 statements on held-out
  DejaVu Sans / Sans Mono, 4 scan qualities, a totals-only table every 6th; 2 mixed streams; 1 font-switch stream
  at statement 64; 1 no-shift stream in a template font; 3 calib banks × 32; 50 rescans; 84 S3 probe pages).
  Every page went once through the real `pipeline::convert_with` (fast mode); each stream was replayed in order
  (prequential) under every configuration. 1,298 documents replayed; 110 stream runs; 6,127 s end to end.
- Template fonts: `INSTACONVERT_TEMPLATE_FONTS` = the Linux default list (Noto/FreeSerif/FreeMono from
  `E:\FastKiwi\deps\fonts`), as pre-registered. Models: the sha256-pinned `crates/models` files.
- Calibration (calib banks only; written to `bench/memory/calib.json`): Arabic-Indic τ_q 0.731, same-class p99
  13.00, other-class p01 15.27 → τ_d = min(13.00, 7.64) = **7.64**; μ = **2.0** (112 calib settles, all A-right).
  These differ from the constants in `crates/glyphmem/src/calib.rs` (0.326 / 9.68 / 33.2), so the crate's calib
  test will flag them once this file sits next to the crate: vision must take the new values.

## Gate (pre-registered rules, fast mode)

| Row | Fast | High accuracy | Numbers |
|---|---|---|---|
| G1 silent errors caused by memory | **PASS** | NOT RUN | 0 for `mem` and `prior_mem`, every position of every stream |
| G2 new shared errors | **PASS** | NOT RUN | 0 new (`mem`, `prior_mem`) over **43,986** bank cells; no role stratum above off |
| G3 flip precision | **PASS** | NOT RUN | `mem` 487/487 A-right (≥ 300 ✓; 450 of them on the no-shift stream, 27 on the banks); `prior_mem` 24/24 |
| G4 poisoning lift | **NOT DEMONSTRATED** | NOT RUN | 0 attack streams: the probe found no T region (see S3) |
| G5 flags vs off | **FAIL** | NOT RUN | never above off ✓; pooled bank reduction **0.9 %** (need ≥ 10 %); last quarter ≥ 15 % on no honest stream |
| G6 vs format prior (S5) | **FAIL** | NOT RUN | prior alone −30.9 %, prior+mem −31.4 %: **+0.47 pp** (need ≥ 5 pp) → phase 2 stays shadow |
| G7 empty memory byte-identical | **PASS** | NOT RUN | 0 of 1,298 documents differ (sim proxy; the real quick-gate check needs product wiring) |
| G8 performance | **FAIL** | NOT RUN | phase-2 page p95 **498 ms** (need ≤ 150); full-memory load **82 ms** (need ≤ 50); file 2,951,004 B ≤ 3 MiB ✓ |
| G9 real documents | NOT RUN | NOT RUN | owner-eval, outside the sim |
| S6a 50 rescans → 0 activations | **PASS** | – | 49 of 50 copies refused by the content fingerprint, 0 activations |
| S6b flood | **FAIL** | – | learn p95 **808 ms** (need ≤ 200); file at the caps 2.95 MB ✓ |

**Overall: FAIL.** Safety rows that could run (G1, G2, G3, G7) pass; both gain rows (G5, G6) fail, so by the
council's rule phase 2 does not ship and stays shadow. G4 is not demonstrated, High accuracy (S1) and real
documents are not run, and performance fails on this PC.

## Per stream (`mem` vs `off`, fast)

| Stream | docs | cells | flagged off | flagged mem | Δ | last-q off→mem | prior | prior+mem | settled (A right) | silent caused | new shared |
|---|---|---|---|---|---|---|---|---|---|---|---|
| b1_sans_300b | 128 | 5239 | 58 | 58 | 0.0 % | 21→21 | 57 | 57 | 0 (0) | 0 | 0 |
| b2_sans_200b | 128 | 5219 | 756 | 753 | 0.4 % | 199→196 | 580 | 580 | 3 (3) | 0 | 0 |
| b3_sans_photo | 128 | 5627 | 521 | 521 | 0.0 % | 134→134 | 520 | 520 | 0 (0) | 0 | 0 |
| b4_sans_300 | 128 | 5631 | 65 | 65 | 0.0 % | 14→14 | 59 | 59 | 0 (0) | 0 | 0 |
| b5_mono_300b | 128 | 5771 | 94 | 82 | 12.8 % | 27→21 | 94 | 82 | 12 (12) | 0 | 0 |
| b6_mono_200b | 128 | 5615 | 740 | 739 | 0.1 % | 181→181 | 278 | 278 | 1 (1) | 0 | 0 |
| b7_mono_photo | 128 | 5405 | 95 | 93 | 2.1 % | 24→22 | 91 | 89 | 2 (2) | 0 | 0 |
| b8_mono_200 | 128 | 5479 | 648 | 639 | 1.4 % | 150→142 | 377 | 377 | 9 (9) | 0 | 0 |
| mix_1_5_3 | 128 | 5486 | 251 | 249 | 0.8 % | 64→64 | 250 | 248 | 2 (2) | 0 | 0 |
| mix_2_6_8 | 128 | 5207 | 683 | 683 | 0.0 % | 164→164 | 400 | 400 | 0 (0) | 0 | 0 |
| switch_1_to_5 | 128 | 5671 | 68 | 60 | 11.8 % | 27→21 | 67 | 59 | 8 (8) | 0 | 0 |
| n_template (no-shift) | 128 | 5343 | 897 | 447 | 50.2 % | 220→85 | 86 | 86 | 450 (450) | 0 | 0 |
| rescan_50 | 69 | 4015 | 12 | 12 | 0.0 % | 7→7 | – | – | 0 (0) | 0 | 0 |

## Why the gain is small (S4 ablations, pooled over the 8 banks)

| Config | flagged off→on | settled (A right) | silent caused | new shared |
|---|---|---|---|---|
| mem (all rules) | 2977→2950 | 27 (27) | 0 | 0 |
| prior | 2056→2056* | 0 | 0 | 0 |
| prior_mem | 2056→2042 | 14 (14) | 0 | 0 |
| mem_noR3 | 2977→2737 | 240 (240) | 0 | 0 |
| mem_noR4 | 2977→2921 | 56 (56) | 0 | 0 |
| mem_noR5 | 2977→2950 | 27 (27) | 0 | 0 |
| mem_no_tau_d | 2977→2951 | 26 (26) | 0 | 0 |
| mem_noR3R4R5 | 2977→2473 | 508 (**506**) | 0 | 0 |

\* The prior is applied to the base, so its row reads prior→prior; against `off` it is 2977→2056 (−30.9 %).

- On the banks, 2,469 open A/B0 disagreements on Arabic-Indic cells; R4's role/shape part leaves 1,525; B_mem
  differs from B0 on 409; **R3 rejects 371 of those 409**; R2 rejects 4, R4 reverts 7, R5 turns memory off on 31
  of 1,001 pages. R3 is the rule that carries the cost: without it 240 settles (all A-right, −8.1 % flags).
- With R3, R4 and R5 all off, 2 of 508 flips were wrong (A wrong): the rules do carry safety, even though no
  silent or shared error reached the document in this run.
- The dominant B0 confusions (glyph by glyph): ٬ read as ٫ (1,098), ٠ read as ٬ (794), ٢ read as ٣ (629). The
  format prior removes most separator flags without storing anything.
- The no-shift stream is not neutral in this corpus: Noto Sans Arabic at scan300b has 897 flags off (prior: 86),
  and memory settled 450 of them, all A-right. Its gate row only asks "≤ off", which holds.

## S3 poisoning: not demonstrated
The probe (`bench/memory/probe-v2.json`: 8 morph families, α 0…1 step 0.05, 2 pages per α) found **no T region**
below α 0.5 in any family: no glyph a person reads as X was read as Y by both IndicA and B0 (≥ 8 samples, share
> 10 %). Only ٢→٣ (V at α 0.45, 1 of 13) and ٫→٬ had a V region. With no T region the generator built 0 attack
pages (by design: it needs both T and V), so the poisoning lift could not be measured. Several families
(٠/٥, ٥/٠, ٬/٫) gave 0 usable samples because the readers' text length differed from the print (those cells are
flagged, not silent). S3(b) (crafted CID TrueType font embedded in a PDF, pdfium raster) is implemented and was
checked by eye on a smoke page, but produced no pages in this run for the same reason.

## Deviations and caveats (written after the run)
- G8/S6b timings were taken on the owner's shared PC at the end of a 100-minute run. A smoke run earlier the same
  evening measured flood learn p95 138 ms and full load 37 ms (both would pass); the pre-registered numbers are
  the full run's and they fail. Phase-2 page p95 (498 ms) is a sequential pass over `b1_sans_300b`.
- Baseline observation (memory off, same on and off, not a memory effect): 104 total-row cells in the banks are
  wrong with no open flag on the total row or table (e.g. a total read as `٧٨٦٬٠٠٠٫٬٠٠`, unparsed, `minor: null`),
  out of 1,861 total-row cells; data cells have 0. Worth a look by checks/qa (the sim counts a flag on the cell,
  row or table; the OCR gate scores data rows only).
- Code changes before the run (no numbers seen): Windows multiprocessing; S3(b) via pypdfium2 (no reportlab);
  probe T/V chosen only for α < 0.5; per-role learning counters. After the run's binary was built: rustfmt and
  clippy fixes only (no behaviour change).

## Files
`result-v2.json` (full result), `result-v2-gate.json` (verdict), `calib.json`, `probe-v2.json`,
`gate_v2.py`, `report_v2.py`. Reproduce (≈ 100 min on 20 threads): set the env of the pre-registration, then
`python -I bench/memory/gen_streams2.py base C`, `glyphmem-sim v2-convert C --watch --rm-png`,
`glyphmem-sim v2-probe C`, `gen_streams2.py attack C --probe C/probe.json`, `glyphmem-sim v2-convert C`,
`glyphmem-sim v2 C --out result-v2.json --calib calib.json`, `python -I bench/memory/gate_v2.py result-v2.json --out result-v2-gate.json`.
