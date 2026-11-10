# Real-scan dev-set candidates (evaluation only), checked 2026-11-10

Scope: a 1,000-2,000-line real-scan dev set for Arabic + English printed documents. Every licence
below was read from the primary source given (dataset card at the stated revision, LICENSE file at
the stated commit, Zenodo/figshare API record or paper). Nothing was downloaded beyond cards,
LICENSE/README files and papers. "Not verified" means the primary source does not say and the
data was not opened.

Not one candidate meets every requirement: Arabic, printed, real scan, human transcription at
line or word level with boxes, and a permissive licence. The Arabic options with permissive
licences have page-level text only and no boxes. Line or word boxes would have to come from our
own alignment, followed by a human check.

## A. Usable or conditionally usable (permissive or commercial-compatible licence)

| # | Dataset | Primary source (version) | Licence (SPDX) + extra terms | Lang | Real scan? | Truth level / boxes | How truth was made | Size / download | Arabic-Indic digits / tables |
|---|---|---|---|---|---|---|---|---|---|
| 1 | **Misraj-DocOCR** (Baseer benchmark) | https://huggingface.co/datasets/Misraj/Misraj-DocOCR, revision `7177bf70f77ce259890d6af0bef53f18faf26ec9`; paper arXiv:2509.18174 | `Apache-2.0` (card). The card names no image sources or rights; the page images come from books, magazines, reports and forms. | ar | **Mixed.** The card says "400 expertly verified pages (real + synthetic)" and no field marks which pages are which. A third-party audit (github.com/Antonhansel/arabic-ocr-bench, commit `dd986e3`) picked 47 real pages (37 scans, 10 phone photos) out of the 400. | Page-level Markdown/HTML (tables as HTML). **No boxes.** | Paper: "every image in the dataset has been meticulously reviewed by human experts" (human-verified). | 400 pages; parquet 537 MB | Tables yes: the benchmark scores TEDS. Arabic-Indic digits not verified (row viewer was down). |
| 2 | **NOD: Noisy OCR Dataset, Yarmouk collection** | Zenodo https://doi.org/10.5281/zenodo.5068735 (v1.0.0, 2021-07-06, latest version) | `CC-BY-4.0` on the Zenodo record. The seed is the Yarmouk Arabic OCR Dataset (Abu Doush et al. 2018), whose own licence could not be read (Kaggle needs a login), and its text is Arabic Wikipedia (CC BY-SA upstream). | ar | **Yes.** "Arabic Wikipedia articles printed to paper and scanned". Use only `yarmouk_01_col` (clean colour scans); the other 43 versions add artificial noise. | Page/article-level plain text. **No boxes.** | The truth is the source text that was printed, not a transcription. It is exact by construction, but nobody checked it line by line. | 100 pages; `yarmouk_01_col.tar.lzma` 41.9 MB + `ground_truth.tar.lzma` 0.25 MB | Wikipedia prose: few tables. Digits not verified. |
| 3 | **KITAB_pdf_to_markdown_reviewed** (corrected KITAB-Bench PDF→MD) | https://huggingface.co/datasets/Misraj/KITAB_pdf_to_markdown_reviewed, revision `8890d721c660cd027839bc8bc48634552fe7aec6` | `Apache-2.0` on the card. It derives from KITAB-Bench data, whose licence is **unclear** (see B). | ar | **Mostly no.** KITAB paper: 33 "PDFs from online sources". The pages are PDF renders, not scans, although some PDFs contain scans. | Page-level Markdown, tables included. **No boxes.** | The card says "manually reviewed and corrected the ground truth". KITAB paper: "we then manually annotated them". | 62 records; 68 MB | KITAB paper: the PDFs were chosen for "richly formatted tables ... Arabic numerals". |
| 4 | **EvArEST** (Everyday Arabic-English Scene Text) | https://github.com/HGamal11/EvArEST-dataset-for-Arabic-scene-text, commit `ba3e049`; IEEE Access 2021 | `BSD-3-Clause` (repo LICENSE, "Copyright (c) 2021, Heba Hassan"). The data sits on Google Drive links in the README, and the LICENSE does not say outright that it covers the images. | ar + en | Yes, but these are **scene photos** (signs), not documents. | Word level: 4-point polygons (detection set, 510 images) and 7,232 word crops with text. | Manual annotation (paper). The method was not quoted from the README. | Drive archives; sizes not checked | Not documents: no tables. Digits not verified. |
| 5 | **CORD v2** (receipts) | https://github.com/clovaai/cord, commit `327310c`; https://huggingface.co/datasets/naver-clova-ix/cord-v2, revision `7f0115a` | `CC-BY-4.0` (README: "licensed under a Creative Commons Attribution 4.0 International License"). Some fields were removed "due to Indonesian legal issues". | id/en (Latin script), many numbers | Yes: real receipt photos. | Word level with boxes, grouped into lines, plus semantic labels. | Manual annotation (paper). The annotation method was not checked from a primary source (OpenReview was blocked). | 1,000 receipts (800/100/100); HF repo storage about 15 GB | Western digits, prices and totals. Receipt line items work like tables. |
| 6 | **TabRecSet** (tables in the wild) | figshare https://doi.org/10.6084/m9.figshare.20647788 (v9); GitHub MaxKinny/TabRecSet commit `338f57b`; Sci Data 2023, doi 10.1038/s41597-023-01985-8 | **Conflicting:** figshare record `CC-BY-4.0`; GitHub README "Creative Commons Attribution-ShareAlike 4.0" (`CC-BY-SA-4.0`). Both allow commercial use. Images were collected from the web with a "Usage Rights" filter. | en + zh (+21,228 generated images: exclude them) | Yes: "scanned to camera-taken images ... financial invoices". | Cell polygons, structure and cell text. | Text typed by human annotators in the TableMe tool. Separate Tencent OCR annotations also exist: do not use them as truth. | 15,542 English images (of 32,072); archive 3.4 GB | Tables yes. Western digits. |
| 7 | **NAF** (National Archives Forms) | https://github.com/herobd/NAF_dataset, commit `92df0e0` | `CDLA-Permissive-1.0` (LICENSE file) | en | Yes: historical US forms (National Archives, FamilySearch). | Printed and handwritten text boxes with transcriptions. | README: "Printed text transcriptions ... are from Tesseract. The test/valid set ones were hand corrected, but the train set was only hand corrected a little." **Use test and valid only.** | v2: 708 train / 75 valid / 77 test images | Forms with handwriting mixed in; tables partly. |
| 8 | **Bayanat Arabic Document Atlas, `reference_pairs` only** | https://huggingface.co/datasets/Bayanat-Labs/arabic-document-atlas, revision `cf3f850`, snapshot v0.3.0 | Component-specific (DATA_LICENSE.md): reference-pair images "under their file-specific CC BY-SA 4.0 assertions", text CC BY-SA 4.0 (`CC-BY-SA-4.0`). The main `pages` tier is machine OCR (Apple Vision), so it is **not** usable as truth. | ar | "Those PDF renders may be scanned or born digital" | Page body text. **No boxes.** | Arabic Wikisource community proofreading; "Bayanat did not independently proofread it". | 289 pages from **only 2 source PDFs**; 78 MB | Classical books. |

Share-alike (CC BY-SA) allows commercial use. Using the data internally for evaluation triggers
no obligations. Only redistributing adapted data does, so rows 6 and 8 stay usable, but they sit
outside the requested permissive list. The owner must make that licence ruling.

## B. EXCLUDED (with reasons)

| Dataset | Primary source checked | Reason |
|---|---|---|
| **KITAB-Bench** (all subsets: ourslines 378 lines, tables 456, patsocr 500, evarest 800, muharaf, isippt, hindawi, arabicocr, khatt...) | GitHub mbzuai-oryx/KITAB-Bench commit `06183eb` (LICENSE: MIT, "Copyright (c) 2025 Ahmed Heakl"); HF `ahmedheakl/arocrbench_*` cards; arXiv:2502.14949 | **Licence unclear.** The MIT LICENSE sits in a code repo. The HF data cards carry no licence (only `arocrbench_khatt` says `mit`, though the upstream KHATT terms differ), and the paper states no data licence. The subsets re-pack upstream datasets that have their own terms. The `tables` subset is **synthetic**: paper, "456 samples for Tables-to-CSV/HTML ... generated through our five-phase LLM-assisted ... pipeline", with a `code` field holding the rendering code. |
| **PATS-A01** | https://faculty.kfupm.edu.sa/ICS/muhtaseb/ArabicOCR/PATS-A01.htm | **Licence unclear:** the page states no licence, terms or citation rule. The page also does not say whether the images were scanned or generated, yet one text is set in 8 fonts (Arial, Tahoma, ...), so it is not a set of real document scans. |
| **OpenITI MAKHZAN** | Zenodo doi 10.5281/zenodo.19861912 (v2026.1.2) and 16410106 (v2025.1.1) | `CC-BY-NC-SA-4.0`: non-commercial. |
| **OpenITI OCR_GS_Data** | github.com/OpenITI/OCR_GS_Data commit `946b966` | README: "published under a ... (CC BY-NC-SA 4.0) license": non-commercial. |
| **OpenITI arabic_print_data** | github.com/OpenITI/arabic_print_data commit `0e7ded8` | No LICENSE file and the README states no licence: **unclear**. The same data appears in NC-licensed MAKHZAN. |
| **Muharaf** | HF `aamijar/muharaf-public` revision `20f5f28` | `CC-BY-NC-SA-4.0` and handwritten manuscripts. Mirrors such as `omarabb315/Muharaf` (apache-2.0) and `cyttic/muharaf-lines-eval` (mit) relabel the licence; do not trust them. |
| **KHATT** | 2012/2014 papers (KFUPM). The official site's terms were not retrievable. | Handwritten. The terms say only "freely available to researchers ... for research": **unclear / research use**. Mirrors relabel it MIT without authority. |
| **IAM Handwriting** | fki.tic.heia-fr.ch returned 503 at check time | Handwritten. The terms could not be read. |
| **FUNSD** | https://guillaumejaume.github.io/FUNSD/work/ | "solely for non-commercial, research and educational purposes". |
| **XFUND** | github.com/doc-analysis/XFUND commit `926b5c5` | `CC-BY-NC-SA-4.0`. |
| **SROIE** (ICDAR 2019 receipts) | Paper arXiv:2103.10213 (1,000 scanned receipts, 600/400, line boxes + text). RRC site (rrc.cvc.uab.es) returned 503 / TLS failure. | **Licence unclear from the primary source.** The MMOCR dataset zoo (secondary) lists "CC BY 4.0". The HF/GitHub mirrors carry no licence or only a code licence (MIT for zzzDavid's code). Re-check the RRC page before any use. |
| **ICDAR MLT 2017/2019** (includes Arabic scene text) | RRC site unreachable | Licence unclear; scene text, not documents. |
| **DocBank** | github.com/doc-analysis/DocBank commit `7078c6e` (Apache-2.0) | Licence OK, but the pages are born-digital arXiv PDFs and the labels are "constructed using a weak supervision approach": not real scans and not human truth. |
| **RVL-CDIP / IIT-CDIP** | HF `aharley/rvl_cdip` revision `03f14a4` (license: other → UCSF Industry Documents copyright page) | No human transcription (class labels only; IIT-CDIP text is machine OCR). Licence: other/unclear. |
| **Yarmouk Arabic OCR Dataset** (full, about 4.6k articles) | Kaggle `eyadwin/yarmouk-ocr-dataset`; metadata needs a login | Licence unclear. Its 100-page subset is usable through NOD (A-2). |
| **clouda-ocr-real-arabic-printed-pages** | HF revision `cf10968` | Source `freococo/ocr_arabic_books` is `CC-BY-NC-ND-4.0`; the card says "RIGHTS_PENDING". |
| **freococo/ocr_arabic_books**, **freococo/synth_shamela_ocr_arabic_books** | HF cards | `CC-BY-NC-ND-4.0`. |
| **medyas/arabic-ocr-printed-500k**, **loay/arabic-ocr-synthetic-scans-faker-300k**, **KhalfounMehdi/arabic-latin-invoices-synthetic**, SARD, APTI | HF cards / papers | Synthetic renders. |
| **HumynLabs/Arabic_Documents_Dataset_PDF** | HF revision `078cf88` (cc-by-4.0) | PDFs only, with no ground-truth transcription. Its card also lists "Commercial reuse of copyrighted content" as out of scope. |
| **HeshamHaroon/arabic-turath-ocr** | HF revision `1b33a86` | No licence and no description: unclear. |
| **Bayanat atlas `pages` tier** | as in A-8 | The truth is machine OCR (Apple Vision), not human. |
| **arabic-ocr-bench** (Antonhansel) | GitHub commit `dd986e3` (code MIT) | Holds no data. It is a harness that rebuilds 96 real pages from NOD and Misraj-DocOCR. Useful as a reference for page selection and a CER baseline. |

## C. Practical note for a 1,000-2,000-line set

- Arabic real-scan lines available under permissive licences: Misraj-DocOCR real pages (about 47
  real out of 400, by the third-party audit) and NOD Yarmouk (100 scanned pages). At roughly 20-30
  lines per page these give about 3,000-4,000 lines. **Both are page-level only**, so line boxes
  must come from aligning our own detector's lines to the truth, followed by a human check.
- English and numbers: CORD (receipts, word boxes), TabRecSet English (tables, cell text) and the
  NAF test/valid split.
- Arabic invoices, statements, receipts or forms: **no permissive real-scan source with human
  truth was found.** A small owner-made set (synthetic content, printed then scanned or
  photographed) would fill that gap.
