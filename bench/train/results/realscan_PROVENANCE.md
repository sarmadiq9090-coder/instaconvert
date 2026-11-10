# realscan dev set (evaluation only), built 2026-11-10 by bench/train/realscan_dev.py
- CORD v2 test split, naver-clova-ix/cord-v2 @ 7f0115a4b758a71d6473b8d085751692da2fef98, CC BY 4.0.
  Attribution: "CORD, Clova AI (NAVER), CC BY 4.0, https://huggingface.co/datasets/naver-clova-ix/cord-v2; Park et al. 2019".
  parquet sha256 51c65f1788faff392abe2a0b55b023eb23e9be551c509138eaa3a832514224e7. 791 lines, human truth (row_id groups).
- NOD (Noisy OCR Dataset) v1.0.0, Zenodo 10.5281/zenodo.5068735, CC BY 4.0: yarmouk_01_col.tar.lzma (sha256
  de8d81ab6b856fe5fbf4ab3a360693e530626d537c72c8f44b7fc7a6b800613d), ground_truth.tar.lzma (sha256
  6f6c24d47d711a930d121ca3bee43e7f671556a0ca456828a1a737bb793d361f). Attribution: "Hegghammer, Thomas. 2021. Noisy OCR
  Dataset (NOD). Zenodo. https://doi.org/10.5281/zenodo.5068735"; Abu Doush et al. 2018 (Yarmouk Arabic OCR).
  The page text is Arabic Wikipedia (CC BY-SA): evaluation only, never training.
  1,184 lines from 100 pages, AUTO-ALIGNED, NOT HUMAN-VERIFIED (coverage 45.3% of 2,614 detected line boxes):
  detector RapidOCR 3.10.0 (PP-OCRv6 det small, Apache-2.0); aligner Tesseract 5.3.4 + tessdata_best 4.1.0 ara/eng
  (Apache-2.0; ara sha256 ab9d157d…5896, eng 8280aed0…66ba); label = verbatim span of the page truth.
