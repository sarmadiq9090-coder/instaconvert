# Changelog

## Unreleased
- «قبول الكل» (Ctrl+Shift+Enter) لا يقبل اقتراحات فواصل الأرقام الهندية (`sep_hard_pair` وأسئلة `sep_*_ask`) ولا اقتراحات عمود تذهب في الاتجاهين، فتبقى مفتوحة لمراجعتها واحدًا واحدًا، والعدد المعروض يطابق ما يفعله الخادم. Accept all (Ctrl+Shift+Enter) no longer accepts Arabic-Indic separator suggestions (`sep_hard_pair`, `sep_*_ask`) or a column whose suggestions go both ways: they stay open for review one by one, and the count shown matches what the server does.
- الأرقام الهندية: مبلغ بفاصلة واحدة بعدها ثلاث مراتب («١٬٢٣٤» أو «١٫٢٣٤») قد تكون فاصلته آلافًا أو كسرًا، فإن لم يحسمها العمود ولا المجموع ولا الرصيد عُلِّم للمراجعة (تنبيه `sep_hard_pair`) مع القراءة الأخرى اقتراحًا، ولا تتغيّر القيمة إلا بقبول المستخدم. Arabic-Indic amounts with one separator before exactly 3 digits («١٬٢٣٤» or «١٫٢٣٤») that neither the column, the total nor the balance settles are flagged for review (warning `sep_hard_pair`, its own check in `checks/separators`), with the other reading as a suggestion; the value changes only if the user accepts it.
- Licence: InstaConvert is now proprietary; third-party notices unchanged. الرخصة: «إنستا كونفرت» أصبح برنامجًا مملوكًا، وإشعارات المكوّنات الخارجية كما هي.
- Licence changed from MIT to Apache-2.0 (owner decision, 2026-11-04; nothing had been released yet). Added NOTICE, TRADEMARKS.md and the OFL text for the bundled fonts.
- Workspace scaffold: canonical document `instaconvert/doc@1`, self-registering checks/exporters/engines.
- Strict Arabic/English number and date parsers (port of InstaWords `normalize.ts`, 70 shared vectors).
- Checks: numbers, dates, serials, printed total, running balance, two-reader agreement, completeness.
- Exports: Excel (RTL, typed cells, Review sheet with crops), Word (RTL), text.
- Ruled-table grid detector and deskew; text-layer reading with visual→logical order.
- Sandboxed `--worker` process in a Job object (memory cap, kill-on-close, no children).
