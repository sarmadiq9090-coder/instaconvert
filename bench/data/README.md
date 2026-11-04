# bench/data: licensed training and gate data (self-labelled)

These scripts build OCR, layout and table training data that is **legal and labelled exactly**,
as an addition to the synthetic statement generator in `bench/gen/`. The data itself is never
committed: it lives in `/home/user/ic-data/` and is announced to the trainer through a manifest
path. Licences and decisions are recorded in [SOURCES.md](SOURCES.md).

Run every script with `python -I`. The scripts add only their own folder to `sys.path`, so a
downloaded file can never be imported as code. Downloads go to their own folders, and no script
ever runs a downloaded file.

## Pipeline

```sh
D=/home/user/ic-data
python -I bench/data/fonts.py  $D/fonts                     # OFL/Apache fonts + train/gate font split
python -I bench/data/corpus.py $D/raw $D/corpus             # Wikinews CC BY 2.5 text (+ Tatoeba) + Arabic filter lexicon
python -I bench/data/fetch.py  bench/data/sources/real-pdfs.json $D/raw   # real PDFs, sha256 recorded
python -I bench/data/build_batch.py --out $D/batch-001 --fonts $D/fonts --corpus $D/corpus \
   --names $D/raw/wikidata --sources bench/data/sources/real-pdfs.json --raw $D/raw \
   --synthetic 450 --real-pages 3 --workers 3 --delete-raw
python -I bench/data/viz.py PAGE.json PAGE.jpg out.png       # eyeball boxes
```

Wikidata names come from three SPARQL CSVs, saved in `$D/raw/wikidata/{male,female,cities}.csv`
with `ar,en` columns (CC0). The queries are in `sources/wikidata.sparql`, and
`synth_docs.Res` documents the format.

| Script | What it does |
|---|---|
| `fonts.py` | Downloads OFL and Apache font families from `google/fonts` and records their cmap coverage (Arabic, Arabic-Indic digits). It assigns each **family** to `train` or `gate`; the gate families are fixed. |
| `corpus.py` | Builds the licensed running text, one record per article. It also writes `lexicon-ar.txt`, which is used only as a filter. |
| `textlib.py` | Provides the bidi tools: UBA levels, L2 reordering, and line layout with an exact **word box** for every word. Each laid-out line is cross-checked against the Rust UBA (`python-bidi`), and a mismatch drops the line. |
| `synth_docs.py` | Holds the Phase-1 templates: `statement`, `invoice`, `letter` (Iraqi/Arab official letter: letterhead, «العدد/التاريخ/الموافق» with a Hijri date, «إلى/», «م/», salutation, body, closing, signature, stamp, «نسخة منه إلى») and `memo`. Each comes in `ar`, `en` and `mixed`, with Arabic-Indic digits in some Arabic documents and four table styles (grid, hlines, zebra, borderless). |
| `pdf_labels.py` | Self-labels real text-layer PDFs (rules below). |
| `degrade.py` | Applies scan, fax and photo degradations (rotation, blur, noise, JPEG, binarisation, speckle, ink, perspective, lighting, motion blur). The homography is kept, so every box is transformed exactly. |
| `build_batch.py` | Runs everything and writes the manifest, labels, crops and a summary with disjointness checks. It stops when the shared disk has less than `--min-free-gb` free. |

## Text-layer trust rules (`pdf_labels.py`)

1. A page is skipped if it is a scan: a full-page image or invisible text (render mode 3). That
   text layer is someone else's OCR, not ground truth.
2. A line is dropped on any Unicode map error, U+FFFD, private-use or control character, or
   presentation form.
3. **Lam-alef repair.** When both letters of a ligature glyph share one box, they are put in
   logical order. This fixes the common InDesign/Word "األ" → "الأ" export bug.
4. **Bidi check, per line.** The stream text is taken as logical order, the UBA is applied, and the
   resulting visual order must match the glyphs' x positions on at least 98% of adjacent pairs.
   This rejects visual-order layers, reversed Latin runs and scrambled lines. Example: IRS Arabic
   Pub 1 has a visual-order layer and is fully dropped.
5. **Mirrored brackets.** Some producers store the glyph «)» for a logical «(» inside RTL text.
   This is decided once per page by vote and repaired; if it is ambiguous, the line is dropped.
6. **Persian code points used for Arabic glyphs.** U+06CC, U+06BE and U+06A9 in initial or medial
   form are mapped to ي ه ك. A final U+06CC is drawn dotless, so it becomes ى. Any other case is
   dropped.
7. **Lexicon.** At least 85% of a page's Arabic tokens, and at least 60% of each line's, must be
   known. Unknown tokens with a ligature-swap signature drop the line.
8. **Misplaced marks.** If a page's producer puts tashkeel on the wrong line (orphan marks), all
   tashkeel is stripped from that page's labels, and the page is tagged `tashkeel: "stripped"`.
9. **Page acceptance.** A page is kept only if no more than 10% of its lines fail for
   broken-layer reasons and no more than 5% fail the bidi check. Failed lines stay on the page as
   `ignore: true` boxes, which trainers should mask, and `complete: false` marks such pages.
10. **Line splitting.** Latin-only lines are split at gaps wider than 3 em, where pdfium joins
    form columns.
11. **Spaces must match the ink.** Between two visually adjacent glyphs, a stream space needs a
    gap of at least 0.05 em, and no space allows at most 0.2 em. We measured this on WB Arabic and
    IRS pages. It catches producers that put a space or bracket in the wrong place, as in
    «بالموارد( انظر» when the image shows «بالموارد (انظر».
12. **Control characters.** U+0002, used by producers as an end-of-line soft hyphen, becomes "-".
    Private-use symbol glyphs (check boxes) become ignore regions.
13. **Table cells.** Cells come from ruled tables found by pdfplumber (geometry only). A table is
    kept only if every checked text line inside it lies within a single cell.
14. **Line crops.** A crop is skipped if another line's ink would fall inside it, because the
    label could not then match the image.

## Output format (`/home/user/ic-data/batch-NNN/`)

- `manifest.jsonl` has one record per **document**:
  - identity: `doc_id`, `kind` (`synthetic` or `real-pdf`);
  - source: `source_url`, `landing`, `title`, `publisher`;
  - licence: `licence`, `licence_url`, plus `content_licences` and `corpus_docs` for synthetic
    documents;
  - `sha256` (of the source PDF, or of the synthetic labels);
  - `split` (`train` or `gate`), `lang` (`ar`, `en` or `mixed`);
  - `doc_type` (`statement`, `invoice`, `letter`, `memo`, `book`, `table`, `form`, `mixed`);
  - `phase`, `pages`, `fonts`, `ar_digits`, and `extract_stats` (why pages were dropped).
- `manifest-summary.json` holds counts per split, language and document type, the font split, and
  the **disjointness checks**: document, sha256, synthetic-font, real-font-family and
  corpus-article overlap between train and gate, all of which must be 0 or empty.
- `labels/pages-<split>.jsonl` has one record per page:
  - `image`, `width`, `height`, `dpi`, `lang`, `doc_type`, `degrade` (the operations applied);
  - `lines[]`: `text` (logical, NFC), `text_visual` (display order with mirroring, as the pixels
    show it), `lang`, `bbox` (axis-aligned) and `quad` (8 numbers after degradation), `words[]`
    each with `text` and `bbox`/`quad`, `font`, `size_px`, `block`, `ignore`;
  - `blocks[]`: `type` (`letterhead`, `title`, `key_value`, `addressee`, `subject`, `salutation`,
    `body`, `table`, `amount_words`, `closing`, `signature`, `stamp`, `cc`, `footer`) and box;
  - `tables[]`: `bbox`, `rows`, `cols`, `style`, `rtl`, `header_rows`, and `cells[]` with `row`,
    `col`, `rowspan`, `colspan`, `header`, `bbox`, `text`, `text_bbox`.
  - For synthetic tables, `col` is the LOGICAL column index, so column 0 is the rightmost in RTL.
    Real-PDF tables carry `col_order: "visual_ltr"`.
- `labels/lines-<split>.jsonl` has one record per line crop: `image`, `text`, `text_visual`,
  `lang`, `doc_type`, `doc_id`, `page_id`, `font`, `dpi`, `degrade`, `licence`, `tashkeel`,
  `crop_box`.
- `labels/rec-<split>.txt` and `labels/rec-<split>.visual.txt` are PaddleOCR rec lists
  (`relpath<TAB>label`) in logical and display order. Choose the one that matches the model's
  dictionary and post-processing (PP-OCR Arabic models decode left-to-right pixel order).

## Held-out gate

- **By document.** The split is decided per document: a synthetic seed, a real PDF, or a corpus
  article. Synthetic gate pages use only the gate font families and gate corpus articles.
- **By font for real PDFs.** Every font family a document embeds is collected (pypdf, all pages).
  Documents that share any family form one connected component, and only whole components go to
  the gate.
- **Expect a small real gate.** Most real PDFs share Arial or Times, so the real-PDF gate is
  small or even empty. The synthetic gate (unseen fonts and texts) carries the gate score. Report
  Arabic metrics separately using `lang`.

## Rolling batches (disk cap: `/home/user/ic-data` stays under 1 GB)

```sh
nohup python -I bench/data/rolling.py --data /home/user/ic-data \
   --sources bench/data/sources/real-pdfs.json --start 2 --synthetic 150 --real-docs 45 \
   > /home/user/ic-data/rolling.log 2>&1 &
touch /home/user/ic-data/STOP        # stop after the current batch
```

1. `batch-NNN/READY` appears when a batch is complete.
2. The trainer writes `batch-NNN/CONSUMED` once it has used or copied the batch.
3. `rolling.py` then deletes the train images and crops of that batch. It keeps the manifest,
   the labels and the gate images, which form the held-out eval sample.
4. At most two batches are READY and unconsumed at a time.
5. Each batch takes the next chunk of real PDFs, interleaved Arabic and English. The PDFs are
   re-fetched and sha256-checked, then deleted after extraction. Each batch also gets a new
   synthetic seed range.
