# Changelog

## Unreleased
- Licence: InstaConvert is now proprietary; third-party notices unchanged. الرخصة: «إنستا كونفرت» أصبح برنامجًا مملوكًا، وإشعارات المكوّنات الخارجية كما هي.
- Licence changed from MIT to Apache-2.0 (owner decision, 2026-11-04; nothing had been released yet). Added NOTICE, TRADEMARKS.md and the OFL text for the bundled fonts.
- Workspace scaffold: canonical document `instaconvert/doc@1`, self-registering checks/exporters/engines.
- Strict Arabic/English number and date parsers (port of InstaWords `normalize.ts`, 70 shared vectors).
- Checks: numbers, dates, serials, printed total, running balance, two-reader agreement, completeness.
- Exports: Excel (RTL, typed cells, Review sheet with crops), Word (RTL), text.
- Ruled-table grid detector and deskew; text-layer reading with visual→logical order.
- Sandboxed `--worker` process in a Job object (memory cap, kill-on-close, no children).
- OCR cells record the ink the readers were given (`Cell::ink`, optional); `agr_ink_unread` (warning) flags a number, date or serial cell with ink that every reader returned empty. خلية فيها حبر ولم يقرأ منها أي قارئ شيئًا تُعلَّم الآن بدل أن تُعدّ فارغة.
- `agr_zero_fragment` (warning): an OCR amount read as 0, all zeros or one lone digit whose ink is wider than that reading can fill (a fragment of a degraded number); a narrow «0»/«٠» and a zero printed with its decimals stay quiet. مبلغ قُرئ صفرًا أو رقمًا واحدًا وحبره أعرض من ذلك يُعلَّم الآن.
- `agr_leading_zero` (warning): an accepted OCR amount read with a zero its value ignores («٠٨٠٨» for "-3808": a lost minus read as a zero); «٠٫٥٠٠»/"0.50", serials, dates, text layers and decided cells stay quiet. مبلغ قُرئ وفي أوله صفر لا معنى له يُعلَّم الآن، فقد تكون علامة السالب ضاعت.
