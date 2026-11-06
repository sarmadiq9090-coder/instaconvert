//! Arabic-Indic digit readers (dev/ml.md (e), E4):
//! - `IndicA` = `indic-crnn`: a tiny CRNN-CTC (ONNX, 1.45 MB, `train/crnn.py`);
//! - `IndicB` = `indic-knn`: connected components + kNN on glyph templates rendered at
//!   first use from fonts on this machine (`INSTACONVERT_TEMPLATE_FONTS` overrides).
//!
//! A value is accepted only when both agree and the strict format holds: the
//! `agreement` check flags any disagreement and `numbers` flags bad formats, so nothing
//! here decides acceptance. Output keeps the printed script (٠-٩, ٬, ٫).

mod glyphs;
pub mod harvest;
pub mod render;

use std::sync::OnceLock;

use linkme::distributed_slice;
use model::{ENGINES, Engine, Hints, PageInput, Placement, Read, ReadSink, Slot};
use ocr_common::{Crop, Pool, crop, ctc_decode};
use ort::value::TensorRef;

pub use glyphs::{Templates, components, read_knn};
pub use render::{default_fonts, template_fonts};

/// Labels, in Western form: ',' is ٬ and '.' is ٫ when printed in Arabic-Indic.
pub const VOC: &[char] = &['0', '1', '2', '3', '4', '5', '6', '7', '8', '9', ',', '.', '/', '-'];
pub const CRNN_H: u32 = 32;
pub const CRNN_W: u32 = 320;
pub const K_ALTS: usize = 4;

/// Western label → printed Arabic-Indic character.
pub fn to_indic(c: char) -> char {
    match c {
        '0'..='9' => char::from_u32(0x0660 + (c as u32 - '0' as u32)).unwrap_or(c),
        ',' => '\u{066C}',
        '.' => '\u{066B}',
        c => c,
    }
}

pub fn indic_string(s: &str) -> String {
    s.chars().map(to_indic).collect()
}

static CRNN: Pool = Pool::new("indic-crnn");
pub const CRNN_TAG: &str = "indic-crnn@v1";
pub const KNN_TAG: &str = "indic-knn@v1";

/// CRNN read of one crop: ink = 1 − gray/255, height 32, width ≤ 320, zero (white) tensor pad.
pub fn read_crnn(c: &Crop) -> Result<Read, String> {
    let nw = ((c.w as f32 * CRNN_H as f32 / c.h as f32).round() as u32).clamp(8, CRNN_W);
    let px = ocr_common::resize(c, nw, CRNN_H);
    let (hh, ww) = (CRNN_H as usize, CRNN_W as usize);
    let mut x = vec![0f32; hh * ww];
    for yy in 0..hh {
        for xx in 0..nw as usize {
            x[yy * ww + xx] = 1.0 - px[yy * nw as usize + xx] / 255.0;
        }
    }
    let (t, cls, logits) = CRNN.with(|s| {
        let input = TensorRef::from_array_view(([1usize, 1, hh, ww], &x[..])).map_err(|e| e.to_string())?;
        let out = s.run(ort::inputs![input]).map_err(|e| e.to_string())?;
        let (shape, data) = out[0].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        Ok((shape[1] as usize, shape[2] as usize, data.to_vec()))
    })?;
    if cls != VOC.len() + 1 {
        return Err(format!("indic-crnn: {cls} classes, expected {}", VOC.len() + 1));
    }
    let vocab = |i: usize| VOC.get(i).copied();
    let d = ctc_decode(&logits, t, cls, VOC.len(), &vocab, &|_| true, true);
    Ok(Read { reader: CRNN_TAG.into(), raw: indic_string(&d.text()), p_min: d.p_min, alts: d.alts(K_ALTS).iter().map(|s| indic_string(s)).collect() })
}

fn empty(tag: &str) -> Read {
    Read { reader: tag.into(), raw: String::new(), p_min: 0.0, alts: vec![] }
}

/// Glyph templates, rendered once per process from the template fonts.
pub fn templates() -> Option<&'static Templates> {
    static T: OnceLock<Option<Templates>> = OnceLock::new();
    T.get_or_init(|| {
        let fonts = template_fonts();
        if fonts.is_empty() {
            return None;
        }
        Some(Templates::build(&fonts, 2500, 7))
    })
    .as_ref()
}

struct CrnnEngine;
struct KnnEngine;

fn read_all(page: &PageInput<'_>, out: &mut dyn ReadSink, f: &(dyn Fn(&Crop) -> Result<Read, String> + Sync), tag: &str) -> Result<(), String> {
    use rayon::prelude::*;
    let img = page.image.ok_or("indic readers need page pixels")?;
    let reads: Vec<(usize, Read)> = page.cells.par_iter().map(|j| (j.idx, crop(&img, j.bbox).and_then(|c| f(&c).ok()).unwrap_or_else(|| empty(tag)))).collect();
    for (i, r) in reads {
        out.push(i, r);
    }
    Ok(())
}

impl Engine for CrnnEngine {
    fn id(&self) -> &'static str {
        "indic-crnn"
    }
    fn placement(&self) -> Placement {
        Placement::Worker
    }
    fn slot(&self) -> Slot {
        Slot::IndicA
    }
    fn available(&self) -> bool {
        CRNN.available()
    }
    fn installed(&self) -> bool {
        CRNN.installed()
    }
    fn read(&self, page: &PageInput<'_>, _h: &Hints, out: &mut dyn ReadSink) -> Result<(), String> {
        read_all(page, out, &read_crnn, CRNN_TAG)
    }
}

impl Engine for KnnEngine {
    fn id(&self) -> &'static str {
        "indic-knn"
    }
    fn placement(&self) -> Placement {
        Placement::Worker
    }
    fn slot(&self) -> Slot {
        Slot::IndicB
    }
    fn available(&self) -> bool {
        !template_fonts().is_empty()
    }
    fn read(&self, page: &PageInput<'_>, _h: &Hints, out: &mut dyn ReadSink) -> Result<(), String> {
        let t = templates().ok_or("no template fonts")?;
        read_all(page, out, &|c| Ok(read_knn(t, c)), KNN_TAG)
    }
}

#[distributed_slice(ENGINES)]
static INDIC_A: &dyn Engine = &CrnnEngine;

#[distributed_slice(ENGINES)]
static INDIC_B: &dyn Engine = &KnnEngine;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_mapping() {
        assert_eq!(indic_string("1,234.50"), "١٬٢٣٤٫٥٠");
        assert_eq!(indic_string("05/11/2024"), "٠٥/١١/٢٠٢٤");
    }
}
