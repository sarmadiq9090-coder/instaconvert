//! OCR text-span slips, the error classes the training session found on real pages (H1-T gateB):
//! 1. a stray «ا», «١», «|», «l» or «I» read at the start or the end of a span: a ruling line, a
//!    cell border or a speck the reader took for a letter;
//!
//! Pure: flags with the text as it would read without the slip, never a change (only
//! `model::apply_decision` writes a fix, and it keeps the original). On OCR'd text only: a text
//! layer has the characters as typed. The pipeline re-reads such spans with the edge trimmed and
//! raises `pipe_span_*` when the pixels agree; this check covers what the text alone shows, so a
//! span the pipeline already flagged is left to it.
//!
//! The text analysis ([`edge_trim`]) is shared with the pipeline's re-read.

use linkme::distributed_slice;
use model::{CHECKS, Cell, CellRef, Check, CropRef, Document, Flag, Reason, Role};

pub struct TextSpans;

#[distributed_slice(CHECKS)]
static TEXT_SPANS: &dyn Check = &TextSpans;

static REASONS: &[Reason] = &[Reason {
    key: "tsp_stray",
    ar: "«{glyph}» عند طرف النص «{raw}» يبدو علامة زائدة قرأها القارئ (خطًّا أو حدّ خلية)؛ قارنه بالأصل",
    en: "“{glyph}” at the edge of “{raw}” looks like a stray mark the reader picked up (a rule or a cell border); compare it with the original",
}];

/// Which end of the text, in logical (typed) order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Start,
    End,
}

/// Which slip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// A stray glyph at an edge (class 1).
    Stray,
}

/// What a slip at one end of a text would remove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trim {
    pub class: Class,
    pub end: End,
    /// The characters the slip added, as read.
    pub removed: String,
    /// The text without them.
    pub rest: String,
    /// The text alone is enough to offer `rest` as a suggestion. When false only the pixels (the
    /// pipeline's re-read) can: the glyph may be printed («١» is a digit, "I" a word), or the text
    /// may be a word cut in two (a detached final «ا», «ا لمبلغ»).
    pub suggest: bool,
    /// The text alone is enough to flag it: a lone «ا», «|» or «l» is never a word.
    pub sure: bool,
}

/// Glyphs a rule, a border or a speck reads as.
pub fn stray_glyph(c: char) -> bool {
    matches!(c, 'ا' | '١' | '۱' | '|' | '¦' | 'l' | 'I')
}

/// Stray glyphs that are also printed alone: the digit one, the English "I".
fn printed_alone(c: char) -> bool {
    matches!(c, '١' | '۱' | 'I')
}

/// Glyphs that are never part of a word: glued to one, they are still a slip.
fn never_in_a_word(c: char) -> bool {
    matches!(c, '|' | '¦')
}

/// Arabic letters that do not join the next one: a final «ا» after them stands apart in the ink
/// ("دينارا", "شهرا"), so a reader may read it as a word of its own.
fn non_joining(c: char) -> bool {
    matches!(c, 'ا' | 'أ' | 'إ' | 'آ' | 'د' | 'ذ' | 'ر' | 'ز' | 'و' | 'ؤ' | 'ة' | 'ء')
}

fn alnum_count(s: &str) -> usize {
    s.chars().filter(|c| c.is_alphanumeric()).count()
}

/// `text` without its first or last whitespace-separated token (spacing elsewhere kept).
fn without_token(text: &str, end: End) -> (String, String) {
    let t = text.trim();
    match end {
        End::End => match t.rfind(char::is_whitespace) {
            Some(i) => (t[i..].trim().to_string(), t[..i].trim_end().to_string()),
            None => (t.to_string(), String::new()),
        },
        End::Start => match t.find(char::is_whitespace) {
            Some(i) => (t[..i].to_string(), t[i..].trim_start().to_string()),
            None => (t.to_string(), String::new()),
        },
    }
}

/// A stray glyph at one end of `text`: a token of its own, or «|» glued to the edge word.
fn stray(text: &str, end: End) -> Option<Trim> {
    let t = text.trim();
    let (edge, rest) = without_token(t, end);
    let mut ch = edge.chars();
    if let (Some(c), None) = (ch.next(), ch.next())
        && stray_glyph(c)
        && alnum_count(&rest) >= 2
    {
        // The token next to it: is the «ا» a piece of that word, cut off by the reader?
        let (near, _) = without_token(&rest, if end == End::End { End::End } else { End::Start });
        let cut_word = c == 'ا'
            && match end {
                End::End => near.chars().last().is_some_and(non_joining),
                End::Start => near.starts_with('ل'),
            };
        let sure = !printed_alone(c);
        return Some(Trim { class: Class::Stray, end, removed: c.to_string(), rest, suggest: sure && !cut_word, sure });
    }
    // «|» glued to the edge word: "|اشتراك", "1,250.00|".
    let c = match end {
        End::Start => t.chars().next()?,
        End::End => t.chars().last()?,
    };
    if never_in_a_word(c) {
        let rest = match end {
            End::Start => t[c.len_utf8()..].trim_start(),
            End::End => t[..t.len() - c.len_utf8()].trim_end(),
        };
        if alnum_count(rest) >= 2 {
            return Some(Trim { class: Class::Stray, end, removed: c.to_string(), rest: rest.to_string(), suggest: true, sure: true });
        }
    }
    None
}

/// The slip at one end of `text`, if its text shows one (the logical end first: a border on the
/// side where a cell ends is the commonest).
pub fn edge_trim(text: &str) -> Option<Trim> {
    stray(text, End::End).or_else(|| stray(text, End::Start))
}

/// A slip worth a flag from the text alone.
fn text_only(text: &str) -> Option<Trim> {
    edge_trim(text).filter(|t| t.sure)
}

/// A reader's reading (not a text layer, not a hand edit).
fn ocr_cell(c: &Cell) -> bool {
    c.fix.is_none() && c.reads.first().is_some_and(|r| !r.reader.starts_with("text-layer"))
}

/// The pipeline already re-read this target and said so.
fn pipeline_flagged(doc: &Document, target: &str) -> bool {
    doc.flags.iter().any(|f| f.check == "pipeline" && f.reason.starts_with("pipe_span_") && f.cell.as_deref() == Some(target))
}

fn flag(t: &Trim, raw: &str) -> Flag {
    let f = match t.class {
        Class::Stray => Flag::new("text-spans", "tsp_stray").arg("glyph", &t.removed),
    };
    let f = f.arg("raw", raw).warn();
    if t.suggest { f.suggest(t.rest.clone()).arg("suggestion_text", &t.rest) } else { f }
}

impl Check for TextSpans {
    fn id(&self) -> &'static str {
        "text-spans"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        for t in &doc.tables {
            for r in &t.rows {
                for c in t.columns.iter().filter(|c| matches!(c.role, Role::Details | Role::Other)) {
                    let Some(cell) = r.cell(&c.key).filter(|x| ocr_cell(x)) else { continue };
                    let cref = CellRef::new(&t.id, &r.id, &c.key);
                    if pipeline_flagged(doc, &cref.to_string()) {
                        continue;
                    }
                    if let Some(tr) = text_only(&cell.raw) {
                        out.push(flag(&tr, &cell.raw).at(&cref).crop(cell.crop_ref.as_ref()));
                    }
                }
            }
        }
        // Words outside the tables, on pages read by OCR.
        let tables: Vec<(u32, [u32; 4])> = doc.blocks.iter().filter(|b| b.table.is_some()).filter_map(|b| Some((b.page, b.bbox?))).collect();
        for p in &doc.pages {
            if p.text_order.as_ref().is_some_and(|o| !o.fallback_ocr) {
                continue;
            }
            for (i, w) in p.words.iter().enumerate() {
                let [x, y, ww, hh] = w.bbox;
                let (cx, cy) = (x + ww / 2, y + hh / 2);
                if w.fix.is_some() || tables.iter().any(|(pg, b)| *pg == p.i && cx >= b[0] && cx < b[0] + b[2] && cy >= b[1] && cy < b[1] + b[3]) {
                    continue;
                }
                let tref = format!("word/{}/{i}", p.i);
                if pipeline_flagged(doc, &tref) {
                    continue;
                }
                let crop = CropRef { page: p.i, bbox: w.bbox, sha256: None };
                // A word of its own: «ا» alone is never one (where the line was cut is not known
                // here, so nothing is suggested).
                if w.text == "ا" {
                    out.push(Flag::new("text-spans", "tsp_stray").arg("glyph", "ا").arg("raw", &w.text).on_table(&tref).crop(Some(&crop)).warn());
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
