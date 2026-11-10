//! Span re-read: a slip at the edge of a recognised span (a stray «ا», «١», «|», «l» or «I» read
//! from a rule, a cell border or a speck; extra marks after the last number or word: "فقط..",
//! "Total'") is read again with that edge of the ink trimmed. When
//! the trimmed crop reads as the span without the slip, and more surely, the reading without it
//! becomes a suggestion: a flag with the proposed text, the original kept, never applied.
//!
//! Which slips to look for comes from the text (`check_text_spans::edge_trim`); the pixels decide
//! whether there is ink to trim: the edge pieces, one per character of the slip at most, must be
//! narrow (a stroke, a dot, a tick) and stand apart from the rest of the span. What the text alone can tell is the `text-spans` check's.

use check_text_spans::{Class, End, Trim, edge_trim};
use image::GrayImage;
use model::{CellJob, CropRef, Digits, Flag, Gray, Read, Role, Slot};
use ocr_common::{Crop, crop, fine_spans, ink_height};

use crate::assemble::TAU_TEXT;

#[linkme::distributed_slice(model::REASONS)]
static SPAN_REASONS: &[model::Reason] = &[
    model::Reason {
        key: "pipe_span_edge",
        ar: "قُرئ «{raw}» وفي طرفه «{glyph}»، وأُعيدت قراءته دون ذلك الطرف فقُرئ «{alt}» بثقة أعلى؛ قارنه بالأصل",
        en: "“{raw}” was read with “{glyph}” at one edge; read again without that edge it reads “{alt}”, more surely; compare it with the original",
    },
    model::Reason {
        key: "pipe_span_tail",
        ar: "قُرئ «{raw}» وفي آخره «{glyph}»، وأُعيدت قراءته دون ذلك فقُرئ «{alt}» بثقة أعلى؛ قارنه بالأصل",
        en: "“{raw}” was read with “{glyph}” at its end; read again without it, it reads “{alt}”, more surely; compare it with the original",
    },
];

/// How much surer the trimmed read must be than the first.
const SURER_BY: f32 = 0.01;

/// A slip the pixels confirmed.
#[derive(Debug, Clone)]
pub(crate) struct SpanFix {
    pub trim: Trim,
    /// The first read's confidence, and the trimmed read.
    pub p_first: f32,
    pub again: Read,
}

impl SpanFix {
    fn reason(&self) -> &'static str {
        match self.trim.class {
            Class::Stray => "pipe_span_edge",
            Class::Tail => "pipe_span_tail",
        }
    }

    /// The pixels may suggest a stray glyph away, even one that is also printed alone. Marks
    /// after a number stay a question: a narrow piece there may be a digit ("1") or a separator.
    fn offers(&self) -> bool {
        self.trim.suggest || self.trim.class == Class::Stray
    }

    /// The flag on a table cell: the whole cell without the slip is the suggestion.
    pub(crate) fn cell_flag(&self, raw: &str, crop: Option<&CropRef>) -> Flag {
        let rest = &self.trim.rest;
        let f = self.base(raw).crop(crop);
        if self.offers() { f.suggest(rest.clone()).arg("suggestion_text", rest) } else { f }
    }

    /// The flag on a line, on its word with the slip (`first_word`: the line's first word in
    /// the page's words). The word without the slip is the suggestion; a slip that is a word of
    /// its own has none (a word cannot be suggested away), the line without it is in the text.
    pub(crate) fn line_flag(&self, page: u32, line: &str, first_word: usize, crop: &CropRef) -> Flag {
        let words: Vec<&str> = line.split_whitespace().collect();
        let i = match self.trim.end {
            End::Start => 0,
            End::End => words.len().saturating_sub(1),
        };
        let edge = words.get(i).copied().unwrap_or_default();
        let r = &self.trim.removed;
        let word = match self.trim.end {
            End::Start => edge.strip_prefix(r.as_str()),
            End::End => edge.strip_suffix(r.as_str()),
        }
        .unwrap_or(edge)
        .trim();
        let f = self.base(line).crop(Some(crop)).on_table(&format!("word/{page}/{}", first_word + i));
        if word.is_empty() || word == edge || !self.offers() { f } else { f.suggest(word).arg("suggestion_text", word) }
    }

    fn base(&self, raw: &str) -> Flag {
        Flag::new("pipeline", self.reason())
            .arg("raw", raw)
            .arg("alt", &self.trim.rest)
            .arg("glyph", &self.trim.removed)
            .arg("p_first", format!("{:.2}", self.p_first))
            .arg("p_again", format!("{:.2}", self.again.p_min))
            .warn()
    }
}

fn has_arabic(s: &str) -> bool {
    s.chars().any(|c| ('\u{0621}'..='\u{064A}').contains(&c) || ('\u{0671}'..='\u{06D3}').contains(&c))
}

/// Does the logical `end` of `text` lie on the left of its ink? A line with Arabic is a
/// right-to-left paragraph: its last typed character is drawn leftmost, whatever its script.
pub(crate) fn on_left(text: &str, end: End) -> bool {
    has_arabic(text) == (end == End::End)
}

/// `bbox` (the span on the page) without its edge piece on that side, when the ink there is a
/// narrow stroke standing apart: what a rule, a border or a speck leaves. `None`: there is no
/// such piece, so nothing to read again.
pub(crate) fn trimmed_box(c: &Crop, bbox: [u32; 4], left: bool, t: &Trim) -> Option<[u32; 4]> {
    let ink_h = ink_height(c);
    let spans = fine_spans(c);
    if ink_h == 0 || spans.len() < 2 {
        return None;
    }
    // From the edge inwards: one narrow piece per character of the slip (a stroke, a dot, a
    // tick), at most. Spans carry up to 3 px of paper on each side.
    let edge: Vec<(u32, u32)> = if left { spans.clone() } else { spans.iter().rev().copied().collect() };
    let narrow = |s: &(u32, u32)| (s.1 - s.0).saturating_sub(6) * 2 <= ink_h + 4;
    let n = edge.iter().take(t.removed.chars().count()).take_while(|s| narrow(s)).count();
    if n == 0 || n >= edge.len() {
        return None;
    }
    let (piece, next) = (edge[n - 1], edge[n]);
    let gap = if left { next.0.saturating_sub(piece.1) + 6 } else { piece.0.saturating_sub(next.1) + 6 };
    // A glyph that is also printed alone («١», "I") must stand well apart, as a border does.
    if !t.sure && gap * 2 < ink_h {
        return None;
    }
    let cut = if left { (piece.1 + next.0) / 2 } else { (next.1 + piece.0) / 2 };
    let cut = cut.clamp(1, bbox[2].saturating_sub(1));
    Some(if left { [bbox[0] + cut, bbox[1], bbox[2] - cut, bbox[3]] } else { [bbox[0], bbox[1], cut, bbox[3]] })
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The trimmed read is the span without the slip, confident on its own, and surer than the first.
pub(crate) fn confirms(t: &Trim, first: &Read, again: &Read) -> bool {
    squash(&again.raw) == squash(&t.rest) && again.p_min >= TAU_TEXT && again.p_min >= first.p_min + SURER_BY
}

/// Re-read the span `bbox` of `img` with its slip's edge trimmed, if its first read `first`
/// shows one. `Some` only when the pixels agree (see [`confirms`]).
pub(crate) fn reread(page: u32, dpi: u32, img: &GrayImage, bbox: [u32; 4], first: &Read) -> Option<SpanFix> {
    if first.raw.trim().is_empty() || first.reader.starts_with("text-layer") {
        return None;
    }
    let trim = edge_trim(&first.raw)?;
    let gray = Gray { w: img.width(), h: img.height(), px: img.as_raw() };
    let c = crop(&gray, bbox)?;
    let tb = trimmed_box(&c, bbox, on_left(&first.raw, trim.end), &trim)?;
    let job = [CellJob { idx: 0, bbox: tb, role: Role::Details }];
    let r = crate::read::run(&[Slot::Text], page, dpi, img, &job, Digits::Western);
    let again = r.by_cell.first()?.first()?.clone();
    confirms(&trim, first, &again).then_some(SpanFix { trim, p_first: first.p_min, again })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(raw: &str, p: f32) -> Read {
        Read { reader: "ppocr-v5ar".into(), raw: raw.into(), p_min: p, alts: vec![] }
    }

    /// A one-line crop: black boxes (x0, x1) of `h` px ink on white, 60 px high.
    fn line(w: u32, boxes: &[(u32, u32)], h: u32) -> Crop {
        let mut px = vec![255u8; (w * 60) as usize];
        for &(a, b) in boxes {
            for y in 30 - h / 2..30 + h / 2 {
                for x in a..b {
                    px[(y * w + x) as usize] = 0;
                }
            }
        }
        Crop { w, h: 60, px }
    }

    #[test]
    fn the_logical_end_of_an_arabic_line_is_on_the_left() {
        assert!(on_left("تسديد فاتورة ا", End::End));
        assert!(!on_left("تسديد فاتورة ا", End::Start));
        assert!(!on_left("Office stationery l", End::End));
        assert!(on_left("I confirm", End::Start));
    }

    #[test]
    fn a_narrow_stroke_apart_is_trimmed_and_a_word_is_not() {
        let t = edge_trim("تسديد فاتورة ا").unwrap();
        // A 3 px stroke on the left, then two words.
        let c = line(300, &[(10, 13), (60, 150), (170, 280)], 30);
        let b = trimmed_box(&c, [1000, 500, 300, 60], true, &t).expect("trimmed");
        assert!(b[0] > 1013 && b[0] < 1060 && b[0] + b[2] == 1300, "{b:?}");
        // The left piece is a wide word: no stroke to trim.
        let c = line(300, &[(10, 50), (60, 150), (170, 280)], 30);
        assert_eq!(trimmed_box(&c, [0, 0, 300, 60], true, &t), None);
        // On the right, for a left-to-right line ending in "l".
        let t = edge_trim("Office stationery l").unwrap();
        let c = line(300, &[(10, 100), (120, 240), (285, 288)], 30);
        let b = trimmed_box(&c, [0, 0, 300, 60], false, &t).expect("trimmed");
        assert!(b[2] > 240 && b[2] < 285, "{b:?}");
    }

    #[test]
    fn marks_after_a_word_are_trimmed_one_piece_per_character() {
        // "فقط.." in a right-to-left line: two dots on the left of the word.
        let t = edge_trim("دينار فقط..").unwrap();
        assert_eq!((t.class, t.removed.as_str(), t.rest.as_str()), (Class::Tail, "..", "دينار فقط"));
        let c = line(300, &[(10, 14), (22, 26), (40, 150), (170, 280)], 30);
        let b = trimmed_box(&c, [0, 0, 300, 60], true, &t).expect("trimmed");
        assert!(b[0] > 26 && b[0] < 40, "{b:?}");
        // Only one narrow piece there: the cut stops at the word, after one dot.
        let c = line(300, &[(22, 26), (40, 150), (170, 280)], 30);
        let b = trimmed_box(&c, [0, 0, 300, 60], true, &t).expect("trimmed");
        assert!(b[0] > 26 && b[0] < 40, "{b:?}");
    }

    #[test]
    fn marks_after_a_number_are_flagged_without_a_suggestion() {
        let fix = SpanFix { trim: edge_trim("المبلغ 250,000ـ").unwrap(), p_first: 0.7, again: read("المبلغ 250,000", 0.97) };
        let f = fix.cell_flag("المبلغ 250,000ـ", None);
        assert_eq!((f.reason.as_str(), f.suggestion.as_deref()), ("pipe_span_tail", None));
        assert_eq!(f.args["alt"], "المبلغ 250,000");
        let fix = SpanFix { trim: edge_trim("Total amount'").unwrap(), p_first: 0.7, again: read("Total amount", 0.97) };
        let crop = CropRef { page: 0, bbox: [0, 0, 10, 10], sha256: None };
        let f = fix.line_flag(0, "Total amount'", 3, &crop);
        assert_eq!((f.cell.as_deref(), f.suggestion.as_deref()), (Some("word/0/4"), Some("amount")));
    }

    #[test]
    fn a_digit_one_must_stand_well_apart() {
        let t = edge_trim("الفقرة ١").unwrap();
        // Close to the word: a printed digit, not a border.
        let c = line(300, &[(10, 13), (20, 150)], 30);
        assert_eq!(trimmed_box(&c, [0, 0, 300, 60], true, &t), None);
        let c = line(300, &[(10, 13), (60, 150)], 30);
        assert!(trimmed_box(&c, [0, 0, 300, 60], true, &t).is_some());
    }

    #[test]
    fn only_a_surer_reading_of_the_same_text_confirms() {
        let t = edge_trim("تسديد فاتورة ا").unwrap();
        let first = read("تسديد فاتورة ا", 0.62);
        assert!(confirms(&t, &first, &read("تسديد  فاتورة", 0.97)));
        assert!(!confirms(&t, &first, &read("تسديد فاتورة", 0.80)), "not sure enough on its own");
        assert!(!confirms(&t, &read("تسديد فاتورة ا", 0.97), &read("تسديد فاتورة", 0.97)), "not surer");
        assert!(!confirms(&t, &first, &read("تسديد فاتوره", 0.99)), "another text");
    }

    #[test]
    fn the_flag_carries_the_suggestion_and_keeps_the_original() {
        let t = edge_trim("تسديد فاتورة ا").unwrap();
        let fix = SpanFix { trim: t, p_first: 0.62, again: read("تسديد فاتورة", 0.97) };
        let f = fix.cell_flag("تسديد فاتورة ا", None);
        assert_eq!((f.reason.as_str(), f.suggestion.as_deref()), ("pipe_span_edge", Some("تسديد فاتورة")));
        assert_eq!(f.args["suggestion_text"], "تسديد فاتورة");
        assert_eq!(f.args["raw"], "تسديد فاتورة ا");
        // On a line: the stray is a word of its own, so the flag is on it, with no suggestion.
        let crop = CropRef { page: 0, bbox: [0, 0, 10, 10], sha256: None };
        let f = fix.line_flag(0, "تسديد فاتورة ا", 7, &crop);
        assert_eq!((f.cell.as_deref(), f.suggestion.as_deref()), (Some("word/0/9"), None));
        // A bar glued to the last word: that word without it.
        let fix = SpanFix { trim: edge_trim("المبلغ 1,250.00|").unwrap(), p_first: 0.62, again: read("المبلغ 1,250.00", 0.97) };
        let f = fix.line_flag(0, "المبلغ 1,250.00|", 0, &crop);
        assert_eq!((f.cell.as_deref(), f.suggestion.as_deref()), (Some("word/0/1"), Some("1,250.00")));
    }
}
