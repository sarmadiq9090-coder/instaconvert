# Third-party notices

| Component | Licence | Where |
|---|---|---|
| PDFium (bblanchon/pdfium-binaries chromium/8125) | BSD-3-Clause / Apache-2.0; bundles FreeType, ICU, libjpeg-turbo (IJG), zlib, lcms, OpenJPEG, libpng, abseil, HarfBuzz | `pdfium.dll` next to the exe; full texts in `licenses/pdfium/` of the package |
| IBM Plex Sans Arabic, IBM Plex Sans, IBM Plex Mono | SIL OFL 1.1 | `ui/core/fonts/` |
| Fluent UI System Icons | MIT | `ui/core/icons.js` |
| Rust crates | MIT / Apache-2.0 / BSD (see `cargo deny list`) | compiled in |
| option-ext 0.2.0 (via wry → dirs) | MPL-2.0, used unmodified; source: https://crates.io/crates/option-ext and https://github.com/soc/option-ext | compiled in |

Approved by the owner (2026-11-04): ISC (`libloading`), Zlib (`zlib-rs`) pdfium's bundled third-party code (FreeType, IJG, zlib), and MPL-2.0 for option-ext only.
