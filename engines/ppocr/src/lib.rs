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
//! | `Text` | `ppocr-v5ar` | PP-OCRv5 Arabic mobile, visual → logical order; digit and Latin spans of an Arabic line read alone, with v6 |

use std::sync::OnceLock;

use linkme::distributed_slice;
use model::{CellJob, Digits, ENGINES, Engine, Gray, Hints, PageInput, Placement, Read, ReadSink, Role, Slot};
use ocr_common::{
    Crop, DChar, Decoded, Pool, bidi, crop, ctc_decode, digit_shaped, fine_spans, ink_count, ink_height, number_tokens, numeric_char, read_together, resize,
    small_marks, sub_crop, tight_rows, word_spans,
};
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
        self.recognise_located(c, allowed).map(|(d, _)| d)
    }

    /// Also returns the crop pixels per model frame: a character at frame `f` lies at about
    /// x = (f + 0.5) × that.
    fn recognise_located(&self, c: &Crop, allowed: &dyn Fn(char) -> bool) -> Result<(Decoded, f32), String> {
        let f = self.frames(c)?;
        Ok((self.decode(&f, allowed)?, f.px_per_frame))
    }

    /// One model run on a crop: its class scores per frame.
    fn frames(&self, c: &Crop) -> Result<Frames, String> {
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
        let px_per_frame = w as f32 / t.max(1) as f32 * c.w as f32 / nw as f32;
        Ok(Frames { probs, t, cls, needs_softmax, px_per_frame })
    }

    /// Greedy CTC on a run's scores, `allowed` masking the decision.
    fn decode(&self, f: &Frames, allowed: &dyn Fn(char) -> bool) -> Result<Decoded, String> {
        let dict = self.dict()?;
        let vocab = |i: usize| dict.get(i).copied().flatten();
        Ok(ctc_decode(&f.probs, f.t, f.cls, 0, &vocab, allowed, f.needs_softmax))
    }
}

/// A model's scores on one crop (`t` frames × `cls` classes).
struct Frames {
    probs: Vec<f32>,
    t: usize,
    cls: usize,
    needs_softmax: bool,
    px_per_frame: f32,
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
    if matches!(usage, Use::Text) && rec.tag == V5_AR.tag {
        return read_v5_text(&c);
    }
    let Ok(f) = rec.frames(&c) else {
        return Read { reader: rec.tag.into(), raw: String::new(), p_min: 0.0, alts: vec![] };
    };
    let decode = |allowed: &dyn Fn(char) -> bool| rec.decode(&f, allowed);
    let r = match usage {
        Use::Number => decode(&numeric_char).and_then(|strict| Ok(number_read(rec.tag, &strict, &decode(&number_or_letter)?))),
        Use::Date => decode(&date_char).map(|d| Read {
            reader: rec.tag.into(),
            raw: d.text().trim().to_string(),
            p_min: d.p_min,
            alts: d.alts(K_ALTS).into_iter().map(|s| s.trim().to_string()).collect(),
        }),
        Use::Text => decode(&|_| true).map(|d| text_read(rec.tag, &d)),
    };
    r.unwrap_or_else(|_| Read { reader: rec.tag.into(), raw: String::new(), p_min: 0.0, alts: vec![] })
}

/// A line or cell as the recogniser emitted it (left to right) → its text read.
fn text_read(reader: &str, d: &Decoded) -> Read {
    ordered_read(reader.into(), &d.text(), d.p_min, vec![])
}

/// A line as read (visual order) → a read in logical order. A line the drawing does not settle
/// (more than one typed text draws it, or none does) is in doubt, below `pipeline::TAU_TEXT`,
/// with the other typed texts as alternatives: which one was typed is not guessed.
fn ordered_read(reader: String, visual: &str, p_min: f32, mut alts: Vec<String>) -> Read {
    let o = bidi::ocr_logical(visual);
    let p_min = if o.settled { p_min } else { p_min.min(WORD_UNSETTLED) };
    for other in o.others {
        if other != o.text && !alts.contains(&other) {
            alts.push(other);
        }
    }
    Read { reader, raw: o.text, p_min, alts }
}

/// Sign markers printed beside an amount: Dr/Cr (Dr = negative, `numparse`) and مدين/دائن.
const MARKERS: [&str; 8] = ["Dr", "DR", "dr", "Cr", "CR", "cr", "مدين", "دائن"];

/// Currency words printed beside an amount: they do not change it, and a number read leaves them out.
const CURRENCIES: [&str; 18] =
    ["IQD", "USD", "EUR", "GBP", "SAR", "AED", "KWD", "BHD", "OMR", "QAR", "JOD", "EGP", "TRY", "د.ع", "دينار", "ر.س", "درهم", "ريال"];

/// A number read's mask with any letter.
fn number_or_letter(c: char) -> bool {
    numeric_char(c) || c.is_alphabetic()
}

/// `s` without currency words at its ends.
fn strip_currencies(s: &str) -> &str {
    let mut s = s.trim();
    loop {
        let before = s;
        for c in CURRENCIES {
            s = s.strip_prefix(c).unwrap_or(s).trim();
            s = s.strip_suffix(c).unwrap_or(s).trim();
        }
        if s == before {
            return s;
        }
    }
}

/// A number read: digits and separators (`strict`), unless the read that may also emit letters
/// (`lettered`) has one whole sign marker at one end of the number (currency words apart): the
/// marker decides the sign, so it is kept, and that read is the number, in logical order.
/// Currency words alone leave the strict read as it is. Other letters are not kept, but the strict
/// read is in doubt by as much as they were likely: a mask must not hide what is printed.
fn number_read(reader: &str, strict: &Decoded, lettered: &Decoded) -> Read {
    let trimmed = |v: Vec<String>| v.into_iter().map(|s| s.trim().to_string()).collect::<Vec<_>>();
    let read = Read { reader: reader.into(), raw: strict.text().trim().to_string(), p_min: strict.p_min, alts: trimmed(strict.alts(K_ALTS)) };
    if !lettered.chars.iter().any(|d| d.ch.is_alphabetic()) {
        return read;
    }
    let o = bidi::ocr_logical(&lettered.text());
    let bare = |s: &str| !s.chars().any(char::is_alphabetic) && s.chars().any(ocr_common::is_digit);
    let number = strip_currencies(&o.text);
    let marker =
        MARKERS.iter().any(|m| number.strip_suffix(m).is_some_and(|r| bare(r.trim_end())) || number.strip_prefix(m).is_some_and(|r| bare(r.trim_start())));
    if marker {
        let mut alts: Vec<String> = Vec::new();
        for a in lettered.alts(K_ALTS) {
            let a = bidi::ocr_logical(&a).text;
            if a != o.text && !alts.contains(&a) {
                alts.push(a);
            }
        }
        // A typed text the drawing does not settle is a doubt about the number (`ordered_read`).
        return ordered_read(reader.into(), &lettered.text(), lettered.p_min, alts);
    }
    if bare(number) {
        return read;
    }
    let likely = lettered.chars.iter().filter(|d| d.ch.is_alphabetic()).map(|d| d.p).fold(0.0f32, f32::max);
    Read { p_min: read.p_min.min(1.0 - likely), ..read }
}

/// The Text reader on one line or cell: v5-ar reads it whole; what it has not really read in an
/// Arabic line is read again span by span (`splice_spans`); Latin-only text goes to v6, which
/// reads Latin better.
fn read_v5_text(c: &Crop) -> Read {
    let Ok((d, px_per_frame)) = V5_AR.recognise_located(c, &|_| true) else {
        return Read { reader: V5_AR.tag.into(), raw: String::new(), p_min: 0.0, alts: vec![] };
    };
    let read = text_read(V5_AR.tag, &d);
    if has_arabic_letter(&read.raw) {
        let unsettled = read.p_min < d.p_min;
        return splice_spans(c, &d, px_per_frame).unwrap_or_else(|| {
            let p = kept_confidence(c, &d, px_per_frame, &[]);
            Read { p_min: if unsettled { p.min(WORD_UNSETTLED) } else { p }, ..read }
        });
    }
    if !has_arabic_script(&read.raw) && V6_SMALL.available() {
        let latin = read_one(&V6_SMALL, Use::Text, Some(c.clone()));
        if !latin.raw.is_empty() {
            return latin_spaces(latin, &read.raw);
        }
    }
    read
}

/// A Latin line as v6 read it, with the spaces v6 dropped and v5-ar kept. v6 reads Latin letters
/// better but drops spaces ("Date:15/07/2020", "KarimSmith"); v5-ar keeps them, and now and then
/// adds one after a hyphen or before a mark ("Al- Jubouri", "No. :"). So, when the two read the
/// same characters and v5-ar alone has a space, that space is put in, except after a hyphen or a
/// slash and before a closing mark, where v6 is kept. A space between the digits of a number is
/// not guessed either way ("74 391.94" or "74391.94"): v6's reading stays, in doubt, with v5-ar's
/// as its alternative. The line's characters are never changed, only its spaces.
fn latin_spaces(latin: Read, v5: &str) -> Read {
    let bare = |s: &str| s.chars().filter(|c| *c != ' ').collect::<String>();
    if v5 == latin.raw || bare(v5) != bare(&latin.raw) {
        return latin;
    }
    // Indices (in the characters without spaces) that a reading puts a space before.
    let gaps = |s: &str| {
        let mut out = std::collections::BTreeSet::new();
        let mut n = 0;
        for ch in s.chars() {
            if ch == ' ' {
                out.insert(n);
            } else {
                n += 1;
            }
        }
        out
    };
    let chars: Vec<char> = bare(&latin.raw).chars().collect();
    let (ours, theirs) = (gaps(&latin.raw), gaps(v5));
    let mut add = std::collections::BTreeSet::new();
    let mut doubt = false;
    for &k in theirs.difference(&ours).filter(|k| **k > 0 && **k < chars.len()) {
        let (a, b) = (chars[k - 1], chars[k]);
        let in_number = b.is_ascii_digit() && (a.is_ascii_digit() || (matches!(a, '.' | ',') && k >= 2 && chars[k - 2].is_ascii_digit()));
        if in_number {
            doubt = true;
        } else if !matches!(a, '-' | '/') && !matches!(b, ':' | ';' | '.' | ',' | ')') {
            add.insert(k);
        }
    }
    if add.is_empty() && !doubt {
        return latin;
    }
    let mut raw = String::new();
    for (i, ch) in chars.iter().enumerate() {
        if i > 0 && (ours.contains(&i) || add.contains(&i)) {
            raw.push(' ');
        }
        raw.push(*ch);
    }
    let mut alts = Vec::new();
    if !add.is_empty() {
        alts.push(latin.raw.clone());
    }
    if doubt {
        alts.push(v5.to_string());
    }
    alts.extend(latin.alts.iter().cloned());
    Read { raw, p_min: if doubt { latin.p_min.min(WORD_UNSETTLED) } else { latin.p_min }, alts, ..latin }
}

/// A digit, or an ASCII letter (v6 reads both; v5-ar is weak on Latin and loses digits in a line).
fn western_alnum(c: char) -> bool {
    c.is_ascii_alphanumeric()
}

/// A word span not yet settled: which columns, and why it is being read again.
struct Span {
    x0: u32,
    x1: u32,
    /// The line's reading of this span is not to be trusted: it emitted nothing like enough
    /// characters for the ink, or something other than Arabic letters. (A span that only has
    /// the shape of a number keeps the line's Arabic if read alone it is Arabic too.)
    doubted: bool,
    /// A piece of a word span, cut where no character was read: only a number may come of it
    /// (a piece of an Arabic word reads as other letters).
    part: bool,
}

/// Lowest confidence of a read for it to replace what the line read says (v6 knows no Arabic: on an
/// Arabic word it answers with nothing, or with a low-confidence string).
const SPAN_MIN_P: f32 = 0.8;

/// A read of this crop by another registered reader (the Arabic-Indic ones live in their own crate).
fn read_by_slot(slot: Slot, w: &Crop) -> Option<Read> {
    let e = model::engine(slot)?;
    let image = Some(Gray { w: w.w, h: w.h, px: &w.px });
    let job = [CellJob { idx: 0, bbox: [0, 0, w.w, w.h], role: Role::Amount }];
    let input = PageInput { page: 0, dpi: 300, image, chars: &[], cells: &job };
    let mut sink: Vec<(usize, Read)> = Vec::new();
    e.read(&input, &Hints { digits: Digits::Indic }, &mut sink).ok()?;
    sink.into_iter().next().map(|(_, r)| r).filter(|r| !r.raw.is_empty())
}

/// What one span says: (visual text, confidence, the other reader's text when they differ).
type SpanRead = (String, f32, Option<String>);

/// Arabic-Indic digits, as v5-ar read them alone: the readers made for them read them too.
/// Those two speak for the number (v5-ar is weak on ٬ and ٫), and any difference stays in doubt.
fn read_indic_span(w: &Crop, at: String, ap: f32) -> SpanRead {
    let a = read_by_slot(Slot::IndicA, w);
    let b = read_by_slot(Slot::IndicB, w);
    let same = |x: &str, y: &str| number_tokens(x) == number_tokens(y);
    match (a, b) {
        (Some(a), Some(b)) if same(&a.raw, &b.raw) => {
            // v5-ar has a say on the digits, not on ٬ and ٫.
            let digits = |s: &str| number_tokens(s).concat().chars().filter(char::is_ascii_digit).collect::<String>();
            if digits(&a.raw) == digits(&at) {
                // Three readers on the same digits: the surest of them speaks for all.
                let p = a.p_min.max(b.p_min).max(ap);
                (a.raw, p, None)
            } else {
                (a.raw, a.p_min.min(b.p_min), Some(at))
            }
        }
        (Some(a), Some(b)) if same(&a.raw, &at) => (a.raw, a.p_min.min(ap), Some(b.raw)),
        (Some(a), Some(b)) if same(&b.raw, &at) => (b.raw, b.p_min.min(ap), Some(a.raw)),
        (Some(a), _) | (_, Some(a)) => (at, ap, Some(a.raw)),
        _ => (at.clone(), ap, Some(at)),
    }
}

/// What one span says, read alone. `None`: leave the line's own reading. Alone, away from the
/// Arabic around it, v5-ar keeps digits it loses in a whole line.
fn read_span(c: &Crop, s: &Span) -> Option<SpanRead> {
    let w = sub_crop(c, s.x0, s.x1);
    let a = V5_AR.recognise(&w, &|_| true).ok()?;
    let at = a.text().trim().to_string();
    if s.part && (has_arabic_letter(&at) || number_tokens(&at).is_empty()) {
        return None;
    }
    // Arabic-Indic digits are v5-ar's and their own readers': v6 has none.
    let indic = at.chars().any(|c| ('\u{0660}'..='\u{0669}').contains(&c) || ('\u{06F0}'..='\u{06F9}').contains(&c));
    if indic && !has_arabic_letter(&at) {
        return Some(read_indic_span(&tight_rows(&w), at, a.p_min));
    }
    if indic {
        // "٤٥٦٧/ق": their reader knows no letters, so its digits may differ for that reason.
        let other = read_by_slot(Slot::IndicA, &tight_rows(&w)).map(|r| r.raw).filter(|o| number_tokens(o) != number_tokens(&at));
        return Some((at, a.p_min, other));
    }
    let l = if V6_SMALL.available() { V6_SMALL.recognise(&w, &|_| true).ok() } else { None };
    let lt = l.as_ref().map(|d| d.text().trim().to_string()).unwrap_or_default();
    let lp = l.as_ref().map_or(0.0, |d| d.p_min);
    let v6_sure = lp >= SPAN_MIN_P && lt.is_ascii() && lt.chars().any(western_alnum);
    if has_arabic_letter(&at) {
        if !number_tokens(&at).is_empty() {
            // "4567/ق": v6 has no Arabic, but must find the same digits.
            let other = (number_tokens(&lt) != number_tokens(&at)).then(|| lt.clone());
            return Some((at, a.p_min, other));
        }
        if v6_sure && !number_tokens(&lt).is_empty() {
            // Letters for one model, digits for the other: not settled, and the line says so.
            return Some((lt, lp.min(a.p_min), Some(at)));
        }
        if v6_sure && lp > a.p_min && lt.chars().filter(|c| western_alnum(*c)).count() >= 2 {
            return Some((lt, lp, None));
        }
        return s.doubted.then_some((at, a.p_min, None));
    }
    if at.is_empty() && !v6_sure {
        return None;
    }
    // Western digits or Latin: v6 reads first, v5-ar is the second reader of the digits.
    if v6_sure {
        let other = (!at.is_empty() && number_tokens(&at) != number_tokens(&lt)).then_some(at);
        Some((lt, lp, other))
    } else {
        // v6 is unsure or silent; v5-ar's digits stand alone and the line says so.
        let other = (!number_tokens(&at).is_empty()).then(|| lt.clone());
        Some((at, a.p_min, other))
    }
}

/// A digit or a separator inside a number.
fn number_char(c: char) -> bool {
    ocr_common::is_digit(c) || matches!(c, ',' | '.' | '/' | '-' | '\u{066B}' | '\u{066C}')
}

/// A number has at least one character per piece of ink (digits and separators stand apart, or
/// touch and make fewer). More pieces than characters: some of it was not read, whatever the
/// readers agree on.
fn count_the_ink(c: &Crop, s: &Span, mut r: SpanRead) -> SpanRead {
    let plain = r.0.chars().all(|ch| !ch.is_alphabetic() && ch != ':');
    if plain && !number_tokens(&r.0).is_empty() && ink_count(c, s.x0, s.x1) > r.0.chars().filter(|ch| *ch != ' ').count() {
        r.2.get_or_insert_with(|| r.0.clone());
    }
    r
}

/// Letters that differ only by their dots.
fn dot_family(c: char) -> Option<u8> {
    Some(match c {
        'ب' | 'ت' | 'ث' | 'ن' | 'ي' => 0,
        'ج' | 'ح' | 'خ' => 1,
        'د' | 'ذ' => 2,
        'ر' | 'ز' => 3,
        'س' | 'ش' => 4,
        'ص' | 'ض' => 5,
        'ط' | 'ظ' => 6,
        'ع' | 'غ' => 7,
        'ف' | 'ق' => 8,
        _ => return None,
    })
}

/// Does this letter have a dot its dot-sibling lacks?
fn claims_a_dot(c: char) -> bool {
    matches!(c, 'ج' | 'خ' | 'ذ' | 'ز' | 'ش' | 'ض' | 'ظ' | 'غ')
}

/// From this probability a dot-sibling beside the chosen letter is worth a second look.
const DOT_ALT_MIN: f32 = 0.005;
/// A word's reading with less than this is doubtful (`pipeline::TAU_TEXT`).
const WORD_SURE: f32 = 0.9;
/// Confidence of a line with a word read in two ways: below `TAU_TEXT`, so it is flagged.
const WORD_UNSETTLED: f32 = 0.85;

/// Confidence in what is kept of the line's reading, word by word (`taken` columns are other
/// reads'). A word in doubt is read again alone: the same letters, surely, settle it. A word whose
/// dots the model hesitated on and that reads differently alone stays unsettled, and the line
/// says so: which reading is right is not guessed. Spaces beside a lost number and characters it
/// nearly emitted there are doubt about the number, not about what is kept. Characters are where
/// they were emitted, not moved to their word (`owned_xs`): a late letter outside its word lowers
/// the confidence, and moving it there settled lines whose other letters both readers misread
/// (devf: 2 more silent lines, «البيات» for «البيان»).
fn kept_confidence(c: &Crop, line: &Decoded, px_per_frame: f32, taken: &[(u32, u32)]) -> f32 {
    use rayon::prelude::*;
    let x_of = |frame: usize| (frame as f32 + 0.5) * px_per_frame;
    let in_taken = |x: f32| taken.iter().any(|t| x >= t.0 as f32 && x < t.1 as f32);
    let near = 3.0 * px_per_frame;
    let words: Vec<(u32, u32)> = word_spans(c).into_iter().filter(|w| !taken.iter().any(|t| w.0 < t.1 && t.0 < w.1)).collect();
    let marks = small_marks(c);
    // The same model can read a word wrong twice, and it does when it sees a dot that is not
    // printed: a letter it hesitated on that needs a dot, with no mark over its columns, stays
    // unsettled. (A dot can also touch its letter, so without hesitation this proves nothing.)
    let reach = ink_height(c) as f32 * 0.35 + px_per_frame;
    let hesitated = |d: &DChar| d.alt.is_some_and(|(a, q)| q >= DOT_ALT_MIN && dot_family(d.ch).is_some() && dot_family(a) == dot_family(d.ch));
    let dot_missing = |d: &DChar| {
        claims_a_dot(d.ch) && hesitated(d) && !marks.iter().any(|m| m[0] as f32 <= x_of(d.frame) + reach && (m[0] + m[2]) as f32 + reach >= x_of(d.frame))
    };
    // (lowest confidence in the word, unsettled, its columns when the second read settled it)
    let checked: Vec<(f32, bool, Option<(u32, u32)>)> = words
        .par_iter()
        .map(|w| {
            let chars: Vec<&DChar> = line.chars.iter().filter(|d| d.ch != ' ' && x_of(d.frame) >= w.0 as f32 && x_of(d.frame) < w.1 as f32).collect();
            let p = chars.iter().map(|d| d.p).fold(1.0f32, f32::min);
            let dotty = chars.iter().any(|d| hesitated(d));
            if chars.iter().any(|d| dot_missing(d)) {
                return (p, true, None);
            }
            if chars.is_empty() || (!dotty && p >= WORD_SURE) {
                return (p, false, None);
            }
            let Ok(alone) = V5_AR.recognise(&sub_crop(c, w.0, w.1), &|_| true) else { return (p, dotty, None) };
            let letters: String = chars.iter().map(|d| d.ch).collect();
            let read: String = alone.text().chars().filter(|x| *x != ' ').collect();
            if read == letters && alone.p_min >= WORD_SURE { (alone.p_min, false, Some(*w)) } else { (p, dotty && read != letters, None) }
        })
        .collect();
    let in_word = |x: f32| words.iter().any(|w| x >= w.0 as f32 && x < w.1 as f32);
    let settled = |x: f32| checked.iter().filter_map(|k| k.2).any(|w| x >= w.0 as f32 && x < w.1 as f32);
    let outside = line.chars.iter().filter(|d| d.ch != ' ' && !in_taken(x_of(d.frame)) && !in_word(x_of(d.frame))).map(|d| d.p).fold(1.0f32, f32::min);
    let dropped = line
        .drops
        .iter()
        .filter(|(f, _)| !settled(x_of(*f)) && !taken.iter().any(|t| x_of(*f) >= t.0 as f32 - near && x_of(*f) < t.1 as f32 + near))
        .map(|d| d.1)
        .fold(0.0f32, f32::max);
    let p = checked.iter().map(|k| k.0).fold(outside.min(1.0 - dropped), f32::min);
    if checked.iter().any(|k| k.1) { p.min(WORD_UNSETTLED) } else { p }
}

/// An Arabic line as read whole, with the spans it did not really read replaced by their own
/// reads: spans where it emitted (almost) nothing for the ink, emitted digits or Latin, or where
/// the ink has the shape of a number. Other text keeps the whole-line reading, which is the
/// stronger one for Arabic. `None`: nothing to re-read. `p_min` covers what is kept and what is
/// new; `alts` holds the line with the second reader's digits when the two differ.
fn splice_spans(c: &Crop, line: &Decoded, px_per_frame: f32) -> Option<Read> {
    let ink_h = ink_height(c);
    let words = word_spans(c);
    let x_of = |frame: usize| owner_x((frame as f32 + 0.5) * px_per_frame, &words);
    let mut spans: Vec<Span> = Vec::new();
    for &(x0, x1) in &words {
        let chars: Vec<&DChar> = line.chars.iter().filter(|d| d.ch != ' ' && x_of(d.frame) >= x0 as f32 && x_of(d.frame) < x1 as f32).collect();
        // Letters and digits are at least this wide for their line's height.
        let unread = (chars.len() as u32 * ink_h * 2) < (x1 - x0);
        let not_arabic = chars.iter().any(|d| western_alnum(d.ch) || number_char(d.ch));
        if unread || not_arabic || digit_shaped(c, x0, x1) {
            spans.push(Span { x0, x1, doubted: unread || not_arabic, part: false });
        }
    }
    // Inside the other spans: pieces shaped like a number where the line read nothing.
    for (x0, x1) in fine_spans(c) {
        let (a, b) = (x0 as f32 + (x1 - x0) as f32 * 0.2, x1 as f32 - (x1 - x0) as f32 * 0.2);
        let read_there = line.chars.iter().any(|d| d.ch != ' ' && x_of(d.frame) >= a && x_of(d.frame) < b);
        let free = !spans.iter().any(|s| x0 < s.x1 && s.x0 < x1);
        if free && !read_there && digit_shaped(c, x0, x1) {
            spans.push(Span { x0, x1, doubted: false, part: true });
        }
    }
    spans.sort_by_key(|s| s.x0);
    if spans.is_empty() {
        return None;
    }
    use rayon::prelude::*;
    let mut reads: Vec<Option<SpanRead>> = spans.par_iter().map(|s| read_span(c, s)).collect();
    // A narrow glyph ("1") can stand apart like a word gap and cut a number in two. Two pieces
    // that could be one number are read again as one: the models see any real gap themselves.
    let mut i = 0;
    while i + 1 < spans.len() {
        let joins = |a: &Option<SpanRead>, b: &Option<SpanRead>| {
            a.as_ref().is_some_and(|r| r.0.ends_with(number_char)) && b.as_ref().is_some_and(|r| r.0.starts_with(number_char))
        };
        if joins(&reads[i], &reads[i + 1]) && read_together((spans[i].x0, spans[i].x1), (spans[i + 1].x0, spans[i + 1].x1), ink_h) {
            let one =
                Span { x0: spans[i].x0, x1: spans[i + 1].x1, doubted: spans[i].doubted || spans[i + 1].doubted, part: spans[i].part && spans[i + 1].part };
            if let Some(r) = read_span(c, &one) {
                spans[i] = one;
                reads[i] = Some(r);
                spans.remove(i + 1);
                reads.remove(i + 1);
                continue;
            }
        }
        i += 1;
    }
    let read: Vec<SpanText> = spans
        .iter()
        .zip(reads)
        .filter_map(|(s, r)| r.map(|r| SpanText { x0: s.x0, x1: s.x1, part: s.part, doubted: s.doubted, read: count_the_ink(c, s, r) }))
        .collect();
    let chars = owned_chars(line.chars.iter().map(|d| ((d.frame as f32 + 0.5) * px_per_frame, d.ch)), &words);
    splice(&chars, &read, &|taken| kept_confidence(c, line, px_per_frame, taken))
}

/// Where a character the line emitted at `x` belongs, given the line's word spans (left to right).
/// The recogniser emits a character at or after the end of its glyph, up to two frames late: a
/// word's last letter can come out in the gap after it, or past the right end of the ink (the
/// line's first letter in Arabic, often the alef of «ال»). Such a character is the word's on its
/// left (one before the first word is the first word's), so a span read alone takes it with
/// the rest of the word instead of leaving it to be read twice («ا التاريخ», "Dell l").
fn owner_x(x: f32, words: &[(u32, u32)]) -> f32 {
    if words.iter().any(|w| x >= w.0 as f32 && x < w.1 as f32) {
        return x;
    }
    match words.iter().rev().find(|w| w.1 as f32 <= x) {
        Some(w) => w.1 as f32 - 0.5,
        None => words.first().map_or(x, |w| w.0 as f32 + 0.5),
    }
}

/// The x of each of the line's characters (x as emitted, character; in the order emitted) at the
/// word it belongs to. A letter goes where `owner_x` puts it, but never before a letter emitted
/// ahead of it: the splice sorts by x, and a letter moved to a word's edge must not cross its
/// neighbour there («لاتاريخ» for «التاريخ», "213" for "123"). A space stays where it was emitted
/// and takes no part in that order: moved to a word's last column it could land before the word's
/// last letter («حسبا لاتفاق»), and a letter emitted after a space can still be the late last
/// letter of the word before it.
fn owned_xs(chars: impl Iterator<Item = (f32, char)>, words: &[(u32, u32)]) -> Vec<f32> {
    let mut last = f32::MIN;
    chars
        .map(|(x, ch)| {
            if ch == ' ' {
                return x;
            }
            last = last.max(owner_x(x, words));
            last
        })
        .collect()
}

/// The line's characters with their x from `owned_xs`.
fn owned_chars(chars: impl Iterator<Item = (f32, char)>, words: &[(u32, u32)]) -> Vec<(f32, char)> {
    let chars: Vec<(f32, char)> = chars.collect();
    owned_xs(chars.iter().copied(), words).into_iter().zip(chars).map(|(x, (_, ch))| (x, ch)).collect()
}

/// Only marks: no letter and no digit ("...", "-", ":").
fn marks_only(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(char::is_alphanumeric)
}

/// A span read alone, to be put in the line.
struct SpanText {
    x0: u32,
    x1: u32,
    part: bool,
    doubted: bool,
    read: SpanRead,
}

/// The line as read whole (`chars`: each character at its x, left to right) with the spans read
/// alone put in. `p_kept(taken)`: confidence in what is kept of the line, the `taken` columns
/// being the spans'.
///
/// - A piece of a word (`part`) stands for a number the line lost: where the line read anything,
///   it lost nothing, and the piece is not put in (it would add a character the line already
///   has, such as an alef read alone as ١).
/// - A word the line read as Arabic letters that fill its ink (not `doubted`) is re-read only for
///   the shape of its ink: the line's reading, the stronger one for Arabic, stays. So it does when
///   the line read Arabic letters in a span and the read alone has none ("2024/ح/3092" read alone
///   as "2024/2/3092" by both readers). When the read alone differs, which one is printed is not
///   guessed: the line is in doubt and the read alone is its alternative.
/// - A span where the line read only marks ("...") and the read alone has no letter or digit
///   either: when the two differ, the one with more marks is shown (a reader drops a repeated
///   point more easily than it makes one up), and the line is in doubt.
/// - Other spans replace what the line read there, with a space on each side.
///
/// Letters in `chars` are at the word they belong to (`owned_chars`): one emitted late stays with its word.
fn splice(chars: &[(f32, char)], spans: &[SpanText], p_kept: &dyn Fn(&[(u32, u32)]) -> f32) -> Option<Read> {
    let in_span = |x: f32, s: &SpanText| x >= s.x0 as f32 && x < s.x1 as f32;
    let line_text = |s: &SpanText| chars.iter().filter(|(x, ch)| *ch != ' ' && in_span(*x, s)).map(|(_, ch)| *ch).collect::<String>();
    let mut replaced: Vec<&SpanText> = Vec::new();
    let mut unsettled: Vec<&SpanText> = Vec::new();
    // Marks read one way by the line and another alone: whichever is put in, the line is in doubt.
    let mut marks_differ = false;
    for s in spans {
        let there = line_text(s);
        let alone: String = s.read.0.chars().filter(|c| *c != ' ').collect();
        if s.part {
            if there.is_empty() {
                replaced.push(s);
            }
        } else if marks_only(&there) && !alone.chars().any(char::is_alphanumeric) {
            // A reader loses a point more easily than it makes one up (repeated marks need a
            // blank frame between them): the reading with more of them is shown, in doubt.
            if alone != there {
                marks_differ = true;
                if alone.chars().count() > there.chars().count() {
                    replaced.push(s);
                } else {
                    unsettled.push(s);
                }
            }
        } else if has_arabic_letter(&there) && (!s.doubted || !has_arabic_letter(&s.read.0)) {
            if alone != there {
                unsettled.push(s);
            }
        } else {
            replaced.push(s);
        }
    }
    if replaced.is_empty() && unsettled.is_empty() {
        return None;
    }
    // Visual order, left to right: kept characters and spans by their position.
    let compose = |second: bool| -> String {
        let taken = |x: f32| replaced.iter().any(|s| in_span(x, s)) || (second && unsettled.iter().any(|s| in_span(x, s)));
        let mut items: Vec<(f32, String)> = chars.iter().filter(|(x, _)| !taken(*x)).map(|(x, ch)| (*x, ch.to_string())).collect();
        for s in replaced.iter().chain(if second { &unsettled[..] } else { &[] }) {
            let (text, _, other) = &s.read;
            let t = if second { other.as_ref().unwrap_or(text) } else { text };
            items.push((s.x0 as f32, format!(" {t} ")));
        }
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        items.into_iter().map(|i| i.1).collect()
    };
    let taken: Vec<(u32, u32)> = replaced.iter().map(|s| (s.x0, s.x1)).collect();
    let mut p_min = replaced.iter().map(|s| s.read.1).fold(p_kept(&taken), f32::min);
    if !unsettled.is_empty() || marks_differ {
        p_min = p_min.min(WORD_UNSETTLED);
    }
    let second = if !unsettled.is_empty() || replaced.iter().any(|s| s.read.2.is_some()) { vec![bidi::ocr_logical(&compose(true)).text] } else { vec![] };
    Some(ordered_read(format!("{}+{}", V5_AR.tag, V6_SMALL.tag), &compose(false), p_min, second))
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
    fn installed(&self) -> bool {
        self.rec.pool.installed()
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
                Some(Ok(d)) if !d.text().trim().is_empty() && d.p_min >= LATIN_MIN_P => (j.idx, text_read(V6_SMALL.tag, &d)),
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A recogniser's output: characters in the order the CTC decoder emits them (left to right on
    /// the image), one frame each, all with confidence `p`.
    fn emitted(visual: &str, p: f32) -> Decoded {
        let chars = visual.chars().enumerate().map(|(i, ch)| ocr_common::DChar { ch, p, frame: i, alt: None }).collect();
        Decoded { chars, p_min: p, drops: vec![] }
    }

    fn text(visual: &str) -> Read {
        text_read("t", &emitted(visual, 0.99))
    }

    /// A read the drawing settles: in logical order, as sure as the recogniser, no alternative.
    fn settled(visual: &str, typed: &str) {
        let r = text(visual);
        assert_eq!((r.raw.as_str(), r.p_min, r.alts.is_empty()), (typed, 0.99, true), "{visual}");
    }

    #[test]
    fn arabic_words_with_al_keep_their_letters() {
        settled("مسالا", "الاسم");
        settled("ديصرلا", "الرصيد");
        settled("هللا دبع ىفطصم", "مصطفى عبد الله");
        settled("ريدقتلاو مارتحالا قئاف عم", "مع فائق الاحترام والتقدير");
    }

    #[test]
    fn a_leading_minus_stays_in_front() {
        settled("500- بحس", "سحب -500");
        settled("١٢٥- بحس", "سحب -١٢٥");
        settled("٥٠٠-", "-٥٠٠");
        settled("رانيد ٥٠٠- ديصرلا", "الرصيد -٥٠٠ دينار");
        // A minus drawn on the left of Arabic-Indic digits was typed after them (the sign is the same).
        settled("-١٢٬٥٠٠٫٧٥", "١٢٬٥٠٠٫٧٥-");
        // Without Arabic a line is left to right: as read.
        settled("-1,250.00", "-1,250.00");
    }

    #[test]
    fn date_groups_keep_their_order() {
        settled("2026/11/08 خيراتلا", "التاريخ 2026/11/08");
        settled("08/11/2026 خيراتلا", "التاريخ 08/11/2026");
        settled("٠٨/١١/٢٠٢٦ خيراتلا", "التاريخ ٠٨/١١/٢٠٢٦");
        settled("٢٠٢٦/١١/٠٨", "٢٠٢٦/١١/٠٨");
        // Hyphens do not join numbers after Arabic text: the groups are drawn last first.
        settled("08-11-2026 خيرات", "تاريخ 2026-11-08");
        settled("٠٨-١١-٢٠٢٦ خيرات", "تاريخ ٢٠٢٦-١١-٠٨");
        settled("2024/ح/3092 :ددعلا", "العدد: 3092/ح/2024");
        settled("08-11-2026", "08-11-2026");
    }

    #[test]
    fn mixed_arabic_and_english() {
        settled("UPS ةيراطب", "بطارية UPS");
        settled("4471 مقر ACME Ltd نم ةلاوح", "حوالة من ACME Ltd رقم 4471");
        settled("(ةمدخ) موسر", "رسوم (خدمة)");
        settled("Transfer fee 2.50 USD", "Transfer fee 2.50 USD");
        // "اشتراك Microsoft 365" and "اشتراك 365 Microsoft" are drawn the same: not guessed.
        let r = text("Microsoft 365 كارتشا");
        assert_eq!(r.raw, "اشتراك Microsoft 365");
        assert_eq!(r.alts, vec!["اشتراك 365 Microsoft".to_string()]);
        assert!(r.p_min < 0.9, "{}", r.p_min);
    }

    #[test]
    fn a_line_no_typed_text_draws_is_in_doubt() {
        // Brackets as this line has them are drawn by no typed text: in doubt, and its characters
        // are all kept (the brackets of the right-to-left run turned back).
        let r = text("(SAR (830.38 :غلبملا");
        assert_eq!(r.raw, "المبلغ: 830.38) SAR)");
        assert!(r.p_min < 0.9, "{r:?}");
    }

    fn number(strict: &str, lettered: &str) -> Read {
        number_read("n", &emitted(strict, 0.98), &emitted(lettered, 0.97))
    }

    #[test]
    fn sign_markers_stay_in_number_reads() {
        assert_eq!(number("1,250.00 ", "1,250.00 Dr").raw, "1,250.00 Dr");
        assert_eq!(number("845,000", "845,000Cr").raw, "845,000Cr");
        assert_eq!(number(" 12", "DR 12").raw, "DR 12");
        // Arabic markers: drawn right to left, kept in logical order.
        assert_eq!(number("1,250.00", "نيدم 1,250.00").raw, "1,250.00 مدين");
        assert_eq!(number("1,250.00-", "نئاد 1,250.00-").raw, "-1,250.00 دائن");
        // The marker read is the read: its confidence.
        assert_eq!(number("1,250.00 ", "1,250.00 Dr").p_min, 0.97);
        // A marker beside a currency word.
        assert_eq!(number("706  ", "706 DR IQD").raw, "706 DR IQD");
    }

    #[test]
    fn other_letters_in_a_number_read_are_doubt_not_dropped_silently() {
        // Currency words do not change the amount: the digits are read as before.
        let r = number("1,250 ", "1,250 IQD");
        assert_eq!((r.raw.as_str(), r.p_min), ("1,250", 0.98));
        // A letter where a digit should be: the strict read, in doubt.
        let r = number_read("n", &emitted("100", 0.98), &Decoded { chars: vec![], p_min: 0.0, drops: vec![] });
        assert_eq!((r.raw.as_str(), r.p_min), ("100", 0.98));
        let mut lettered = emitted("1O0", 0.97);
        lettered.chars[1].p = 0.7;
        let r = number_read("n", &emitted("100", 0.98), &lettered);
        assert_eq!(r.raw, "100");
        assert!(r.p_min <= 0.3 + 1e-6, "{}", r.p_min);
        // "Dr" inside the number is no marker.
        let r = number("1250", "12Dr50");
        assert!(r.raw == "1250" && r.p_min < 0.1, "{r:?}");
    }

    /// The line's characters at x = 10 × i + 5 (one per 10 px), left to right.
    fn line_at(visual: &str) -> Vec<(f32, char)> {
        visual.chars().enumerate().map(|(i, ch)| (10.0 * i as f32 + 5.0, ch)).collect()
    }

    fn span(x0: u32, x1: u32, part: bool, doubted: bool, text: &str, p: f32, other: Option<&str>) -> SpanText {
        SpanText { x0, x1, part, doubted, read: (text.into(), p, other.map(String::from)) }
    }

    #[test]
    fn a_piece_the_line_read_adds_nothing() {
        // "الاسم" read whole ("مسالا"); the alef of ال, read alone, is ١: the line read it already.
        let line = line_at("مسالا");
        assert!(splice(&line, &[span(36, 50, true, false, "١", 0.95, None)], &|_| 0.99).is_none());
        // A number the line lost, glued to a word: put in.
        let line: Vec<(f32, char)> = line_at("....مقر").into_iter().skip(4).collect();
        let r = splice(&line, &[span(0, 40, true, false, "123", 0.95, None)], &|_| 0.99).unwrap();
        assert_eq!((r.raw.as_str(), r.p_min), ("رقم 123", 0.95));
    }

    #[test]
    fn arabic_the_line_read_is_kept_and_another_reading_is_doubt() {
        // "الله" read whole; v6 reads the span alone as "aUI": the line's reading stays, in doubt.
        let line = line_at("هللا مسب");
        let r = splice(&line, &[span(0, 40, false, false, "aUI", 0.95, None)], &|_| 0.99).unwrap();
        assert_eq!(r.raw, "بسم الله");
        assert!(r.p_min < 0.9 && r.alts == vec!["بسم aUI".to_string()], "{r:?}");
        // Read alone the same letters: nothing to say.
        assert!(splice(&line, &[span(0, 40, false, false, "هللا", 0.95, None)], &|_| 0.99).is_none());
        // The line read digits and ح, both readers alone only digits: the ح is not dropped.
        let line = line_at("2024/ح/3092 :ددعلا");
        let r = splice(&line, &[span(0, 110, false, true, "2024/2/3092", 0.99, None)], &|_| 0.99).unwrap();
        assert_eq!(r.raw, "العدد: 3092/ح/2024");
        assert!(r.p_min < 0.9 && r.alts == vec!["العدد: 2024/2/3092".to_string()], "{r:?}");
    }

    #[test]
    fn a_number_the_line_misread_is_replaced() {
        let line = line_at("2O26 خيرات");
        let r = splice(&line, &[span(0, 40, false, true, "2026", 0.96, Some("2028"))], &|_| 0.99).unwrap();
        assert_eq!((r.raw.as_str(), r.p_min), ("تاريخ 2026", 0.96));
        assert_eq!(r.alts, vec!["تاريخ 2028".to_string()]);
    }

    /// `line_at` with each character moved to the word it belongs to (`owner_x`).
    fn owned(visual: &str, words: &[(u32, u32)]) -> Vec<(f32, char)> {
        owned_chars(line_at(visual).into_iter(), words)
    }

    #[test]
    fn a_late_character_belongs_to_the_word_on_its_left() {
        let words = [(10, 60), (80, 150)];
        // Inside a word: where it was emitted.
        assert_eq!(owner_x(30.0, &words), 30.0);
        // In the gap after a word, or past the right end of the ink: that word's last column.
        assert_eq!(owner_x(70.0, &words), 59.5);
        assert_eq!(owner_x(165.0, &words), 149.5);
        // Before the first word: the first word's.
        assert_eq!(owner_x(4.0, &words), 10.5);
        assert_eq!(owner_x(4.0, &[]), 4.0);
    }

    #[test]
    fn a_span_read_alone_takes_its_late_letters_with_it() {
        // O3b class 1: «التاريخ: 22/03/2021» drawn in 170 px, one word span; the line's alef of ال
        // comes out at x = 185, past the ink. Read alone, the span replaces the whole word: the
        // alef must not stay as well («ا التاريخ»).
        let visual = "22/03/2021 :خيراتلا";
        let whole = || span(0, 170, false, true, visual, 0.99, None);
        let late = line_at(visual);
        assert_eq!(splice(&late, &[whole()], &|_| 0.99).unwrap().raw, "ال التاريخ: 22/03/2021", "the slip as it was");
        let r = splice(&owned(visual, &[(0, 170)]), &[whole()], &|_| 0.99).unwrap();
        assert_eq!((r.raw.as_str(), r.p_min), ("التاريخ: 22/03/2021", 0.99));
        // "Dell Wi-Fi": the last "l" of "Dell" comes out in the gap before "Wi-Fi".
        let words = [(0, 30), (50, 100)];
        let spans = || [span(0, 30, false, true, "Dell", 0.99, None), span(50, 100, false, true, "Wi-Fi", 0.99, None)];
        assert_eq!(splice(&line_at("Dell Wi-Fi"), &spans(), &|_| 0.99).unwrap().raw, "Dell l Wi-Fi", "the slip as it was");
        assert_eq!(splice(&owned("Dell Wi-Fi", &words), &spans(), &|_| 0.99).unwrap().raw, "Dell Wi-Fi");
    }

    #[test]
    fn a_space_stays_between_the_words_it_parts() {
        // «03/09/2026 حسب الاتفاق» (quick gate): the alef of ال is the left word's last letter, just
        // inside its ink; the space after it was emitted in the gap. Moved to the word's last column
        // the space came before the alef: «حسبا لاتفاق», read silently. Letters move, spaces stay.
        let words = [(0, 40), (50, 120), (130, 160)];
        let mut line: Vec<(f32, char)> = "2026".chars().enumerate().map(|(i, ch)| (5.0 + 10.0 * i as f32, ch)).collect();
        line.push((45.0, ' '));
        line.extend("قافتال".chars().enumerate().map(|(i, ch)| (55.0 + 10.0 * i as f32, ch)));
        line.extend([(119.6, 'ا'), (125.0, ' ')]);
        line.extend("بسح".chars().enumerate().map(|(i, ch)| (135.0 + 10.0 * i as f32, ch)));
        let spans = [span(0, 40, false, true, "2026", 0.99, None)];
        let all_moved: Vec<(f32, char)> = line.iter().map(|&(x, ch)| (owner_x(x, &words), ch)).collect();
        assert_eq!(splice(&all_moved, &spans, &|_| 0.99).unwrap().raw, "حسبا لاتفاق 2026", "the slip as it was");
        assert_eq!(splice(&owned_chars(line.into_iter(), &words), &spans, &|_| 0.99).unwrap().raw, "حسب الاتفاق 2026");
    }

    #[test]
    fn a_moved_letter_never_crosses_its_neighbour() {
        // Council finding on 979ae35: «التاريخ» drawn in 70 px; the line's lam at x = 69.7, just
        // inside the ink, and the late alef at 76, past it. Moved to the word's last column (69.5)
        // alone, the alef sorted before the lam: «لاتاريخ».
        let words = [(0, 70)];
        let mut line: Vec<(f32, char)> = "خيرات".chars().enumerate().map(|(i, ch)| (5.0 + 12.0 * i as f32, ch)).collect();
        line.extend([(69.7, 'ل'), (76.0, 'ا')]);
        let whole = [span(0, 70, false, true, "خيراتلا", 0.99, None)];
        // The span read alone takes the alef with the rest: one alef, in its place.
        let xs: Vec<f32> = owned_chars(line.iter().copied(), &words).iter().map(|c| c.0).collect();
        assert!(xs.windows(2).all(|w| w[0] <= w[1]), "{xs:?}");
        let digits = || [span(80, 100, false, true, "12", 0.99, None)];
        let mut with_number = line.clone();
        with_number.extend([(78.0, ' '), (85.0, '1'), (95.0, '2')]);
        let moved_alone: Vec<(f32, char)> = with_number.iter().map(|&(x, ch)| (if ch == ' ' { x } else { owner_x(x, &[(0, 70), (80, 100)]) }, ch)).collect();
        assert_eq!(splice(&moved_alone, &digits(), &|_| 0.99).unwrap().raw, "12 لاتاريخ", "the slip as it was");
        let r = splice(&owned_chars(with_number.into_iter(), &[(0, 70), (80, 100)]), &digits(), &|_| 0.99).unwrap();
        assert_eq!(r.raw, "12 التاريخ");
        assert_eq!(splice(&owned_chars(line.into_iter(), &words), &whole, &|_| 0.99).unwrap().raw, "التاريخ");
        // Before the first word: "1" at x = 2 goes to the word's first column (10.5), and "2",
        // emitted after it at 10.2 inside the word, stays after it: "123", never "213".
        let words = [(10, 60)];
        let line = vec![(2.0, '1'), (10.2, '2'), (30.0, '3')];
        let r = splice(&owned_chars(line.into_iter(), &words), &[span(10, 60, false, true, "123", 0.99, None)], &|_| 0.99);
        assert!(r.as_ref().is_none_or(|r| r.raw == "123"), "{r:?}");
        let xs: Vec<f32> = owned_chars([(2.0, '1'), (10.2, '2'), (30.0, '3')].into_iter(), &words).iter().map(|c| c.0).collect();
        assert_eq!(xs, vec![10.5, 10.5, 30.0]);
        let text: String = {
            let mut v = owned_chars([(2.0, '1'), (10.2, '2'), (30.0, '3')].into_iter(), &words);
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
            v.into_iter().map(|c| c.1).collect()
        };
        assert_eq!(text, "123");
    }

    #[test]
    fn marks_the_line_read_are_kept_and_another_reading_is_doubt() {
        // «بعد التحية ...»: the dots read alone as "..": the line's three stay, in doubt.
        let line = line_at("... ةيحتلا دعب");
        let r = splice(&line, &[span(0, 30, false, true, "..", 0.99, None)], &|_| 0.99).unwrap();
        assert_eq!(r.raw, "بعد التحية ...");
        assert!(r.p_min < 0.9 && r.alts == vec!["بعد التحية ..".to_string()], "{r:?}");
        // The same marks read alone: nothing to say.
        assert!(splice(&line, &[span(0, 30, false, true, "...", 0.99, None)], &|_| 0.99).is_none());
        // The line lost a point the read alone has: the read alone, in doubt.
        let r = splice(&line_at(".. ةيحتلا دعب"), &[span(0, 20, false, true, "...", 0.99, None)], &|_| 0.99).unwrap();
        assert!(r.raw == "بعد التحية ..." && r.p_min < 0.9, "{r:?}");
        // Digits read alone where the line read only marks: the read alone is put in, as before.
        let r = splice(&line_at("-- ةيحتلا"), &[span(0, 20, false, true, "12", 0.95, None)], &|_| 0.99).unwrap();
        assert_eq!(r.raw, "التحية 12");
    }

    fn latin(raw: &str, p: f32) -> Read {
        Read { reader: V6_SMALL.tag.into(), raw: raw.into(), p_min: p, alts: vec![] }
    }

    #[test]
    fn a_latin_line_keeps_the_spaces_v6_dropped() {
        // O3b class 3: v6 drops a space v5-ar kept.
        let r = latin_spaces(latin("Date:15/07/2020", 0.99), "Date: 15/07/2020");
        assert_eq!((r.raw.as_str(), r.p_min, r.reader.as_str()), ("Date: 15/07/2020", 0.99, V6_SMALL.tag));
        assert_eq!(r.alts, vec!["Date:15/07/2020".to_string()]);
        assert_eq!(latin_spaces(latin("KarimSmith", 0.99), "Karim Smith").raw, "Karim Smith");
        assert_eq!(latin_spaces(latin("No.8512", 0.99), "No. 8512").raw, "No. 8512");
        assert_eq!(latin_spaces(latin("KWD4.670", 0.99), "KWD 4.670").raw, "KWD 4.670");
        // v6's own spaces stay where v5-ar has none.
        assert_eq!(latin_spaces(latin("CC: SarahTaylor", 0.99), "CC:Sarah Taylor").raw, "CC: Sarah Taylor");
        // v5-ar's space after a hyphen or before a closing mark: v6 stays, as sure as it was.
        let r = latin_spaces(latin("To: Michael Al-Jubouri", 0.97), "To: Michael Al- Jubouri");
        assert_eq!((r.raw.as_str(), r.p_min), ("To: Michael Al-Jubouri", 0.97));
        assert_eq!(latin_spaces(latin("Invoice No.: No. 1503", 0.97), "Invoice No. : No. 1503").raw, "Invoice No.: No. 1503");
        // A space inside a number is not guessed: v6's digits, in doubt, v5-ar's spacing beside them.
        for (v6, v5) in [("74391.94", "74 391.94"), ("1.250", "1. 250"), ("TRX35861210", "TRX358612 10")] {
            let r = latin_spaces(latin(v6, 0.99), v5);
            assert!(r.raw == v6 && r.p_min < 0.9 && r.alts == vec![v5.to_string()], "{r:?}");
        }
        // Other characters differ: v6's reading, unchanged (its letters are the better ones).
        let r = latin_spaces(latin("Invoice No.", 0.95), "lnvoice No .");
        assert_eq!((r.raw.as_str(), r.p_min), ("Invoice No.", 0.95));
        // The same spacing: unchanged.
        assert_eq!(latin_spaces(latin("Karim Smith", 0.99), "Karim Smith").p_min, 0.99);
    }

    #[test]
    fn letters_that_differ_by_their_dots() {
        assert_eq!(dot_family('ح'), dot_family('ج'));
        assert_eq!(dot_family('ر'), dot_family('ز'));
        assert_ne!(dot_family('ر'), dot_family('د'));
        assert_eq!(dot_family('ا'), None);
        assert!(claims_a_dot('ز') && claims_a_dot('خ') && !claims_a_dot('ر') && !claims_a_dot('ح'));
    }

    #[test]
    fn number_characters_are_digits_and_their_separators() {
        for c in ['7', '٣', ',', '٬', '٫', '/', '-'] {
            assert!(number_char(c), "{c}");
        }
        assert!(!number_char('م') && !number_char(':'));
    }
}
