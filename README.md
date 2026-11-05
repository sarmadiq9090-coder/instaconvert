# InstaConvert

**بالعربية:** برنامج مجاني ومفتوح المصدر لويندوز يحوّل ملفات PDF والصور (كشوف الحسابات، السجلات، الجداول الممسوحة، صور الهاتف) إلى Excel وWord ونص، بالعربية والإنجليزية. يقرأ كل خلية ويطابقها مع المجموع المطبوع والرصيد الجاري، ويُعلِّم كل رقم يشكّ فيه. **لا شيء يُصحَّح بصمت:** الأصل يبقى ظاهرًا بجانب أي تعديل.

- يعمل على جهازك بلا إنترنت وبلا حساب، مجانًا للأبد.
- واجهة عربية وإنجليزية تتبع لغة ويندوز، ووضع فاتح وداكن.
- الحالة الآن: **قيد البناء**. لا توجد نسخة منشورة بعد.
- الرخصة: Apache-2.0. الاسم والأيقونة علامتان تجاريتان ([TRADEMARKS.md](TRADEMARKS.md)).

**English:** a free, open-source Windows app that turns PDFs and images (bank statements, ledgers, scanned tables, phone photos) into Excel, Word and text, in Arabic and English. Every cell is read, reconciled against the printed total and running balance, and every doubtful number is flagged. Nothing is corrected silently.

Status: **in development**, no release yet. Accuracy and speed figures are published only from the CI accuracy gate (`bench/accuracy.json`); until then the app shows targets, not claims.

## For developers

Rust workspace + vanilla-JS UI (no build step). Start with [CLAUDE.md](CLAUDE.md) (rules, layout, contracts) and [OWNERS.toml](OWNERS.toml).

```sh
cargo test --workspace
cargo xtask sync --check && cargo xtask lint
cargo run -p app -- --serve 8791      # prints http://127.0.0.1:8791/?k=<launch key> token=<API token>
cargo run -p app -- --cli file.pdf --out file.xlsx
```

Licence: [Apache-2.0](LICENSE) (see [NOTICE](NOTICE)). "InstaConvert" and "FastKiwi" are trademarks: forks must use another name and icon ([TRADEMARKS.md](TRADEMARKS.md)). Third-party notices: [NOTICES.md](NOTICES.md).
