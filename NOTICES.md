# Third-party notices

InstaConvert is licensed under Apache-2.0 (see `LICENSE` and `NOTICE`). It ships or downloads the
components below; each keeps its own licence. The portable package and the MSIX contain a
`licenses/` folder with the full licence texts named here. Texts that are not in that folder yet are
listed under "Not in the package yet", and the licences still waiting for the owner's ruling under
"Not settled".

| Component | Licence | Where / source |
|---|---|---|
| PDFium (bblanchon/pdfium-binaries chromium/8125) | PDFium: BSD-3-Clause and Apache-2.0 text in `licenses/pdfium/pdfium.txt`. The binaries project: `licenses/pdfium/LICENSE` | `pdfium.dll` next to the exe; https://github.com/bblanchon/pdfium-binaries |
| ↳ bundled in PDFium: FreeType | FreeType License (FTL) | `licenses/pdfium/freetype.txt` |
| ↳ bundled in PDFium: libjpeg-turbo | IJG + BSD-3-Clause + zlib | `licenses/pdfium/libjpeg_turbo.*` |
| ↳ bundled in PDFium: abseil, agg23, dragonbox, fast_float, HarfBuzz, highway, ICU, lcms, llvm-libc, OpenJPEG, libpng, simdutf, zlib | each file's own text | `licenses/pdfium/*.txt` (copied from the PDFium build) |
| ONNX Runtime 1.23.2 (`onnxruntime.dll`) | MIT, © Microsoft | `licenses/onnxruntime-LICENSE.txt`; https://github.com/microsoft/onnxruntime |
| `ort` crate (Rust bindings for ONNX Runtime) | MIT OR Apache-2.0, © pyke.io | `licenses/ThirdPartyNotices-crates.txt`; https://github.com/pykeio/ort |
| PaddleOCR PP-OCR recognition models (`PP-OCRv6_rec_small.onnx`, `arabic_PP-OCRv5_rec_mobile.onnx`) | Not settled (see below) | ONNX files from https://www.modelscope.cn/models/RapidAI/RapidOCR, pinned by sha256 in the model manifest; originally https://github.com/PaddlePaddle/PaddleOCR |
| Arabic-Indic digit reader (`indic_crnn_v1.onnx`) | Not settled (see below) | This project's own model, from its `models-v1` release, pinned by sha256 in the model manifest |
| IBM Plex Sans Arabic, IBM Plex Sans, IBM Plex Mono | SIL OFL 1.1, © IBM Corp. | `ui/core/fonts/`, `licenses/OFL-fonts.txt` |
| Noto Naskh Arabic | SIL OFL 1.1, © The Noto Project Authors | `ui/core/fonts/`, `licenses/OFL-fonts.txt` |
| Noto Naskh Arabic, Noto Sans (embedded in searchable PDFs) | SIL OFL 1.1, © Google LLC | `exporters/pdf-ocr/fonts/`, `licenses/OFL-pdf-fonts.txt` |
| krilla (PDF writer) and its deps (pdf-writer, rustybuzz, skrifa…) | MIT OR Apache-2.0 | compiled in; `licenses/ThirdPartyNotices-crates.txt`; https://github.com/LaurenzV/krilla |
| Fluent UI System Icons | MIT, © Microsoft | `ui/core/icons.js` |
| option-ext 0.2.0 (via wry → dirs) | MPL-2.0, used unmodified | `licenses/ThirdPartyNotices-crates.txt`; source: https://crates.io/crates/option-ext, https://github.com/soc/option-ext |
| Other Rust crates | as each one declares, with its own text (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode-3.0 and others) | compiled in; `licenses/ThirdPartyNotices-crates.txt`, written by `packaging/third_party_notices.py` |
| Microsoft C/C++ runtime | Not settled (see below) | compiled into our exe and DLL files (`.cargo/config.toml`) |
| Microsoft WebView2 loader | Not settled (see below) | compiled in through `webview2-com-sys` |

Owner-approved licence exceptions (2026-11-04): ISC (`libloading`), Zlib (`zlib-rs`), PDFium's
bundled third-party code (FreeType, IJG, zlib), and MPL-2.0 for `option-ext` only.

## Not in the package yet

No local copy of these texts was available when this list was written, and none is written from
memory:

- ONNX Runtime 1.23.2's own `ThirdPartyNotices.txt`, from the pinned wheel.
- The MIT text of Fluent UI System Icons.
- The licence files of `krilla`, `webview2-com`, `webview2-com-macros` and `webview2-com-sys`:
  their crate packages have none.
- A licence text for the PaddleOCR PP-OCR models.

## Not settled

Waiting for the owner's ruling; nothing here is a statement that these are cleared:

- The licence of the PP-OCR model weights, and of the ONNX conversions of them. The model manifest
  records Apache-2.0 as an assumption from PaddleOCR's code.
- The licence of `indic_crnn_v1.onnx`, and what its training used.
- The terms for the Microsoft C/C++ runtime compiled into our binaries.
- The terms for the Microsoft WebView2 loader compiled in through `webview2-com-sys`.
