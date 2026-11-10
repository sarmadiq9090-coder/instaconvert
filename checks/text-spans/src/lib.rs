//! OCR text-span slips, the error classes the training session found on real pages (H1-T gateB):
//! 1. a stray «ا», «١», «|», «l» or «I» read at the start or the end of a span: a ruling line, a
//!    cell border or a speck the reader took for a letter;
//! 2. extra characters after a complete number or word: "فقط..", "Total'", "250,000ـ", "دينار ~";
//! 3. dropped spaces in English: "Totalamount", "USD1,250.00", "Date:12/03/2025" ([`joined`]).
//!
//! Pure: flags with the text as it would read without the slip, never a change (only
//! `model::apply_decision` writes a fix, and it keeps the original). On OCR'd text only: a text
//! layer has the characters as typed. The pipeline re-reads such spans with the edge trimmed and
//! raises `pipe_span_*` when the pixels agree; this check covers what the text alone shows, so a
//! span the pipeline already flagged is left to it.
//!
//! The text analysis ([`edge_trim`]) is shared with the pipeline's re-read.

pub mod joined;

use linkme::distributed_slice;
use model::{CHECKS, Cell, CellRef, Check, CropRef, Document, Flag, Reason, Role};

pub struct TextSpans;

#[distributed_slice(CHECKS)]
static TEXT_SPANS: &dyn Check = &TextSpans;

static REASONS: &[Reason] = &[
    Reason {
        key: "tsp_stray",
        ar: "«{glyph}» عند طرف النص «{raw}» يبدو علامة زائدة قرأها القارئ (خطًّا أو حدّ خلية)؛ قارنه بالأصل",
        en: "“{glyph}” at the edge of “{raw}” looks like a stray mark the reader picked up (a rule or a cell border); compare it with the original",
    },
    Reason {
        key: "tsp_tail",
        ar: "بعد «{core}» في «{raw}» رموز زائدة «{tail}» لا تُكتب هكذا؛ قارنه بالأصل",
        en: "“{raw}” has extra characters “{tail}” after “{core}” that are not written that way; compare it with the original",
    },
    Reason {
        key: "tsp_joined",
        ar: "قد تكون مسافات سقطت عند القراءة في «{raw}»، ولعله «{alt}»؛ قارنه بالأصل",
        en: "Spaces may have been lost in reading “{raw}”; it may be “{alt}”; compare it with the original",
    },
];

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
    /// Extra characters after the last complete number or word (class 2).
    Tail,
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
    /// The text alone is enough to flag it: a lone «ا», «|» or «l» is never a word, nor is
    /// "‘~" a way to end one.
    pub sure: bool,
    /// For a tail: the number or word it follows (else empty).
    pub core: String,
}

/// Glyphs a rule, a border or a speck reads as.
pub fn stray_glyph(c: char) -> bool {
    matches!(c, 'ا' | '١' | '۱' | '|' | '¦' | 'l' | 'I')
}

/// Stray glyphs that are also printed alone in `text`: the digit one, the English "I" in English
/// (in Arabic text a lone Latin "I" is a stroke).
fn printed_alone(c: char, text: &str) -> bool {
    matches!(c, '١' | '۱') || (c == 'I' && !has_arabic(text))
}

fn has_arabic(s: &str) -> bool {
    s.chars().any(|c| ('\u{0621}'..='\u{064A}').contains(&c) || ('\u{0671}'..='\u{06D3}').contains(&c))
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
        // The token next to it: is the «ا» a piece of that word cut off by the reader, or a digit
        // one («١») of the number beside it?
        let (near, _) = without_token(&rest, if end == End::End { End::End } else { End::Start });
        let cut_word = c == 'ا'
            && match end {
                End::End => near.chars().last().is_some_and(|x| non_joining(x) || is_digit(x)),
                End::Start => near.starts_with('ل') || near.starts_with(is_digit),
            };
        let sure = !printed_alone(c, &rest);
        return Some(Trim { class: Class::Stray, end, removed: c.to_string(), rest, suggest: sure && !cut_word, sure, core: String::new() });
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
            return Some(Trim { class: Class::Stray, end, removed: c.to_string(), rest: rest.to_string(), suggest: true, sure: true, core: String::new() });
        }
    }
    None
}

/// Punctuation-like characters a reader adds after a token.
fn tail_char(c: char) -> bool {
    matches!(
        c,
        '.' | ','
            | '،'
            | ':'
            | ';'
            | '؛'
            | '\''
            | '"'
            | '`'
            | '~'
            | '_'
            | '-'
            | '|'
            | '¦'
            | 'ـ'
            | '^'
            | '*'
            | '!'
            | '?'
            | '؟'
            | '٫'
            | '٬'
            | '’'
            | '‘'
            | '´'
            | '·'
    )
}

/// Characters that never end `core` as typed (a closing quote needs its opening one; "clients'"
/// is a plural's possessive).
fn never_at_the_end(c: char, core: &str, glued: bool, text: &str) -> bool {
    let possessive = glued && core.ends_with(['s', 'S']);
    match c {
        '"' => text.matches('"').count() % 2 == 1,
        '’' => !text.contains('‘') && !possessive,
        '\'' => text.matches('\'').count() % 2 == 1 && !possessive,
        _ => matches!(c, '`' | '~' | '_' | '|' | '¦' | 'ـ' | '^' | '‘' | '´' | '·' | '٫' | '٬'),
    }
}

/// Endings that are punctuation as typed, two characters or more (an abbreviation's point and the
/// mark after it: "Ltd.,", "No.:").
const TYPED: [&str; 10] = ["...", "…", "!!", "؟؟", "?!", "!?", ".”", ".,", ".:", ".;"];

/// A row of dots, dashes or underscores: a leader or a blank to fill in on a form.
fn leader(tail: &str) -> bool {
    tail.chars().count() >= 3 && ['.', '_', '-'].iter().any(|&c| tail.chars().all(|x| x == c))
}

fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}')
}

/// A whole number as printed: digits and separators, ending with a digit.
fn whole_number(s: &str) -> bool {
    s.chars().last().is_some_and(is_digit)
        && s.chars().any(is_digit)
        && s.chars().all(|c| is_digit(c) || matches!(c, ',' | '.' | '/' | '-' | '٫' | '٬' | '(' | '+'))
}

/// A whole word: two letters or more, ending with a letter (marks and tatweel are not letters).
fn whole_word(s: &str) -> bool {
    s.chars().filter(|c| c.is_alphabetic()).count() >= 2 && s.chars().last().is_some_and(|c| c.is_alphabetic() && c != 'ـ')
}

/// Extra characters after the last complete number or word: glued to it ("فقط..", "250,000ـ") or
/// a token of their own ("دينار ~"). One typed punctuation mark ("." "،" ":" "-") is how text ends,
/// never a slip: only characters that never end a word, or two marks no one types, are.
fn tail(text: &str) -> Option<Trim> {
    let t = text.trim();
    let (last, before) = without_token(t, End::End);
    let core_len = last.trim_end_matches(tail_char).len();
    let (core, tail) = last.split_at(core_len);
    if tail.is_empty() {
        return None;
    }
    // A token of its own: what came before must be a whole word or number.
    let glued = !core.is_empty();
    let (core, rest) = if core.is_empty() {
        let (prev, _) = without_token(&before, End::End);
        (prev, before.clone())
    } else {
        (core.to_string(), format!("{before} {core}").trim().to_string())
    };
    let after_number = whole_number(&core);
    if !(after_number || whole_word(&core)) || alnum_count(&rest) < 2 {
        return None;
    }
    let odd = tail.chars().any(|c| never_at_the_end(c, &core, glued, t)) || (tail.chars().count() >= 2 && !TYPED.contains(&tail));
    if !odd || leader(tail) {
        return None;
    }
    // A mark after a number may be a lost digit or separator ("250,000ـ" for "250,000.5"), and a
    // tatweel the end of a letter: the text alone does not say what was printed.
    let suggest = !after_number && !tail.contains(['ـ', '٫', '٬']);
    Some(Trim { class: Class::Tail, end: End::End, removed: tail.to_string(), rest, suggest, sure: true, core })
}

/// The slip at one end of `text`, if its text shows one (the logical end first: a border on the
/// side where a cell ends is the commonest).
pub fn edge_trim(text: &str) -> Option<Trim> {
    stray(text, End::End).or_else(|| tail(text)).or_else(|| stray(text, End::Start))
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
        Class::Tail => Flag::new("text-spans", "tsp_tail").arg("tail", &t.removed).arg("core", &t.core),
    };
    let f = f.arg("raw", raw).warn();
    if t.suggest { f.suggest(t.rest.clone()).arg("suggestion_text", &t.rest) } else { f }
}

/// Spaces put back: the text as it would read with them is the suggestion.
fn joined_flag(raw: &str, alt: &str) -> Flag {
    Flag::new("text-spans", "tsp_joined").arg("raw", raw).arg("alt", alt).suggest(alt).arg("suggestion_text", alt).warn()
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
                    if let Some(alt) = joined::split_text(&cell.raw) {
                        out.push(joined_flag(&cell.raw, &alt).at(&cref).crop(cell.crop_ref.as_ref()));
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
                } else if let Some(tr) = tail(&w.text).filter(|t| !t.core.is_empty() && t.rest == t.core) {
                    // Glued to this word (a tail that is a word of its own has nothing to suggest).
                    out.push(flag(&tr, &w.text).on_table(&tref).crop(Some(&crop)));
                }
                if let Some(alt) = joined::split_joined(&w.text) {
                    out.push(joined_flag(&w.text, &alt).on_table(&tref).crop(Some(&crop)));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
