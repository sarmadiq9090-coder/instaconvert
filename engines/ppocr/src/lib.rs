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
use ocr_common::{Crop, Decoded, Pool, crop, ctc_decode, numeric_char, resize, sub_crop, visual_to_logical, word_spans};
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
    /// Digits and separators only (amounts, serials).
    Number,
    /// Digits, separators and Latin letters (dates such as "02 Sep 2024").
    Date,
    Text,
}

fn date_char(c: char) -> bool {
    numeric_char(c) || c.is_ascii_alphabetic()
}

fn has_arabic_letter(s: &str) -> bool {
    s.chars().any(|c| ('\u{0621}'..='\u{064A}').contains(&c) || ('\u{0671}'..='\u{06D3}').contains(&c))
}

/// Arabic letters or Arabic-Indic digits and separators: text v5-ar keeps (v6 has neither).
fn has_arabic_script(s: &str) -> bool {
    has_arabic_letter(s) || s.chars().any(|c| ('\u{0660}'..='\u{066C}').contains(&c) || ('\u{06F0}'..='\u{06F9}').contains(&c))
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
        Use::Date => rec.recognise(&c, &date_char),
        Use::Text => rec.recognise(&c, &|_| true),
    };
    match r {
        Ok(d) => {
            let (raw, alts) = match usage {
                Use::Number | Use::Date => (d.text().trim().to_string(), d.alts(K_ALTS).into_iter().map(|s| s.trim().to_string()).collect()),
                Use::Text => (visual_to_logical(&d.text()), vec![]),
            };
            let read = Read { reader: rec.tag.into(), raw, p_min: d.p_min, alts };
            if matches!(usage, Use::Text)
                && rec.tag == V5_AR.tag
                && has_arabic_letter(&read.raw)
                && read.raw.chars().any(|c| c.is_ascii_alphabetic())
                && let Some(m) = read_mixed(&c)
            {
                return m;
            }
            // Latin-only text reads better with the multilingual v6 model (v5-ar is weak on
            // Latin). Mixed Arabic + Latin stays with v5-ar, which has both scripts.
            if matches!(usage, Use::Text) && !has_arabic_script(&read.raw) && rec.tag == V5_AR.tag && V6_SMALL.available() {
                let latin = read_one(&V6_SMALL, Use::Text, Some(c));
                if !latin.raw.is_empty() {
                    return latin;
                }
            }
            read
        }
        Err(_) => Read { reader: rec.tag.into(), raw: String::new(), p_min: 0.0, alts: vec![] },
    }
}

/// Mixed Arabic + Latin text: word by word, Arabic words with v5-ar and the others with
/// v6 (better Latin), then visual → logical order over the whole line. `p_min` is the
/// lowest word's.
fn read_mixed(c: &Crop) -> Option<Read> {
    if !V6_SMALL.available() {
        return None;
    }
    let spans = word_spans(c);
    if spans.len() < 2 {
        return None;
    }
    let mut words: Vec<String> = Vec::new();
    let mut p_min = 1.0f32;
    for (x0, x1) in spans {
        let w = sub_crop(c, x0, x1);
        let a = V5_AR.recognise(&w, &|_| true).ok()?;
        let (t, p) = if has_arabic_letter(&a.text()) {
            (a.text(), a.p_min)
        } else {
            let l = V6_SMALL.recognise(&w, &|_| true).ok()?;
            (l.text(), l.p_min)
        };
        let t = t.trim().to_string();
        if !t.is_empty() {
            words.push(t);
        }
        p_min = p_min.min(p);
    }
    Some(Read { reader: format!("{}+{}", V5_AR.tag, V6_SMALL.tag), raw: visual_to_logical(&words.join(" ")), p_min, alts: vec![] })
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
        // Details batches only: another role asks for the full way on every cell (the digit
        // shape probe must see Arabic-Indic digits, which the v6 model does not know).
        let details = page.cells.iter().all(|j| j.role == model::Role::Details);
        if matches!(self.usage, Use::Text) && self.rec.tag == V5_AR.tag && V6_SMALL.available() && page.cells.len() > LATIN_PROBE && details {
            let reads = read_text_batch(&img, page.cells);
            for (i, r) in reads {
                out.push(i, r);
            }
            return Ok(());
        }
        let reads: Vec<(usize, Read)> = page
            .cells
            .par_iter()
            .map(|j| {
                let usage = match (self.usage, j.role) {
                    (Use::Number, model::Role::Date) => Use::Date,
                    (u, _) => u,
                };
                (j.idx, read_one(self.rec, usage, crop(&img, j.bbox)))
            })
            .collect();
        for (i, r) in reads {
            out.push(i, r);
        }
        Ok(())
    }
}

/// Cells read the full way before a batch may switch to Latin-first.
const LATIN_PROBE: usize = 3;
/// A Latin-first read below this confidence takes the full path instead. As high as the point
/// where text is flagged (`pipeline::TAU_TEXT`): v6 knows no Arabic, so on an Arabic cell in a
/// Latin batch it must not get to answer with a reading that would only be flagged.
const LATIN_MIN_P: f32 = 0.9;

/// A batch of text cells (one column, or the header row). The first cells take the full
/// path (v5-ar, then v6 when no Arabic script is seen). When they all turn out Latin, the
/// rest are read with v6 first: an empty or unconfident v6 read, or one in a batch that
/// is not Latin after all, still takes the full path. Saves one model run per English cell.
fn read_text_batch(img: &model::Gray<'_>, cells: &[model::CellJob]) -> Vec<(usize, Read)> {
    use rayon::prelude::*;
    let full = |j: &model::CellJob| (j.idx, read_one(&V5_AR, Use::Text, crop(img, j.bbox)));
    let head: Vec<(usize, Read)> = cells[..LATIN_PROBE].par_iter().map(full).collect();
    let latin = head.iter().all(|(_, r)| r.reader == V6_SMALL.tag && !r.raw.is_empty());
    let rest: Vec<(usize, Read)> = cells[LATIN_PROBE..]
        .par_iter()
        .map(|j| {
            if !latin {
                return full(j);
            }
            let c = crop(img, j.bbox);
            match c.as_ref().map(|c| V6_SMALL.recognise(c, &|_| true)) {
                Some(Ok(d)) if !d.text().trim().is_empty() && d.p_min >= LATIN_MIN_P => {
                    (j.idx, Read { reader: V6_SMALL.tag.into(), raw: visual_to_logical(&d.text()), p_min: d.p_min, alts: vec![] })
                }
                _ => full(j),
            }
        })
        .collect();
    head.into_iter().chain(rest).collect()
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
