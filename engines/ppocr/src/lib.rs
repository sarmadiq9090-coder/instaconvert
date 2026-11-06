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
    Crop, DChar, Decoded, Pool, crop, ctc_decode, digit_shaped, fine_spans, ink_count, ink_height, number_tokens, numeric_char, read_together, resize,
    small_marks, sub_crop, tight_rows, visual_to_logical, word_spans,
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
        let px_per_frame = w as f32 / t.max(1) as f32 * c.w as f32 / nw as f32;
        Ok((ctc_decode(&probs, t, cls, 0, &vocab, allowed, needs_softmax), px_per_frame))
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
    if matches!(usage, Use::Text) && rec.tag == V5_AR.tag {
        return read_v5_text(&c);
    }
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
            Read { reader: rec.tag.into(), raw, p_min: d.p_min, alts }
        }
        Err(_) => Read { reader: rec.tag.into(), raw: String::new(), p_min: 0.0, alts: vec![] },
    }
}

/// The Text reader on one line or cell: v5-ar reads it whole; what it has not really read in an
/// Arabic line is read again span by span (`splice_spans`); Latin-only text goes to v6, which
/// reads Latin better.
fn read_v5_text(c: &Crop) -> Read {
    let Ok((d, px_per_frame)) = V5_AR.recognise_located(c, &|_| true) else {
        return Read { reader: V5_AR.tag.into(), raw: String::new(), p_min: 0.0, alts: vec![] };
    };
    let read = Read { reader: V5_AR.tag.into(), raw: visual_to_logical(&d.text()), p_min: d.p_min, alts: vec![] };
    if has_arabic_letter(&read.raw) {
        return splice_spans(c, &d, px_per_frame).unwrap_or_else(|| Read { p_min: kept_confidence(c, &d, px_per_frame, &[]), ..read });
    }
    if !has_arabic_script(&read.raw) && V6_SMALL.available() {
        let latin = read_one(&V6_SMALL, Use::Text, Some(c.clone()));
        if !latin.raw.is_empty() {
            return latin;
        }
    }
    read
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
/// nearly emitted there are doubt about the number, not about what is kept.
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
    let x_of = |frame: usize| (frame as f32 + 0.5) * px_per_frame;
    let mut spans: Vec<Span> = Vec::new();
    for (x0, x1) in word_spans(c) {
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
    let reads: Vec<Option<SpanRead>> = spans.iter().zip(reads).map(|(s, r)| r.map(|r| count_the_ink(c, s, r))).collect();
    let replaced: Vec<(&Span, &SpanRead)> = spans.iter().zip(&reads).filter_map(|(s, r)| r.as_ref().map(|r| (s, r))).collect();
    if replaced.is_empty() {
        return None;
    }
    let inside = |x: f32| replaced.iter().any(|(s, _)| x >= s.x0 as f32 && x < s.x1 as f32);
    // Visual order, left to right: kept characters and spans by their position.
    let compose = |second: bool| -> String {
        let mut items: Vec<(f32, String)> = line.chars.iter().filter(|d| !inside(x_of(d.frame))).map(|d| (x_of(d.frame), d.ch.to_string())).collect();
        for (s, (text, _, other)) in &replaced {
            let t = if second { other.as_ref().unwrap_or(text) } else { text };
            items.push((s.x0 as f32, format!(" {t} ")));
        }
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        items.into_iter().map(|i| i.1).collect()
    };
    let raw = visual_to_logical(&compose(false));
    let taken: Vec<(u32, u32)> = replaced.iter().map(|(s, _)| (s.x0, s.x1)).collect();
    let p_min = replaced.iter().map(|(_, r)| r.1).fold(kept_confidence(c, line, px_per_frame, &taken), f32::min);
    let alts = if replaced.iter().any(|(_, r)| r.2.is_some()) { vec![visual_to_logical(&compose(true))] } else { vec![] };
    Some(Read { reader: format!("{}+{}", V5_AR.tag, V6_SMALL.tag), raw, p_min, alts })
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

#[cfg(test)]
mod tests {
    use super::*;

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
