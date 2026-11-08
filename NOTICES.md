# Third-party notices

InstaConvert is licensed under Apache-2.0 (see `LICENSE` and `NOTICE`). It ships or downloads the
components below; each keeps its own licence. The portable package and the MSIX contain a
`licenses/` folder with every full licence text listed here.

| Component | Licence | Where / source |
|---|---|---|
| PDFium (bblanchon/pdfium-binaries chromium/8125) | BSD-3-Clause / Apache-2.0 | `pdfium.dll` next to the exe; https://github.com/bblanchon/pdfium-binaries |
| ↳ bundled in PDFium: FreeType | FreeType License (FTL) | `licenses/pdfium/freetype.txt` |
| ↳ bundled in PDFium: libjpeg-turbo | IJG + BSD-3-Clause + zlib | `licenses/pdfium/libjpeg_turbo.*` |
| ↳ bundled in PDFium: zlib, libpng, lcms, OpenJPEG, ICU, HarfBuzz, abseil, others | zlib / libpng / MIT / BSD / Unicode | `licenses/pdfium/*.txt` (copied from the PDFium build) |
| ONNX Runtime (`onnxruntime.dll`) | MIT, © Microsoft | https://github.com/microsoft/onnxruntime |
| `ort` crate (Rust bindings for ONNX Runtime) | MIT OR Apache-2.0, © pyke.io | https://github.com/pykeio/ort |
| PaddleOCR PP-OCR models (detection, Arabic and multilingual recognition) | Apache-2.0, © PaddlePaddle Authors | https://github.com/PaddlePaddle/PaddleOCR; files pinned by sha256 in the model manifest |
| IBM Plex Sans Arabic, IBM Plex Sans, IBM Plex Mono | SIL OFL 1.1, © IBM Corp. | `ui/core/fonts/` with `ui/core/fonts/OFL.txt` |
| Noto Naskh Arabic | SIL OFL 1.1, © The Noto Project Authors | `ui/core/fonts/` with `ui/core/fonts/OFL.txt` |
| Noto Naskh Arabic, Noto Sans (embedded in searchable PDFs) | SIL OFL 1.1, © The Noto Project Authors | `exporters/pdf-ocr/fonts/` with `OFL.txt` |
| krilla (PDF writer) and its deps (pdf-writer, rustybuzz, skrifa…) | MIT OR Apache-2.0 | compiled in; https://github.com/LaurenzV/krilla |
| Fluent UI System Icons | MIT, © Microsoft | `ui/core/icons.js` |
| option-ext 0.2.0 (via wry → dirs) | MPL-2.0, used unmodified | source: https://crates.io/crates/option-ext, https://github.com/soc/option-ext |
| Unicode CLDR 49 number symbols (decimal, group, minus, plus, percent; a small generated table) | Unicode-3.0, © Unicode, Inc. | `crates/numparse/src/cldr_symbols.rs`, from npm `cldr-numbers-full` 49.0.0 by `crates/numparse/cldr/gen_symbols.py`; licence in `crates/numparse/cldr/LICENSE-UNICODE` |
| Other Rust crates | MIT / Apache-2.0 / BSD / ISC / Zlib / Unicode-3.0 (see `cargo deny list`) | compiled in |

Owner-approved licence exceptions (2026-11-04): ISC (`libloading`), Zlib (`zlib-rs`), PDFium's
bundled third-party code (FreeType, IJG, zlib), and MPL-2.0 for `option-ext` only.
