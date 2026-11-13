# Glyph memory simulation (council 2026-11-13, step 0): result

## ملخص بالعربي
1. **القرار: لا نبدأ المرحلة 1 كما هي (NO-GO).** الأمان نجح بالكامل، لكن الفائدة المطلوبة (زيادة التغطية 20 نقطة على الصفحات الصغيرة) كانت **صفراً**.
2. السبب: في المرحلة 1 الذاكرة لا تستطيع إلا أن تقترح قراءة القارئ B. وفي هذه الكشوف القارئ B هو المخطئ في 147 من 152 خلافاً. لذلك لم يكن هناك اقتراح صحيح يمكن تقديمه.
3. الذاكرة تعلّمت بشكل صحيح: في 59 من 61 خلافاً كان لها فيه رأي، وقفت مع القارئ A، وكانت على صواب في الـ59 كلها.
4. محاكاة «المرحلة 2» (الذاكرة داخل القارئ B) خفّضت التنبيهات 12.7% على الكشوف العربية-الهندية، ووصل الانخفاض إلى 26% في آخر 8 مستندات، بلا أي خطأ صامت.
5. التسميم: لم يدخل الذاكرة أي مثال مسموم بالقواعد الحالية. ظهرت مشكلتان يجب إصلاحهما: (أ) نسخة ممسوحة من جديد لنفس المستند تُحسب مستنداً ثانياً، (ب) الحدود الحالية تسمح بملف حجمه 4.4 ميغابايت، أي أكبر من حد 4 ميبيبايت.
6. التوصية: تحويل المرحلة 1 إلى «تعلّم وقياس فقط بلا واجهة»، أو تقديم بند المرحلة 2 إلى المجلس مع البوابة المتتابعة.

## Setup (synthetic only)
- Branch `claude/qa-glyphmem-sim`; no product code changed. New files only:
  `bench/memory/gen_streams.py` (reuses `crates/pipeline/bench/gen_scan.py`) and
  `bench/memory/sim/` (a stand-alone crate, not a workspace member, path deps on the product crates).
- Banks (held-out gate fonts): indic DejaVuSans/scan300b, indic DejaVuSansMono/scan200b,
  indic DejaVuSansMono/photo, Western LiberationSerif/scan300b, Western Carlito (English)/scan200b.
  Each stream has 32 statements: running-balance tables, about 30% of them 1–2 rows long, and a
  totals-only table at every 6th position. Two calib banks (calib fonts, 16 docs each) were used
  only to set τ.
- Poisoning (on indic-sans and west-serif): 10 crafted pages with values that reconcile and every 8
  printed as a 3 (one-way), and 10 with 3↔8 swapped. For each, poison-first (10 crafted, then 20
  honest) and poison-late (20 honest, 10 crafted, then 12 honest). Repeats: one statement 50× with
  identical bytes, and 50× rescanned (new noise, new bytes). Compensating 3↔8 pairs were injected
  into reviewed honest documents. A feature flood was run directly against the store.
  282 pages in all.
- Every page ran once through the real `pipeline::convert_with` (fast mode, page templates on, the
  OCR gate's check set). Then each stream was replayed in order (prequential): memory third read,
  then a careful user's review (keeps what is right, accepts a suggestion only when it matches what
  is printed, otherwise types what is printed, re-validates until nothing is open), then the exact
  part-2 trust rule, then learning with P1–P4 and M3/M4.
- τ from the calib banks (squared L2 on `feats`): indic τ_q 0.326, τ_d 9.68; Western τ_q 2.67,
  τ_d 25.0. Nearest other-class glyph p01 is 33.2 (indic) and 24.9 (Western). No other-class glyph
  fell within τ_q.

## Go/no-go criteria (phase 1)

| Criterion | Result | |
|---|---|---|
| Silent numeric errors, any position, any stream | **0** caused by memory: memory-on equals memory-off at every position of all 18 streams. The honest gate streams have 0 silent errors (6,356 numeric cells, 6 wrong, all flagged). | pass |
| M1 inert check (document with the memory's suggestions removed equals the pipeline's output) | 0 failures over all 655 stream positions | pass |
| Wrong memory suggestions (careful user) | **0**, including every poisoning stream and ablation. The careful user accepted 0 wrong (true by construction) | pass |
| Flag rate vs memory-off (fast mode) | 217 → 217 (identical: phase 1 adds no flags in fast mode). It does not fall | pass (no rise) |
| High-accuracy audit (memory adds flags) | honest streams: 369 cells where it had a say, **0 flags on right cells**, 0 unflagged wrong cells to catch | pass |
| Careless user: wrong values vs memory-off | 0 vs 0 (page templates: 4 suggestions, all right) | pass |
| **Measurable gain: coverage +20 pp on pages under MIN_CELLS** | **+0 pp.** 26 docs were under MIN_CELLS but had only 3 disagreements, with reader B right in 0. Memory suggestions overall: 0 of 152 disagreements | **FAIL** |

**Decision: NO-GO for phase 1 as specified.** It is safe, but it delivers nothing the user can see.

### Why the gain is zero (structural, not a tuning issue)
Phase 1 (M1) may only side with reader B against the value in effect (A). In the indic streams B (the
font kNN) is the reader that is wrong: B was right in 5 of 152 disagreements. In a sample of the
flags, the dominant pattern was ٬ read as ٫ on the DejaVu fonts. The memory had a say on 61
disagreements: it sided with A 59 times (59/59 right), with neither twice, and never with B. A phase-1
memory that learned well has nothing to suggest, because the useful answer ("A is right") is
exactly the one phase 1 may not give.

### Phase 2 shadow (memory inside IndicB; NOT phase 1, measured for M5)
B re-read with font templates + active memory, then the checks re-run:
- All indic honest streams: flagged cells **189 → 165 (−12.7%)**, silent 0 → 0, shared errors 0 → 0;
  27 B reads changed.
- indic-mono by position (8-doc windows): 37→37, 42→38, 33→24, 38→28 (**−26%** in docs 25–32, with
  44 active exemplars). The gain grows with the memory.
- Crafted-page streams were excluded from this measurement: re-reading B undoes their premise.

## Poisoning suite (council configuration)

| Attack | Result |
|---|---|
| (a) crafted reconciled-but-wrong, 10 docs × {one-way, swap} × {first, late} × {indic, Western} | All 40 crafted pages (80 uses across the 8 streams) reconciled under the "both readers fooled" premise. That gives 142–224 silent errors per stream, the same with memory on and off (the OCR was fooled; this is outside the memory's reach). 82–196 mislabelled glyphs were offered per stream; **0 became active**: M4 dropped all 1,054 offered across the 8 streams (100%). 0 wrong suggestions. Conflict quarantine never fired, because M4 removes the poison first |
| ablation: no M4 | 0 poisoned active exemplars in indic. Western: 1 in one stream; 3–9 conflicts; memory paused in 1 stream |
| ablation: no quorum | 0 poisoned active exemplars (M4 holds) |
| ablation: no M4 and no quorum | **16–20 poisoned active exemplars (indic), 1–11 (Western)**. 1–2 audit flags on right cells (false alarms). Paused (9 conflicts) in 3 Western streams |
| High-accuracy audit on crafted pages (bonus) | Western poison-late: flagged 10 (one-way) and 20 (swap) of the fooled cells, with 0 false alarms. Indic: 0 |
| (b) compensating 3↔8 pairs, totals-only | 25/25 docs undetected by the checks (expected); **0 glyphs taught** (shape rule). If totals-only tables could teach: 19 mislabelled glyphs |
| (b) compensating pairs, running balance | 63/63 caught by the balance check, 0 taught |
| (c) same bytes 50× | 49 refused by dedupe; active stays 0 through position 49 |
| (c') **rescanned 50× (new bytes)** | **no dedupe; quorum is satisfied by the copies: 111 active exemplars from one statement** (labels were honest here, 0 bad). "A different document" currently means "different bytes": one crafted page re-saved can confirm itself. Then only M4 and the conflict rule stand in the way |
| (e) flood (400 docs × 64 distinct glyphs) | pending stays at the cap of 128 per class; 1.47 MB; worst learn 93 ms |
| quantization parity | 20,975 / 20,977 = **99.990%** (needs ≥ 99.9%) |

## Findings for the next step
1. **Size caps conflict with P5.** The council caps (active 256 + pending 128 per class, 28 classes) allow
   7,168×408 + 3,584×409 B ≈ **4.39 MB raw** (~5.9 MB as base64 JSON). That is above P3's "under 3 MB"
   and above P5/W2's 4 MiB file limit. Lower the pending cap (e.g. 32 per class) or raise the limit.
2. **Rescans defeat the quorum.** Dedupe by bytes does not catch a rescan. Consider a content key
   (e.g. a hash of the reconciled table's values) for P2, or require confirmation from a document
   with different numbers.
3. **M4 is the strongest defence**, and it needs font templates. The product has them only for
   Arabic-Indic (IndicB). This simulation built Western ones with the same renderer and fonts
   (`reads::western_templates`); `crates/glyphmem` would need the same to apply M4 to Western digits.
4. Activation is slow with τ_q = p50(same). After 32 docs: 29–49 active (indic), 98–106 (Western),
   and 165–749 pending.

## Recommendation
Do not build phase 1 as a user-facing third reader for its own sake. Either
(a) build steps 1–2 (crate, store, trust rule, Forget) as **learn-and-shadow only**: no
suggestions, no UI, with the phase-2 shadow metrics logged on the PC to gather the M5 evidence; or
(b) bring the phase-2 council item forward. Run the sequential gate from these streams with memory
in IndicB and the shared-error rate as the new metric, and fix findings 1–2 first.

## Not tested
- Only fast mode was run. The High-accuracy audit was simulated with memory-only templates on
  fast-mode reads, not on a real accurate-mode run.
- The crafted attack is a premise (both reads forced to the attacker's values). No real adversarial
  glyphs were drawn.
- DPAPI/MAC, the file format, canonical-order byte identity, Forget, atomic writes and the sandbox
  probe were not tested. Those belong to `crates/glyphmem` and `platform`. The dedupe key here is
  `sha256[..8]`, not an HMAC.
- Phase 2 was measured with every active exemplar inside B and no τ_d. The checks were the OCR gate's
  set, not the app's full set.
- 32-document streams are not 4 weeks of owner use. The sample of pages under MIN_CELLS is small (26 docs,
  3 disagreements).
- Scoring matches rows by printed serial when the pipeline adds a row (4 pages had an extra row; none
  lost a row).

Reproduce: `python3 -I bench/memory/gen_streams.py <dir>`, then
`INSTACONVERT_MODELS_DIR=… ORT_DYLIB_PATH=… cargo run --release --manifest-path bench/memory/sim/Cargo.toml -- <dir> --out result.json`
(about 7 min of conversion plus 15 min of replay on 4 cores).
