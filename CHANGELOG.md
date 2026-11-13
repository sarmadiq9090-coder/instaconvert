# Changelog

## Unreleased
- القراءة السريعة لملفات PDF ذات طبقة النص: تُقرأ التواريخ، والمبالغ التي لا يضبطها رصيد متحرك ولا مجموع مطبوع يساوي جمعها، مرة ثانية من صورة الخلية؛ وإذا اختلفت القراءة عن طبقة النص تُعلَّم الخلية ولا تُترك قيمة خاطئة بصمت. Fast reading of text-layer PDFs: dates, and money that no running balance or matching printed total reconciles, are read again from the cell image; a reading that differs from the text layer flags the cell instead of keeping a wrong value silently.
- Licence: InstaConvert is now proprietary; third-party notices unchanged. الرخصة: «إنستا كونفرت» أصبح برنامجًا مملوكًا، وإشعارات المكوّنات الخارجية كما هي.
- Licence changed from MIT to Apache-2.0 (owner decision, 2026-11-04; nothing had been released yet). Added NOTICE, TRADEMARKS.md and the OFL text for the bundled fonts.
- Workspace scaffold: canonical document `instaconvert/doc@1`, self-registering checks/exporters/engines.
- Strict Arabic/English number and date parsers (port of InstaWords `normalize.ts`, 70 shared vectors).
- Checks: numbers, dates, serials, printed total, running balance, two-reader agreement, completeness.
- Exports: Excel (RTL, typed cells, Review sheet with crops), Word (RTL), text.
- Ruled-table grid detector and deskew; text-layer reading with visual→logical order.
- Sandboxed `--worker` process in a Job object (memory cap, kill-on-close, no children).
