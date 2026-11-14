# INDIC_CRNN_V4: heavy faces, stronger dilation, bold separator pairs; decided on a NEW sealed set
(pre-registered 2026-11-14, before any V4 training data was generated and before any V4 training)

Manager decision D-062 (brain, 2026-11-14): V3 is not eligible and v1 stays. V3 on indic_devf: exact 76.5% (v1 20.9%),
separators swapped 67/4,010 = 1.67%, years lost one digit (corrected rule) 35/1,453 = 2.41%. Most of the rest is in
Lemonada-700 (57 of the 67 swaps, 16 of the 35 years, exact 44%).

## Overfitting guard: a new sealed decision set
indic_devf has now been looked at three times (V2, V2 diagnosis, V3). **V4's eligibility is decided on a NEW sealed
set, `indic_devf_v4`; indic_devf (75ca6d19) is reported only.**
- Fonts (`indic_v4_fonts.json`, split `devf_v4`): 4 families that have never been in any train, selection or devf
  split, nor in fonts.json: **Alyamama** 400/700/900 (serif), **Firjar** 400/700/800 (sans), **GoogleSans** 400/700
  (sans; `٬` mid-height 0.30-0.75, `٫` low, IoU 0.0: clearly different), **Parastoo** 400/700 (Persian-style serif;
  IoU 0.12-0.23). Heavy weights: Alyamama-900, Firjar-800 (and the 700s). All OFL-1.1 from google/fonts at commit
  29b4ec6df2522a8aee279414b78a07910b065874 (raw variable files, instances via fontTools; OFL.txt and every sha256 in
  the manifest).
- Generated before this file, not scored by anything: `indic_crnn.py data DIR indic_devf_v4 4000` (seeds
  27,000,000+, V2's text mix and renderer, no style augmentation, separator crops only in fonts with both separators
  and IoU < 0.8: all 4 qualify). **Manifest sha256 (set_manifest.py):
  b868bd839a2219e87aebb933c9163f36ad9be6dac74b4e4cdf9c10053dbbab84**. Crops per font 360-435.

## Selection set (rebuilt): `indic_sel4`
Fonts (`sel`): Fustat 300/400/700/**800** (heavy added), Jomhuria (heavy display), Blaka, BlakaHollow, BlakaInk (dates
and other only), CascadiaMono 400/700 (new, never used), AlanSans 400/700/900 (new; its separators overlap at IoU
>= 0.8, so dates and other only). BadeenDisplay and Vibes are removed (near-unreadable display faces: V3 exact 0% and
7.5%). 4,000 crops, seeds 26,000,000+, V2's text mix, rendered like indic_devf_v4 (no style augmentation). No sel
family is in train or devf_v4.

## Recipe (from V3; `indic_crnn.py`, split `train4`; V2 and V3 paths byte-identical)
1. **Fonts:** V3's train3 pool (46 files) + 16 heavy files: BalooBhaijaan2-800, Beiruti-800/900, Cairo-800/1000,
   CairoSlantR-1000 (right-leaning `١`), Changa-800, Kufam-800/900, Mada-800/900, NotoSansArabic-800/900,
   Vazirmatn-800/900 (heavier weights of families already in train) and **Oi** (new, ultra-heavy display). Lemonada is
   not used anywhere except the reported indic_devf.
2. **Heavy share:** half of all crops are drawn from heavy faces (weight >= 700 or Oi, Lalezar, Rakkas, Katibeh,
   Jomhuria), including half of the separator crops (bold separators).
3. **Style augmentation (train4 only):** V3's, with shear on heavy faces at p 0.6 (others 0.4, |s| <= 0.35 both ways),
   erode/dilate at p 0.4 with 2/3 thickening, and a 5x5 thickening for crops >= 30 px high (p 0.3 of those); rotation
   +-2 deg and vertical scale 0.9-1.1 at p 0.3; reverted if more than half the ink is lost.
4. **Hard pairs:** 15% of crops (V3: 10%) are `N٬NNN` vs `N٫NNN` with the same digits; the rest is V3's mix (grouped 20%).
   Separator crops never use fonts whose separators overlap at IoU >= 0.8.
5. **Data:** `train4` 200,000 crops, seeds 25,000,000+.
6. **Init from v3** (`indic_crnn_v3.onnx`, sha256 519488e9...). Why: V4's data is a superset of V3's fonts and recipe;
   v3 already reaches 76.5% on unseen devf fonts from v1's 20.9%, so fine-tuning spends the epochs on the new heavy
   material instead of relearning it. v3 never saw any devf_v4 or sel4-new font (CascadiaMono, AlanSans, Fustat-800);
   its V3 selection fonts Fustat 300-700, Jomhuria and Blaka* were never trained on.
7. **Training:** `indic_crnn.py train DATA OUT.onnx --init indic_crnn_v3.onnx --train-split train4 --sel indic_sel4
   --epochs 16 --bs 128 --lr 5e-4 --seed 1` (lower peak LR for a fine-tune; 16 epochs because V3's selection was still
   creeping up at epoch 12). The epoch with the best indic_sel4 exact is exported. Local RTX 2070, < 7 GB VRAM; stop
   and report if more than about 3 GPU h would be needed.

## Criteria (dev only; V2/V3 thresholds, decided on indic_devf_v4)
On the sealed `indic_devf_v4` (manifest b868bd83...), V4 is eligible if ALL hold vs v1:
1. `٬` read as `٫` (or the reverse) <= 0.5% of separators (CP95 upper bound reported);
2. 4-digit years with a lost digit <= 0.5% of dates, corrected rule `year_digit_lost_v3` (old rule reported beside it);
3. exact crop accuracy not lower than v1's on every family of the mix (Western test vectors in
   `engines/indic-digits/tests` still pass: not in this branch, to be run by the app team).
Reported only: the same numbers for v1, v3 and v4 on indic_devf (75ca6d19), per font, and indic_sel4 per epoch.
Capture-page crops: not performed (needs an app crop dump; INDIC_CRNN_V3.md).

## Disclosure
Before this file: a code check re-rendered 100 indic_devf and 100 train3 crops byte-identically and rendered 300
train4 + 100 indic_sel4 crops into a scratch folder (discarded; nothing trained or scored). indic_devf_v4 was generated
and its manifest recorded; no model has read it.
