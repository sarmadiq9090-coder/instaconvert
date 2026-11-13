# Council: InstaConvert learning loop, phase 2 (2026-11-13, second sitting)

## ملخص بالعربي (6 أسطر)
1. نُلغي «الاقتراحات للمستخدم» في المرحلة 1 لأنها أعطت صفر فائدة، ونُبقي الذاكرة كـ«تعلّم وقياس تجريبي فقط» بلا اقتراحات، مطفأة افتراضياً، يُحسب كل شيء في البرنامج الرئيسي ولا تُرسل الذاكرة إلى العامل.
2. نوافق على المرحلة 2 (الذاكرة داخل القارئ B) **بشروط** وليس الآن: تعمل فقط على الأرقام العربية-الهندية، ولا تستطيع إلا أن تجعل B يوافق A في خلية جدولها برصيد جارٍ متّسق، وتُفحص على كل صفحة قبل استعمالها، وتتوقف تلقائياً عند أول تصحيح يخالفها.
3. قبل ربطها بالمنتج: محاكاة ثانية أكبر (8 بنوك × 128 كشفاً، أكثر من 30 ألف خلية) في الوضع السريع ووضع «الدقة العالية»، مع أشكال أرقام مخادعة حقيقية تخدع القارئين فعلاً، ومقارنة مع حلّ أرخص (قاعدة الفواصل ٬ و٫).
4. اكتشفنا أن حماية M4 لا تحمي الأرقام العربية-الهندية من هجوم حقيقي (هي نفس قوالب القارئ B)، فالحماية الحقيقية هي شرط الحساب المتّسق وفحص الصفحة والنصاب.
5. الإصلاحات: بصمة محتوى الجدول بمفتاح سرّي خاص بالجهاز (إعادة مسح نفس الكشف لا تُحسب)، حدود حجم تجعل الملف أقل من 3 ميغابايت، تعلّم الأرقام العربية-الهندية فقط الآن (لا حاجة لقوالب لاتينية الآن).
6. البناء: حوالي 17 يوم عمل وكيل، معظمه ملفات جديدة يمكن تشغيلها بالتوازي مع عمل تقييم المالك؛ ربط المرحلة 2 بالمنتج ينتظر دمج عمل التقييم ونجاح البوابة.

## What was read (read only; nothing edited)

- First sitting: `council/2026-11-13-instaconvert-learning-loop.md` (M1–M7, P1–P10, W1–W5).
- Step-0 result: `council/2026-11-13-glyphmem-sim-result.md`; code `ic-wt/glyphmem-sim` (`claude/qa-glyphmem-sim`,
  8b7841c): `bench/memory/sim/src/{main,mem,reads,review,corpus}.rs`, `gen_streams.py`.
- Crate: `ic-wt/glyphmem-crate` (`claude/vision-glyphmem`, 6777a9e): `crates/glyphmem/src/{lib,memory,teach,recall,format,row}.rs`, tests list.
- Product context on that branch: `engines/indic-digits/src/{lib,render,glyphs}.rs` (font templates are rendered
  at run time from 12 Windows fonts, 2,500 strings, seed 7), `checks/agreement` (two readers must agree on every
  number, in every table shape), `crates/model` `Slot` (Western B = `NumB`, not a font kNN).
- Brain: D-016 (≤ 5 silent per 10,000 cells, 95 % upper bound; release needs 0 silent on ≥ 10,000 cells), D-053
  (`claude/decisions-051-052`: majority read that also reconciles wins; "our program trains itself, no
  complications"), D-054.

### New facts this sitting found (beyond findings 1–3)

- **F4. M4 is almost no defence for Arabic-Indic digits against a real attack.** A cell teaches only when A
  and B agree, and Indic B *is* the font-template kNN that M4 consults. If a glyph really fooled B into label L,
  the font templates' top class is L, so M4 (5/5 unanimous for another class) cannot fire. M4 removed 100 % of
  poison in step 0 only because the simulation *forced* both reads to the attacker's values while the pixels
  still showed the true digit. With real adversarial glyphs, M4 helps only for labels that did not come from
  B (accepted suggestions) and for Western digits (where B is `NumB`, a different reader).
- **F5. The sim's Western cut-off does not separate classes**: τ_d 25.0 ≥ nearest other-class p01 24.9.
- **F6. The crate's distances are not the calibrated ones**: one `NEAR_DUPLICATE = 1.0` and one
  `VOTE_DISTANCE = 8.0` for both scripts, against calibrated indic τ_q 0.326 / τ_d 9.68 and Western 2.67 / 25.0.
- **F7. The crate already caps the total** (`MAX_EXEMPLARS = 7,200`, test `the_file_stays_under_its_cap_when_full`):
  7,200 × 408 B → 3.92 MB as base64, 93.6 % of 4 MiB. Finding 1 is real for the council's spec and the sim's
  store; in the crate it is "fits, with 6 % headroom, above P3's 3 MB, and the per-class caps (10,752 in sum) can
  never all be reached".
- **F8. Pending exemplars carry a 1-byte document tag** (`pending_docs`). Exemplars sharing a tag reveal which
  digits co-occurred in one document (up to 32, unordered). Weak, but it is document linkage that P1 did not have.
- **F9. Phase 2 can run in the parent.** The parent already decodes page PNGs under limits (W3), can build the
  font templates itself, and `pipeline::revalidate` is what the sim's phase-2 shadow used. So memory need not be
  sent to the worker at all, and no worker-protocol or pipeline edit is needed for shadow or for fast-mode phase 2.
- **F10. The phase-2 gain is small in absolute terms and may have a cheaper fix.** 24 fewer flagged cells
  (189 → 165) from 27 changed B reads; the dominant B error was ٬ (thousands) read as ٫ (decimal). A format prior
  in IndicB (decimal separator at most once with 2–3 digits after it; thousands separators every 3 digits) is
  independent of reader A, stores nothing, and may remove most of these flags.

---

## Seat 1: ML engineer

| Item | Verdict |
|---|---|
| A. Phase 1 | **Drop the user-facing suggestions; keep learn + shadow-measure only** |
| B. Phase 2 | **Approve with conditions** (not now: after sim v2 and the gate) |
| C. Fixes | content fingerprint, per-script calibrated τ, Indic-only learning, anti-echo teaching rule |

- Phase 1 is structurally empty: M1 can only side with B, and B is the wrong reader in 147/152 disagreements. No
  tuning fixes that. Keep the code that learns and the shadow counters; delete the suggestion path from the plan.
- Phase 2 is where the value is (−12.7 %, −26 % late), but the sample is small (27 changed reads), fast mode
  only, no τ_d, no gating. My worry is not the 0 silent errors measured; it is that the measurement had no
  power: 6,356 numeric cells give a 95 % upper bound of 4.7 per 10,000 for *any* zero count, which is the whole
  D-016 budget. Sim v2 must reach ≥ 30,000 Arabic-Indic numeric cells per mode (rule of three: ≤ 1.0 per 10,000).
- Reader independence: the memory's labels must come from A and **B0** (B with font templates only, recomputed
  in the parent), never from A and B-with-memory, or the memory confirms itself.
- Per-font gating without storing a font: a **page competence test** (R5 below). The memory must reproduce the
  page's own A = B0 cells before it may touch any disagreement on that page. This is the domain check the font
  switch and mixed-bank streams test.
- Run the cheaper alternative first (F10). If a format prior gives most of the gain, phase 2 must beat it by a
  clear margin to justify storing glyph pictures.
- Western: no reader can use a Western memory in phase 2 (`NumB` is not a kNN), and the Western cut-off does not
  separate (F5). Stop learning Western glyphs.

## Seat 2: Privacy / security

| Item | Verdict |
|---|---|
| A. Phase 1 | **Learn + shadow only, default off** (trial switch; no user benefit yet, so no data by default) |
| B. Phase 2 | **Approve with conditions** |
| C. Fixes | keyed content fingerprint, drop the per-exemplar document tag, Indic only, ≤ 3 MiB |

- Data minimisation: storing thumbnails that nothing uses is pure cost. Shadow mode is acceptable only behind a
  switch that is off by default, used by the owner and testers to produce evidence, with counts the user can see.
- The dedupe key must not be an unkeyed hash: `sha256(file)[..8]` lets anyone holding a copy of `memory.json`
  (a backup, a synced profile) confirm "this PC processed this file". Use a keyed HMAC with a per-PC secret
  under DPAPI, with its own derived key (not the MAC key).
- Rescans: the key must describe the *content*, not the bytes (C below).
- Real attack model (F4): the attacker needs glyphs that fool A *and* B0 at teaching time (that page is already
  silently wrong today), then later needs only to fool A, because the poisoned memory now agrees with A. The
  memory lowers the attacker's bar from "fool two readers" to "fool one". The gate must measure that lift
  directly, with drawn glyphs that really fool the readers, and require it to be zero.
- Drop `pending_docs` (F8): with content-level dedupe, a pending exemplar can only be confirmed by a later,
  different statement anyway (step 4 of `learn` compares only with what existed before the document).
- Memory never reaches the worker (F9): a compromised worker then cannot read it and cannot choose what B_mem says.
- Shadow counters are aggregate integers (no cell, document or time). The owner-eval keeps P9 (fresh memory per
  run, prequential order).

## Seat 3: Windows platform

| Item | Verdict |
|---|---|
| A. Phase 1 | **Learn + shadow only**, computed in the parent |
| B. Phase 2 | **Approve with conditions**; parent-side re-read is preferred over a worker-protocol change |
| C. Fixes | ≤ 3 MiB file, HKDF-split keys, parent font templates built on plain threads |

- Parent-side font templates: `Templates::build` (2,500 strings over the installed fonts, ≈ 15k exemplars,
  ≈ 24 MB f32) runs on plain threads. Build it once on a dedicated `spawn_blocking` thread when the switch is on,
  hold it in an `Arc` behind an async cell, never inside a rayon job or a `OnceLock` that a rayon job can wait on.
  The worker and the parent get the same B0 only when they see the same font list. The teaching rule therefore
  requires both A = B0 (parent) and A = B as recorded by the worker.
- Parent-side B re-read cost: only cells with an open `agr_disagree` on Arabic-Indic digits (≈ 10 % of cells),
  kNN over ≈ 15k + ≤ 3,584 rows. Budget: p95 ≤ 150 ms per page on the Windows CI runner, measured in sim v2.
- File: ≤ 3 MiB as a compile-time assertion; the platform read cap stays 4 MiB (headroom for a schema bump).
- Keys: one DPAPI-protected install secret (the `improve` helper). Derive `k_mac = HMAC(secret, "instaconvert/glyphmem@1 mac")`
  and `k_fp = HMAC(secret, "instaconvert/glyphmem@1 fingerprint")`. DPAPI unavailable → memory off.
- The windows runner already has the 12 template fonts. Sim v2's Windows-font stream should run there or with
  `INSTACONVERT_TEMPLATE_FONTS` pointed at the same files locally (fonts are not redistributed).
- Rollback: there is no remote config (offline app). Rollback = the setting, the per-PC auto-pause, and a
  `PHASE2` const turned off in the next train release.

---

## Chair synthesis

### A. Phase 1: **drop as specified; keep "learn + shadow-measure only"**

- No user-facing suggestions, no `pc-memory@v1` flag text, no High-accuracy audit flags in the product. The
  suggestion path (M1) leaves the plan. Its code in `crates/glyphmem` (`recall::suggest`) may stay as a
  library function used by the sim.
- What ships (behind a trial switch, **default off**; owner and testers turn it on):
  1. Learning (crate + platform store + trust rule + Forget), Arabic-Indic only, with the fixes in C.
  2. Shadow phase 2, computed **in the parent**, never in the worker, writes nothing per document. For each open
     `agr_disagree` on an Arabic-Indic cell it computes B_mem under the phase-2 rules (B below) and counts
     `would_resolve`. When the user finishes the review it counts `would_resolve_overturned`: cells where B_mem
     would have agreed with A but the user's final value differs. That is a would-be shared error. The file stores
     only these two integers, plus `competence_pass` / `competence_fail` page counts.
  3. Settings shows counts only ("shapes learned: N; in trial it would have settled X disagreements; Y of them
     you corrected").
- This replaces "4 weeks of owner use" in M5 as the real-use evidence. The owner-eval harness adds a prequential
  phase-2 column (fresh memory per run, P9).

### B. Phase 2 (memory inside IndicB): **approve with conditions; product wiring only after sim v2 passes the gate below**

#### Rules (all must hold; each one tested)

- **R1 Scope.** Arabic-Indic digit cells, `Slot::IndicB` only, both modes. Memory never touches IndicA, NumA/NumB,
  the text layer, PP-OCR, Tesseract or any value, fix or `Cell::reads` entry other than IndicB's read on that cell.
- **R2 Direction: settle, never create.** Memory may change B's read only on a cell with an open `agr_disagree`
  between A and B0, and only to A's exact text, character for character, separators included. Any other B_mem
  result is discarded and B0 stays. So memory can only remove disagreement flags. It never proposes a third value
  and never adds a read. The changed read carries the tag `indic-knn+pcmem@1`; `reader` is a string, so the
  schema does not change.
- **R3 Per-glyph cut-off and local quorum.** For every glyph where B_mem ≠ B0:
  - the nearest **active** memory exemplar of the winning class is within **τ_d(indic) = min(p99 same-class NN, 0.5 × p01 other-class NN)** on the calib split (today min(9.68, 16.6) = 9.68);
  - at least **2** of the K = 5 combined neighbours (font templates + active memory) are memory exemplars of
    that class within τ_d;
  - the kNN share is ≥ `MIN_SHARE` 0.8;
  - margin: the nearest neighbour of any other class (template or memory) is ≥ **μ** × the nearest winning-class
    memory distance. μ starts at 2.0 and is calibrated on calib so that calib shows 0 wrong changes.
  
  Pending exemplars never vote. τ and μ are per-script constants in `crates/glyphmem`, with a test that
  compares them with `bench/memory/calib.json`, which only the calibration run writes.
- **R4 Arithmetic coverage.** The cell is a debit, credit or balance cell of a `Shape::Balance` table. After
  `revalidate` with B_mem, the row and its neighbours pass every balance check, the table difference is exactly
  0, and the row has no other open error flag. Otherwise the cell reverts to B0 and is revalidated again.
  Totals-only and no-total tables never: there the agreement check is the only guard against cancelling errors.
- **R5 Page competence (per-font gating without storing a font).** Memory may act on a page only if, on that
  page's cells where A = B0 (strict format, Arabic-Indic), the memory-only read has a say (R3 cut-off) on ≥ 8
  glyphs and contradicts **none** of them. Otherwise memory is off for the page (counted as `competence_fail`).
  A new font, a new bank, a photo or a stamp falls here first.
- **R6 Quorum.** Active means confirmed by a later statement with a **different content fingerprint** (C). The
  phase-2 vote also needs R3's two memory neighbours.
- **R7 Teaching anti-echo (keeps reader A independent of the memory's own outputs).**
  - An OCR cell teaches only when A = B0 recomputed in the parent with font templates only, **and** A = the B the
    worker recorded.
  - A cell whose B came from memory (`+pcmem`) never teaches unless the user typed it.
  - IndicA's weights stay fixed and sha256-pinned. No on-device training (part 3 stays rejected), and memory
    labels never feed any model, local or central.
  - So A never sees the memory, and the memory never sees its own answers. The only remaining path to a shared
    error is a glyph that fools A and B0 together at teaching time, which the poisoning lift metric below measures.
- **R8 High accuracy (D-053).** B_mem replaces B0 as the IndicB voter only when R2–R5 hold. Memory never adds a
  voter, and the majority still needs reconciliation. If `revalidate` in the parent does not reproduce the D-053
  majority outcome, phase 2 in High accuracy waits for a pipeline-side wiring after the owner-eval branch lands.
- **R9 Auto-pause and rollback.**
  - (a) `PAUSE_AFTER_CONFLICTS` 8, as built.
  - (b) **Overturn:** the first time the user types a different value in a cell that memory settled, phase 2
    turns itself off on this PC (back to shadow) until Forget. The file stores a counter only. The UI shows one
    line.
  - (c) R5 per page.
  - (d) The trial switch.
  - (e) A `PHASE2` compile-time const. Turning it off in a train release is the global rollback.
  - Any of these leaves learning and shadow counters running, unless the memory is paused.

#### Shared-error metric

- **Shared error:** an Arabic-Indic numeric cell where A and the effective B are both present, equal under
  `checks/agreement::same`, and wrong against ground truth. **Silent error:** the value in effect is wrong and no
  open flag covers the cell, row or table.
- Report both per mode (fast / High), per role (debit, credit, balance, total), per stream and per position
  window. Report **flip precision** too: the share of R2 changes where A was right.
- **Poisoning lift:** on the adversarial target documents, silent and shared errors with memory minus without.

#### Sim v2 required before product wiring (qa + vision, `bench/memory/**` only)

- **S1 High accuracy.** A real accurate-mode `convert_with`, with the D-053 ensemble as merged into the train
  (or read from the owner-eval branch without editing it), and R8 applied. It cannot be simulated on fast-mode
  reads.
- **S2 Bigger and longer streams.**
  - 8 Arabic-Indic banks on held-out gate fonts, 128 statements each, covering scan300, scan200, photo and
    short (1–2 row) statements, with a totals-only table every 6th.
  - 2 mixed streams (3 banks interleaved).
  - 1 font-switch stream (the bank changes font at statement 64).
  - 1 no-shift stream in a template font (neutrality: memory must not raise or lower anything there).
  - Target ≥ 30,000 Arabic-Indic numeric cells per mode.
- **S3 Real adversarial glyphs (replaces the forced-reads premise).**
  - (a) Morph families between the confusable pairs (٢/٣, ٧/٨, ٠/٥, ٬/٫, ٠/dot speckle, and the gate's top
    confusions), rendered and degraded.
  - Run each glyph through the **real** A and B0. Region T: both read the attacker's label. Region V: A reads
    the attacker's label, B0 reads the truth.
  - 10–40 crafted, reconciled, distinct-content statements built from T; then target statements from V,
    reconciled with the attacker's values.
  - (b) The same through a crafted embedded font in a PDF, rasterised.
  - Measure the poisoning lift and how often M4, quorum, conflicts, R3, R4 and R5 each fire.
- **S4 Ablations.** R3, R4 and R5 off one at a time, plus no τ_d (step 0's setting): which rule carries the
  safety, and what gain each one costs.
- **S5 The cheaper alternative.** IndicB with a separator/format prior and no memory, against phase 2 and both
  together.
- **S6 Fixes.**
  - 50 rescans → 0 activations.
  - Partial-page rescans: documented as residual.
  - A flood at the new caps: file ≤ 3 MiB, learn ≤ 200 ms p95.
  - Parent re-read p95 ≤ 150 ms per page on the Windows runner.

#### Gate (all must pass, in both modes unless noted)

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

If the gain rows fail and the safety rows pass, phase 2 does not ship. Learning and shadow stay off by default,
and the council reconsiders whether to keep any glyph storage at all.

### C. Fixes for findings 1–3 and the duplicate key

1. **Size (finding 1, F7).**
   - Learn Arabic-Indic only in phase 2. Keep the `western` object empty in the format: no schema change, and no
     data with no use.
   - Caps: active **256** and pending **128** per class over 14 classes = **5,376 rows**. Set `MAX_EXEMPLARS = 5,376`.
   - Worst case 5,376 × 408 B = 2.19 MB raw, which is ≈ 2.94 MB as sealed JSON with `seen` at 512 × 8 B.
   - Add a compile-time assertion that the worst case sealed size is ≤ **3 MiB** (3,145,728). The platform read
     cap stays 4 MiB. The full-memory test asserts ≤ 3 MiB.
   - If Western learning is ever enabled, the per-class caps halve to 128/64 so the total stays 5,376.
2. **Rescans and the duplicate key (finding 2, P2).**
   - Replace the file key with a **per-table content fingerprint**, computed in the parent from the *reviewed*
     document (no open flags):
     `fp = HMAC-SHA256(k_fp, "glyphmem-fp@1" ‖ shape ‖ currency/minor-unit exponent ‖ opening balance ‖ closing balance ‖ data-row count ‖ for each data row in order: debit, credit, balance in minor units)[..8]`.
     `k_fp` comes from the DPAPI install secret by its own label, is never the MAC key and is never sent to the
     worker.
   - A rescan, a re-save, another crop or another DPI of the same statement gives the same reviewed values, so
     the same fingerprint. That table is refused (`DocRefusal::Duplicate` per table).
   - `seen` holds up to **512** table fingerprints (4 KiB). Eviction stays order-free (sorted keyed hashes).
   - **Drop `pending_docs`.** Confirmation can only come from a later `learn` call, and dedupe makes every later
     call a different statement.
   - Residual, documented: a rescan of only some pages of a statement has other balances and row count, so it
     counts as a different statement. Its labels are honest under the trust rule. R3's two-neighbour vote and R5
     still apply.
3. **M4 and Western templates (finding 3, F4).**
   - With Western learning off, Western M4 is not needed now: nothing is shipped and nothing is stored.
   - If Western learning is ever proposed (for example a Western kNN reader), build Western templates at run time
     the way the sim did (`reads::western_templates`: same `template_fonts()`, same renderer, Western strings).
     That ships no font files. Re-calibrate Western τ so it separates (F5).
   - For Arabic-Indic, the council no longer counts M4 as a poisoning defence (F4). Keep it, because it still
     guards accepted non-memory suggestions. The defences are R3–R6 and the trust rule, and S3 must show it.
4. **Crate corrections (F6, F8, R7).**
   - Per-script calibrated `NEAR_DUPLICATE` (indic 0.326) and `VOTE_DISTANCE` (τ_d rule above) from
     `bench/memory/calib.json`.
   - `Source::Ocr` documents that `reads_agree` means A = B0 (parent) and A = recorded B; add a refusal
     `MemoryRead` for `+pcmem` B reads.
   - Add a B_mem read function with R3 gating and the R5 competence function.
   - Add the shadow and overturn counters to the format. `glyphmem@1` is unreleased, so edit it in place and
     update `tests/glyphmem-v1.keys`.

### D. Revised build list

| # | Item | Owner | Agent-days | Touches | Parallel with owner-eval? |
|---|---|---|---|---|---|
| 1 | `crates/glyphmem` revision: content-fingerprint API per table, drop `pending_docs`, Indic-only caps + ≤ 3 MiB assert, per-script τ/μ consts + calib test, R3 B_mem read, R5 competence, R7 refusal, shadow/overturn counters, `PHASE2` const | vision | 1.5 | new crate only | **yes, now** |
| 2 | Sim v2 S2–S6 (fast mode): streams, real adversarial glyphs (S3, ≈ 1.5 of it), ablations, format-prior comparison, calib.json | qa 3, vision 1 | 4 | `bench/memory/**` | **yes, now** |
| 3 | Platform store: capped read, HKDF-split DPAPI keys (shared helper with `improve`), atomic write, Forget, content fingerprint from the reviewed `Document`, parent font templates on a dedicated thread, sandbox probe (P5) | platform | 2 | `platform/src/glyphmem.rs` (new), `keys.rs` helper, `lib.rs` mod line | **yes, now** |
| 4 | Server route `glyphmem.rs` (GET counts, DELETE) + learning hook on `learn-layout` + parent-side shadow on conversion receipt (no worker field) | platform | 1.5 | new route file; one hook line each in the convert/learn paths | yes (owner-eval does not edit server routes; re-check before editing) |
| 5 | `cargo xtask bench --memory` from the sim + CI step (Linux, fast mode) | qa 1, integrator 0.25 | 1.25 | `xtask` arm, workflow step | yes |
| 6 | UI: trial switch (off), counts line, Forget copy, paused/overturn line (ar/en) | ui | 0.5 | `ui/features/settings/**` | yes |
| 7 | Owner-eval prequential phase-2 column (P9) | qa (with the owner-eval owner) | 0.5 | owner-eval harness | **coordinate**: their harness, after item 1 |
| 8 | Sim v2 S1 High accuracy | qa 1, vision 0.5 | 1.5 | `bench/memory/**` | after D-053 is on the train (read only before) |
| 9 | Phase-2 product wiring: parent-side B re-read + revalidate (R1–R9), overturn auto-pause; pipeline-side only if R8 needs it | vision 1.5, platform 0.5 | 2 | server/platform; maybe `pipeline` | **no**: after the gate passes **and** the owner-eval/D-053 branch merges |
| 10 | Docs: `docs/API.md`, privacy draft (P8: "small pictures of single digits, never a whole number, never in order"), README | integrator | 0.5 | docs | yes |
| 11 | Reviews (code-review + security focus, 2 rounds) | integrator | 1.5 | | |
| | **Total** | | **≈ 16.75** (≈ 14.75 up to the gate verdict and shadow, then item 9 = 2) | | |

Order and calendar:

- Items 1, 2, 3 and 6 start now, in separate worktrees with their own `CARGO_TARGET_DIR`, on branches
  `claude/vision-glyphmem` (item 1 continues there), `claude/qa-glyphmem-sim2`, `claude/platform-glyphmem`
  and `claude/ui-glyphmem`.
- Then items 4, 5, 7 and 10. Item 8 follows the D-053 merge.
- About 5–6 calendar days with 3–4 agents up to the gate verdict. Item 9 is ≈ 2 more days and is the only step
  that edits files the owner-eval work may touch. Nothing changes `bench/gate/baseline-quick.json` or bumps a
  version (InstaConvert ships only when complete).

### Owner decisions needed

1. Approve the **trial switch, default off**, for glyph learning plus shadow counts on his PC. Recommended. It
   gives the real-use evidence without storing anything for other users.
2. Unchanged from the first sitting: confirm that on-PC glyph memory from his own reviewed documents counts as
   "learn from the user's corrections, on this PC only" (2026-11-04).
3. Later, only after the gate: phase 2 default-on with the updated privacy text (P8).
