# Changelog

## Unreleased
- قراءة سطور النص الممسوحة: لم يعد البرنامج يكرّر حرفًا في طرف السطر (مثل «ا التاريخ») أو نقاطًا بعد كلمة، ويعيد المسافات التي أسقطها قارئ الإنجليزية («Date:15/07/2020»)؛ وما لا يُحسم يُعلَّم للمراجعة. Scanned text lines: no more doubled letters at a line's edge («ا التاريخ», "Dell l") or doubled dots, and English lines keep the spaces the Latin reader dropped ("Date:15/07/2020"); what cannot be settled is flagged for review.
- Licence: InstaConvert is now proprietary; third-party notices unchanged. الرخصة: «إنستا كونفرت» أصبح برنامجًا مملوكًا، وإشعارات المكوّنات الخارجية كما هي.
- Licence changed from MIT to Apache-2.0 (owner decision, 2026-11-04; nothing had been released yet). Added NOTICE, TRADEMARKS.md and the OFL text for the bundled fonts.
- Workspace scaffold: canonical document `instaconvert/doc@1`, self-registering checks/exporters/engines.
- Strict Arabic/English number and date parsers (port of InstaWords `normalize.ts`, 70 shared vectors).
- Checks: numbers, dates, serials, printed total, running balance, two-reader agreement, completeness.
- Exports: Excel (RTL, typed cells, Review sheet with crops), Word (RTL), text.
- Ruled-table grid detector and deskew; text-layer reading with visual→logical order.
- Sandboxed `--worker` process in a Job object (memory cap, kill-on-close, no children).
