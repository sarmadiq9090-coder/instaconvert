# Roadmap

Release only when the app is complete (owner, 2026-11-04). "Built" means the code is in the workspace with tests; it does not mean measured. Nothing here is a claim about accuracy or speed.

| Area | State | What is true now |
|---|---|---|
| Contract `instaconvert/doc@1`, registries, xtask sync/owners/lint/bench | built | |
| numparse and 17 checks | built | numbers, dates, serials, totals, balance, agreement, completeness, columns, duplicates, hijri, invoice, letter, outliers, subtotals, templates, text-order, words |
| Grid detector, text layer, pipeline, worker + Job object | built | |
| PP-OCR readers (ONNX via ort), Indic dual reader | built | Five engines: `ppocr-v6s`, `ppocr-v5ar-num`, `ppocr-v5ar`, `indic-crnn`, `indic-knn`. Models are pinned by sha256 in the manifest in `crates/models`. |
| Reading modes | Fast: built. High accuracy: in progress | On this branch nothing in the pipeline reads differently for High accuracy, so it reads like Fast. The fix is on another branch. |
| Accuracy gate on the synthetic held-out corpus | gate built, nothing published | `cargo xtask bench --quick` runs it, locally and in a CI job; it fails on any silent numeric error, any accuracy drop or any flag-rate rise against `bench/gate/baseline-quick.json`. It writes `target/bench/`, not `bench/accuracy.json`, which still says `measured: false`, so the app shows no figures. |
| Exports: xlsx, docx, pptx, searchable PDF, page images (JPG, PNG), txt | built | Six tiles in the export dialog. Page images are always a zip, one file per page. |
| Original beside a fix, in the files | partly | xlsx: cell note, fields sheet, and a short Review sheet for fixed words. docx, pptx, txt: Review section, which with the Review option off still lists every fix. Searchable PDF and page images show the page as it was; a cell fix is in neither the picture nor the text layer. Fixed words and fields in letters are listed in the Review part, but the letter's own text stays as read. |
| tafqit (words vs figures), Hijri, column checks, text order, templates | built | `crates/tafqit` with `checks/words`, `checks/hijri`, `checks/columns`, `checks/text-order`, `checks/templates` with four templates in `templates/banks`. |
| Review screen, Match bar, keymap | built | The original is on screen beside each fix (table cells, fields, words). |
| Batch folders, history, crash log + Report a problem | built | |
| What's new | partly | Settings links to the releases page; there is no What's new screen. |
| Online modes with per-document consent | built, off | Azure Document Intelligence and Gemini with the user's own key, and chat hand-off. Off by default (`online_enabled`); the owner has not approved turning it on. Tested only against a local mock server: no real call to any provider has been made. |
| AppContainer sandbox | built | `--selftest` runs the worker in AppContainer and checks that it cannot connect, read the user's files, write or start processes. Without AppContainer a conversion fails closed. |
| Signed updater (minisign) | built, off | Fails closed: `packaging/keys` has no public key yet (owner item). |
| MSIX | built, test identity | `packaging/msix`, identity `FastKiwi.InstaConvert.Test` until the owner has a Partner Center identity. |
| Explorer menu | built | `packaging/shell-ext` (`instaconvert-shell.dll`). |

Known gaps and owner items are kept in [docs/handover/local-progress.md](docs/handover/local-progress.md).
