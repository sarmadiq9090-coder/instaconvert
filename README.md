# InstaConvert

**بالعربية:** برنامج لويندوز يحوّل ملفات PDF والصور (كشوف الحسابات، السجلات، الجداول الممسوحة، صور الهاتف، الكتب الرسمية والفواتير)، بالعربية والإنجليزية، إلى ست صيغ: Excel وWord وPowerPoint وPDF قابل للبحث وصور الصفحات (JPG أو PNG في ملف zip) ونص. يقرأ كل خلية ويطابقها مع المجموع المطبوع والرصيد الجاري، ويُعلِّم كل رقم يشكّ فيه. **لا شيء يُصحَّح بصمت:** في شاشة المراجعة يظهر الأصل بجانب أي تعديل، ويبقى محفوظًا في ملفات Excel وWord وPowerPoint والنص. أما PDF وصور الصفحات فهي الصفحة نفسها كما هي، ولا تظهر عليها التعديلات.

- يعمل على جهازك بلا إنترنت وبلا حساب.
- واجهة عربية وإنجليزية تتبع لغة ويندوز، ووضع فاتح وداكن.
- القراءة الآن بالوضع السريع على الجهاز. وضع الدقة العالية قيد الإصلاح. القراءة عبر الإنترنت بمفتاحك أنت مبنية لكنها متوقفة افتراضيًا ولم تُجرَّب بعد مع خدمة حقيقية.
- الحالة الآن: **قيد البناء**. لا توجد نسخة منشورة بعد. التفاصيل في [ROADMAP.md](ROADMAP.md).
- الرخصة: برنامج مملوك، جميع الحقوق محفوظة ([LICENSE](LICENSE))، وإشعارات المكوّنات الخارجية في [NOTICES.md](NOTICES.md). الاسم والأيقونة علامتان تجاريتان ([TRADEMARKS.md](TRADEMARKS.md)).

**English:** a Windows app that turns PDFs and images (bank statements, ledgers, scanned tables, phone photos, official letters and invoices), in Arabic and English, into six formats: Excel, Word, PowerPoint, searchable PDF, page images (JPG or PNG, in a zip) and text. Every cell is read, reconciled against the printed total and running balance, and every doubtful number is flagged. Nothing is corrected silently: the Review screen shows the original beside any fix, and Excel, Word, PowerPoint and text files keep it. Searchable PDF and page images are the page itself as it was, so fixes do not appear on them.

Reading today is the on-device Fast mode. High-accuracy mode is still being fixed. Online reading with your own key is built but off by default, and has not yet been tried against a real service.

Status: **in development**, no release yet (see [ROADMAP.md](ROADMAP.md)). Accuracy and speed figures are published only from `bench/accuracy.json`, which still says `measured: false`, so the app shows targets, not claims.

## For developers

Rust workspace + vanilla-JS UI (no build step). Start with [CLAUDE.md](CLAUDE.md) (rules, layout, contracts) and [OWNERS.toml](OWNERS.toml).

```sh
cargo test --workspace
cargo xtask sync --check && cargo xtask lint
cargo run -p app -- --serve 8791      # prints http://127.0.0.1:8791/?k=<launch key> token=<API token>
cargo run -p app -- --cli file.pdf --out file.xlsx
```

Licence: proprietary, all rights reserved ([LICENSE](LICENSE)). "InstaConvert" and "FastKiwi" are trademarks ([TRADEMARKS.md](TRADEMARKS.md)). Third-party components keep their own licences: [NOTICES.md](NOTICES.md).
