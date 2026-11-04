# Training and evaluation data sources

This file records every external data source that was considered for model training or evaluation,
together with its licence, the use we allow, and the reason. Licences were checked on 2026-11-04
from the sources linked below.

The owner's hard lines are:
- no user files;
- no outputs of ChatGPT, Gemini or Claude;
- clearly licensed data only;
- every model passes the held-out gate;
- no personal data.

**Use values:**
- **train**: may be used for training and for the gate.
- **eval-only**: may be used for measurement only, never for training.
- **ruling**: the dataset licence itself is clear, but the page images are third-party documents.
  The owner must give a licence ruling before we use it.
- **reject**: we do not use it.

**Phase values:** 1 covers Arabic and English statements, tables, letters, memos and invoices.
Phase 2 covers everything else.

## Used in batch-001

| Name | URL | Licence | Use | Size used | Lang | Phase | Notes |
|---|---|---|---|---|---|---|---|
| World Bank Open Knowledge Repository: Arabic editions, plus English editions of the same items | https://openknowledge.worldbank.org (item list: `sources/real-pdfs.json`) | CC BY 3.0 IGO. We checked `dc.rights` per item and kept only CC BY 3.0 IGO items; NC/ND items were filtered out. | train | 126 Arabic + 69 English PDFs; about 3 checked pages each per batch | ar, en | 1 | Real reports with tables, from many producers (2005–2026). Attribution: "© World Bank, CC BY 3.0 IGO" plus the title and URL, recorded per document in `manifest.jsonl`. Third-party figures inside the reports are only page context. Each PDF is deleted after extraction; its URL and sha256 are kept. |
| U.S. IRS publications and blank forms (26 documents, e.g. Pub 15, 15-T, 17, 334, 463, 583, 596, 946; Forms 1040, 941, 1065, 1120, 990, Schedule C, 1099-MISC; 1040 instructions) | https://www.irs.gov/forms-instructions | Public domain: a U.S. federal government work (17 U.S.C. 105) | train | up to 12 pages each | en | 1 | These include wage-bracket and tax tables, plus sample ledgers in Pub 583. The forms are blank, so there is no personal data. |
| Arabic Wikinews | https://ar.wikinews.org (dump `arwikinews-latest-pages-articles.xml.bz2`) | CC BY 2.5. This covers text published before 2024-08-21; later text is CC BY-SA 4.0. We kept only pages whose latest revision predates 2024-08-21. | train (running text) | 7,066 articles | ar | 1 | Bodies and subjects of synthetic letters and memos. Attribution: "Wikinews contributors" plus the page URL, recorded in `corpus-ar.jsonl`. The split is per article. |
| English Wikinews | https://en.wikinews.org (dump) | CC BY 2.5. This covers text from 2005-09-25 to 2024-12-16; text before 2005-09-25 is public domain. We kept only pages whose latest revision predates 2024-12-16. | train (running text) | 2,366 articles | en | 1 | Same use as Arabic Wikinews. |
| Wikidata given names and cities | https://query.wikidata.org | CC0 1.0 | train | 354 male names, 130 female names, 1,205 cities | ar+en | 1 | Fictional people and companies are built from these. No real person's record is used. |
| Google Fonts (`google/fonts`): 23 Arabic and 24 Latin families | https://github.com/google/fonts | OFL-1.1, or Apache-2.0 for Arimo, Tinos and Cousine | render only | 94 files, 50 MB | ar+en | 1 | Fonts are used only to render images and are never shipped. Ten families are held out for the gate (`fonts.py`). |
| FrequencyWords `ar_50k` | https://github.com/hermitdave/FrequencyWords | Code MIT; data CC BY-SA 4.0 (from OpenSubtitles) | filter only | 50k words | ar | 1 | Used only to reject broken Arabic text layers in `pdf_labels.py`. It never becomes a label or image. |
| Tatoeba sentences | https://tatoeba.org/en/terms_of_use | CC BY 2.0 FR | train (optional) | — | ar+en | 1 | `corpus.py` supports it, but it is not used in batch-001 (sentences are short). |

## Candidates, not downloaded yet (disk is limited; a Kaggle dataset can hold them later)

| Name | URL | Licence | Use | Size | Lang | Phase | Notes |
|---|---|---|---|---|---|---|---|
| SynthTabNet | https://github.com/IBM/SynthTabNet | CDLA-Permissive-1.0 (we checked LICENSE.md) | train | 600k tables, about 27 GB in 4 parts (the `sparse` part is 3 GB) | en | 1 | The tables are synthetic, so there are no third-party pages. It is best for borderless and financial table structure. |
| World Bank Open Data API | https://data.worldbank.org (API, `/v2/ar/...` for Arabic indicator names) | CC BY 4.0 | train | — | ar+en | 1 | Real numbers with Arabic and English labels, to be rendered as tables by our generator. This is the next step for `table`. |
| FinTabNet / FinTabNet.c | https://huggingface.co/datasets/bsmock/FinTabNet.c | CDLA-Permissive-1.0 / 2.0 | ruling | 3.4 GB | en | 1 | Financial tables. The pages come from S&P 500 annual reports, whose copyright belongs to the companies; IBM and Microsoft distribute them under CDLA-P. |
| DocLayNet v1.1 | https://huggingface.co/datasets/ds4sd/DocLayNet-v1.1 | CDLA-Permissive-1.0 | ruling | 80k pages, about 28 GB | mostly en | 1 (layout) | Financial reports, laws, tenders and manuals. The licence is clear, but the pages are third-party documents. |
| PubTables-1M | https://huggingface.co/datasets/bsmock/pubtables-1m | CDLA-Permissive-2.0 | ruling | 117 GB | en | 2 | The images come from PMC; see the PubTabNet row below. |
| TableBank | https://github.com/doc-analysis/TableBank | Apache-2.0, as stated by the authors | ruling | about 400k | en/zh | 2 | Crawled Word and LaTeX documents. |
| DocBank | https://huggingface.co/datasets/liminghao1630/DocBank | Apache-2.0 on HF; the paper says CC BY 4.0 | ruling | 500k pages | en | 2 | arXiv papers, which carry mixed licences. |
| KITAB-Bench | https://github.com/mbzuai-oryx/KITAB-Bench (arXiv 2502.14949) | CC BY 4.0 for the benchmark as a whole; the component datasets carry their own terms | eval-only | 8,809 samples | ar | 1 (eval) | Never train on it. Use it only after a per-component licence check (BCE-Arabic, PATS-A01, Hindawi, EvArest …). It is an external Arabic score. |
| Misraj/KITAB_pdf_to_markdown_reviewed | https://huggingface.co/datasets/Misraj/KITAB_pdf_to_markdown_reviewed | Apache-2.0 for the corrections; the images inherit KITAB-Bench terms | eval-only | 62 pages | ar | 1 (eval) | Human-corrected ground truth. |
| U.S. federal Arabic translations (SSA, CDC, ready.gov) | e.g. https://www.ssa.gov/pubs/ | Public domain (17 U.S.C. 105) | train | — | ar | 1 | SSA returned 403 from this environment. The IRS Arabic Pub 1 has a visual-order text layer, and our bidi gate drops it as designed. |
| Project Gutenberg (PD in the US) | https://www.gutenberg.org | Public domain; strip the PG trademark header | train | — | en (few ar) | 2 | Books. |
| Arabic Wikisource | https://ar.wikisource.org | Public domain, or a free licence per page (check the template) | train | — | ar | 2 | Classical books. The API rate-limited us (429). |
| gov.uk publications | https://www.gov.uk | Open Government Licence v3.0 | train | — | en | 2 | Reports and financial tables. |
| arXiv papers with CC0 or CC BY | https://arxiv.org | per paper | train | — | en | 2 | Academic papers. Filter by licence per paper. |
| UNESCO Open Access (Arabic) | https://unesdoc.unesco.org | CC BY-SA 3.0 IGO, typically | ruling | — | ar | 2 | ShareAlike. |
| medyas/arabic-ocr-printed-500k | https://huggingface.co/datasets/medyas/arabic-ocr-printed-500k | CC BY-SA 4.0 | ruling | 500k lines | ar | 1 | Synthetic line crops whose text and font provenance is not documented on the card. Check it before any use. |

## Rejected

| Name | URL | Licence | Reason |
|---|---|---|---|
| PubTabNet | https://github.com/ibm-aur-nlp/PubTabNet | Annotations CDLA-P-1.0; images under the PMC OA Subset terms; HF mirror tagged CDLA-Sharing-1.0 | The image licences are mixed, including NC, with no per-image licence. |
| PubLayNet | https://github.com/ibm-aur-nlp/PubLayNet | Annotations CDLA-P; images from PMC OA | Same reason as PubTabNet. |
| KHATT | https://pure.kfupm.edu.sa/en/publications/khatt-an-open-arabic-offline-handwritten-text-database/ | "Free for academic and research purposes" (KFUPM) | Research-only, and it is handwriting. An HF mirror's MIT tag is not authoritative. |
| APTI | (Arabic Printed Text Image DB) | No permissive licence found | Research distribution only. |
| PATS-A01 | https://faculty.kfupm.edu.sa/ics/muhtaseb/ArabicOCR/PATS-A01.htm | No licence stated | Not clearly licensed. |
| riotu-lab/SARD | https://huggingface.co/datasets/riotu-lab/SARD | CC BY-NC-ND 4.0 | NC and ND. |
| freococo/ocr_arabic_books, freococo/synth_shamela_ocr_arabic_books | huggingface.co/datasets/freococo | CC BY-NC-ND 4.0 | NC and ND. |
| alielfilali01/Hindawi-Books-dataset | https://huggingface.co/datasets/alielfilali01/Hindawi-Books-dataset | CC BY-NC 4.0 | NC; the rights belong to Hindawi. |
| FatimahEmadEldin/Gutenberg-Arabic-OCR-HTML-Pages | https://huggingface.co/datasets/FatimahEmadEldin/Gutenberg-Arabic-OCR-HTML-Pages | Apache-2.0 claimed | The text is Google Translate output (MT provider output). |
| HumynLabs/Arabic_Documents_Dataset_PDF | https://huggingface.co/datasets/HumynLabs/Arabic_Documents_Dataset_PDF | CC BY 4.0 claimed | There is no per-document provenance ("gathered from public domains"). |
| mohsin2026/arabic-pdf-books | https://huggingface.co/datasets/mohsin2026/arabic-pdf-books | MIT claimed | Scraped books; the MIT claim is not credible. |
| Unlicensed HF uploads (ahmedheakl/arocrbench_*, arabic_ocr_*, TheRealOKAI/*, saleh-c4/* …) | huggingface.co | No licence tag | Not clearly licensed. Some are also LLM-generated. |
| Bayanat-Labs/arabic-table-reasoning (questions) | https://huggingface.co/datasets/Bayanat-Labs/arabic-table-reasoning | CC BY 4.0 | The questions are machine-generated by an unnamed model. Take the World Bank data from the source API instead. |
| World Bank items under CC BY-NC / NC-ND 3.0 IGO (e.g. Annual Report 2026) | openknowledge.worldbank.org | NC / ND | Filtered out automatically by `dc.rights`. |
| WHO publications | https://www.who.int | CC BY-NC-SA 3.0 IGO | NC. |
| FinePDFs, PDFA (Common Crawl PDFs) | huggingface.co/datasets/HuggingFaceFW/finepdfs | ODC-By on the collection only | The documents themselves carry no licence. |
| Any user file, the owner's real statement, real bank statements, IDs or invoices | — | — | Owner hard line, and personal data. |
| Outputs of ChatGPT, Gemini or Claude | — | — | Owner hard line (ToS). All running text in images comes from the licensed corpora above. One exception needs a decision: the short field labels and item names in `synth_docs.py` were typed into the generator code by the Claude session that wrote it. These are about 150 short standard phrases such as «رقم الفاتورة» and "Subtotal", the same kind of list `bench/gen/textpdf.py` already contains. We consider them generator code rather than a model-output corpus, but they are flagged for the owner's ruling. If the owner rules against them, replace them with labels taken from the licensed corpora or Wikidata. |
