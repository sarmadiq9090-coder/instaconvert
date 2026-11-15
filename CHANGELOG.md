# Changelog

## Unreleased
- القراءة السريعة لملفات PDF ذات طبقة النص: تُقرأ التواريخ، والمبالغ التي لا يضبطها رصيد متحرك ولا مجموع مطبوع يساوي جمعها، مرة ثانية من صورة الخلية؛ وإذا اختلفت القراءة عن طبقة النص تُعلَّم الخلية ولا تُترك قيمة خاطئة بصمت. Fast reading of text-layer PDFs: dates, and money that no running balance or matching printed total reconciles, are read again from the cell image; a reading that differs from the text layer flags the cell instead of keeping a wrong value silently.
- الصفحة الملتقطة بالهاتف تُقصّ من خلفيتها ويُعدَّل منظورها قبل البحث عن الجدول، فيُعثر على جدولها. A photographed page is cut out of its background and its perspective corrected before the grid is searched, so its table is found.
- صور الكشوف الملتقطة بالهاتف: الصفحة التي فيها أرقام كثيرة ولم يُعثر فيها على جدول يضبطها تأخذ خطأً على مستوى الصفحة (فلا يصبح المستند «متّسقًا» أبدًا)، وكل رقم فيها خارج الجداول يُعلَّم في المراجعة وفي كل تصدير. Phone photos of statements: a page with many numbers and no table found to check them gets a page-level error (the document is never "consistent"), and every number on it outside the tables is flagged in Review and every export.
- صفوف المجاميع والأرصدة: كل خلية مبلغ فيها لا تُقرأ رقمًا سليمًا، أو لا تتفق مع عمودها (المجموع أو الرصيد الختامي)، تُعلَّم على الخلية نفسها. Total and balance rows: every money cell that does not read as a clean number, or does not agree with its column (the sum or the closing balance), is flagged on the cell itself.
- قراءة سطور النص الممسوحة: لم يعد البرنامج يكرّر حرفًا في طرف السطر (مثل «ا التاريخ») أو نقاطًا بعد كلمة، ويعيد المسافات التي أسقطها قارئ الإنجليزية («Date:15/07/2020»)؛ وما لا يُحسم يُعلَّم للمراجعة. Scanned text lines: no more doubled letters at a line's edge («ا التاريخ», "Dell l") or doubled dots, and English lines keep the spaces the Latin reader dropped ("Date:15/07/2020"); what cannot be settled is flagged for review.
- Licence: InstaConvert is now proprietary; third-party notices unchanged. الرخصة: «إنستا كونفرت» أصبح برنامجًا مملوكًا، وإشعارات المكوّنات الخارجية كما هي.
- Licence changed from MIT to Apache-2.0 (owner decision, 2026-11-04; nothing had been released yet). Added NOTICE, TRADEMARKS.md and the OFL text for the bundled fonts.
- Workspace scaffold: canonical document `instaconvert/doc@1`, self-registering checks/exporters/engines.
- Strict Arabic/English number and date parsers (port of InstaWords `normalize.ts`, 70 shared vectors).
- Checks: numbers, dates, serials, printed total, running balance, two-reader agreement, completeness.
- Exports: Excel (RTL, typed cells, Review sheet with crops), Word (RTL), text.
- Ruled-table grid detector and deskew; text-layer reading with visual→logical order.
- Sandboxed `--worker` process in a Job object (memory cap, kill-on-close, no children).
