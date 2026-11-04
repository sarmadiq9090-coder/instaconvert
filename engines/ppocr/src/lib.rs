//! PP-OCR recognisers on ONNX Runtime (CPU), cell by cell. No detector: the pipeline's
//! ruling-line grid gives the cells and `layout::tight_ink` already applied the crop rules
//! (inset from the lines, border-touching components dropped, tight to the ink plus 3 px
//! of original pixels, never white padding). Here: resize to height 48, normalise, run,
//! greedy CTC with a character mask, `p_min` and k-best alternatives.
//!
//! | Slot | Engine id | Model |
//! |---|---|---|
//! | `NumA` | `ppocr-v6s` | PP-OCRv6 small (multilingual) |
//! | `NumB` | `ppocr-v5ar-num` | PP-OCRv5 Arabic mobile |
//! | `Text` | `ppocr-v5ar` | PP-OCRv5 Arabic mobile, visual → logical order |

use std::sync::OnceLock;

use linkme::distributed_slice;
use model::{ENGINES, Engine, Hints, PageInput, Placement, Read, ReadSink, Slot};
use ocr_common::{Crop, Decoded, Pool, crop, ctc_decode, numeric_char, resize, visual_to_logical};
use ort::value::TensorRef;

/// Model input height.
pub const H: u32 = 48;
/// Narrowest input; widths are rounded up to multiples of this (dev/ml.md (c): buckets).
pub const BUCKET: u32 = 160;
/// Widest input (long details cells are squeezed beyond this).
pub const MAX_W: u32 = 1600;
/// Alternatives kept per number read.
pub const K_ALTS: usize = 4;

/// One recogniser model with its character dictionary (from the ONNX metadata).
pub struct Rec {
    pub tag: &'static str,
    pool: Pool,
    dict: OnceLock<Result<Vec<Option<char>>, String>>,
}

impl Rec {
    pub const fn new(model: &'static str, tag: &'static str) -> Self {
        Self { tag, pool: Pool::new(model), dict: OnceLock::new() }
    }

    pub fn available(&self) -> bool {
        self.pool.available() && self.dict().is_ok()
    }

    /// Classes: 0 = blank, 1..=n = dictionary lines, n+1 = space.
    fn dict(&self) -> Result<&Vec<Option<char>>, String> {
        self.dict
            .get_or_init(|| {
                let s = self.pool.meta("character")?.ok_or("model has no `character` metadata")?;
                let mut v: Vec<Option<char>> = vec![None];
                for line in s.split('\n') {
                    let line = line.strip_suffix('\r').unwrap_or(line);
                    let mut it = line.chars();
                    // Multi-character entries cannot be represented as one char: never emitted.
                    v.push(match (it.next(), it.next()) {
                        (Some(c), None) => Some(c),
                        _ => None,
                    });
                }
                if v.last() == Some(&None) && s.ends_with('\n') {
                    v.pop();
                }
                v.push(Some(' '));
                Ok(v)
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Recognise one crop. `allowed` masks the decision (see `ocr_common::ctc_decode`).
    pub fn recognise(&self, c: &Crop, allowed: &dyn Fn(char) -> bool) -> Result<Decoded, String> {
        let dict = self.dict()?;
        let nw = ((c.w as f32 * H as f32 / c.h as f32).ceil() as u32).clamp(8, MAX_W);
        let w = nw.div_ceil(BUCKET) * BUCKET;
        let px = resize(c, nw, H);
        // (x/255 − 0.5)/0.5 on 3 identical channels; the bucket remainder is 0 (the model's own pad).
        let (hh, ww) = (H as usize, w as usize);
        let mut x = vec![0f32; 3 * hh * ww];
        for yy in 0..hh {
            for xx in 0..nw as usize {
                let v = px[yy * nw as usize + xx] / 127.5 - 1.0;
                for ch in 0..3 {
                    x[(ch * hh + yy) * ww + xx] = v;
                }
            }
        }
        let (t, cls, probs) = self.pool.with(|s| {
            let input = TensorRef::from_array_view(([1usize, 3, hh, ww], &x[..])).map_err(|e| e.to_string())?;
            let out = s.run(ort::inputs![input]).map_err(|e| e.to_string())?;
            let (shape, data) = out[0].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
            if shape.len() != 3 {
                return Err(format!("unexpected output shape {shape:?}"));
            }
            Ok((shape[1] as usize, shape[2] as usize, data.to_vec()))
        })?;
        if cls != dict.len() {
            return Err(format!("{}: {} classes but dictionary has {}", self.tag, cls, dict.len()));
        }
        // PP-OCR exports end in softmax; normalise only if they do not.
        let needs_softmax = probs.iter().take(cls).any(|v| *v < 0.0) || (probs.iter().take(cls).sum::<f32>() - 1.0).abs() > 0.01;
        let vocab = |i: usize| dict.get(i).copied().flatten();
        Ok(ctc_decode(&probs, t, cls, 0, &vocab, allowed, needs_softmax))
    }
}

pub static V6_SMALL: Rec = Rec::new("ppocr-v6-small-rec", "ppocr-v6s@rapidocr-3.10.0");
pub static V5_AR: Rec = Rec::new("ppocr-v5-ar-rec", "ppocr-v5ar@rapidocr-3.10.0");

/// What a slot does with a recogniser's output.
#[derive(Clone, Copy)]
enum Use {
    Number,
    Text,
}

struct PpEngine {
    id: &'static str,
    slot: Slot,
    rec: &'static Rec,
    usage: Use,
}

/// Read one crop for a slot (also used by the bench to compare settings).
fn read_one(rec: &Rec, usage: Use, c: Option<Crop>) -> Read {
    let Some(c) = c else {
        return Read { reader: rec.tag.into(), raw: String::new(), p_min: 0.0, alts: vec![] };
    };
    let r = match usage {
        Use::Number => rec.recognise(&c, &numeric_char),
        Use::Text => rec.recognise(&c, &|_| true),
    };
    match r {
        Ok(d) => {
            let (raw, alts) = match usage {
                Use::Number => (d.text().trim().to_string(), d.alts(K_ALTS).into_iter().map(|s| s.trim().to_string()).collect()),
                Use::Text => (visual_to_logical(&d.text()), vec![]),
            };
            Read { reader: rec.tag.into(), raw, p_min: d.p_min, alts }
        }
        Err(_) => Read { reader: rec.tag.into(), raw: String::new(), p_min: 0.0, alts: vec![] },
    }
}

impl Engine for PpEngine {
    fn id(&self) -> &'static str {
        self.id
    }
    fn placement(&self) -> Placement {
        Placement::Worker
    }
    fn slot(&self) -> Slot {
        self.slot
    }
    fn available(&self) -> bool {
        self.rec.available()
    }
    fn read(&self, page: &PageInput<'_>, _hints: &Hints, out: &mut dyn ReadSink) -> Result<(), String> {
        use rayon::prelude::*;
        let img = page.image.ok_or("ppocr needs page pixels")?;
        self.rec.dict()?;
        let reads: Vec<(usize, Read)> = page.cells.par_iter().map(|j| (j.idx, read_one(self.rec, self.usage, crop(&img, j.bbox)))).collect();
        for (i, r) in reads {
            out.push(i, r);
        }
        Ok(())
    }
}

#[distributed_slice(ENGINES)]
static NUM_A: &dyn Engine = &PpEngine { id: "ppocr-v6s", slot: Slot::NumA, rec: &V6_SMALL, usage: Use::Number };

#[distributed_slice(ENGINES)]
static NUM_B: &dyn Engine = &PpEngine { id: "ppocr-v5ar-num", slot: Slot::NumB, rec: &V5_AR, usage: Use::Number };

#[distributed_slice(ENGINES)]
static TEXT: &dyn Engine = &PpEngine { id: "ppocr-v5ar", slot: Slot::Text, rec: &V5_AR, usage: Use::Text };

/// Read a crop as a number with reader A or B (bench and tests).
pub fn read_number(b: bool, c: Option<Crop>) -> Read {
    read_one(if b { &V5_AR } else { &V6_SMALL }, Use::Number, c)
}

/// Read a crop as text (bench and tests).
pub fn read_text(c: Option<Crop>) -> Read {
    read_one(&V5_AR, Use::Text, c)
}
