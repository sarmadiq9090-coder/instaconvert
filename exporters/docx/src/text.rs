//! Text pages in Word: what each block becomes, from the page layout.
//!
//! - A paragraph block is one Word paragraph: its printed lines are joined with a space, never
//!   with a hard line break. Letterheads, reference lines, signatures and footers keep their
//!   lines (each printed line is a line of its own there).
//! - Headings: the block the reader called a heading, and a one-line block whose words are
//!   clearly taller than the body text (word boxes, else the block's line height). With no
//!   size to go by, a short line with no closing punctuation, set apart by a wider gap above
//!   than below, before body text. Levels follow the sizes (largest = level 1).
//! - Lists: lines that start with a bullet or a number marker, when at least two items share
//!   the marker kind (in the block, or the next or previous block). Lines with no marker after
//!   an item continue it.
//!
//! Text is never changed here: markers, numbers and words stay as read.

use model::{Block, BlockKind, Document};
use ooxml::{Line, Mark, Piece, line_text};

/// The kind of list marker, so items of one list are told from another's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// A bullet glyph.
    Bullet(char),
    /// A number or letter, with its delimiter (`.`, `)`, `-`, or `(` for "(1)").
    Number(char),
}

/// Bullet glyphs; `-`, `–`, `—`, `*` count only when a space follows.
const BULLETS: &[char] = &['•', '◦', '▪', '▫', '■', '□', '●', '○', '‣', '⁃', '·', '➢', '►', '-', '–', '—', '*'];

fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}')
}

/// The list marker a line starts with, and its length in bytes with the spaces after it.
pub fn marker(line: &str) -> Option<(Family, usize)> {
    let lead = line.len() - line.trim_start().len();
    let s = &line[lead..];
    let mut it = s.char_indices();
    let (_, c0) = it.next()?;
    let spaced = |at: usize| {
        let rest = &s[at..];
        let n = rest.len() - rest.trim_start().len();
        (n > 0 && !rest.trim().is_empty()).then_some(lead + at + n)
    };
    if BULLETS.contains(&c0) {
        let at = c0.len_utf8();
        let rest = &s[at..];
        let glued = !matches!(c0, '-' | '–' | '—' | '*') && rest.chars().next().is_some_and(char::is_alphanumeric);
        return if glued { Some((Family::Bullet(c0), lead + at)) } else { spaced(at).map(|n| (Family::Bullet(c0), n)) };
    }
    // "(1)", "(أ)"
    if c0 == '(' {
        let close = s.find(')')?;
        let inner = &s[1..close];
        let ok = ((1..=3).contains(&inner.chars().count()) && inner.chars().all(is_digit)) || one_letter(inner);
        return if ok { spaced(close + 1).map(|n| (Family::Number('('), n)) } else { None };
    }
    // "1.", "12)", "١-", "a)", "ب-"
    let head: String = s.chars().take_while(|c| is_digit(*c)).collect();
    let (body, digits) = if head.is_empty() { (s.chars().next().map(String::from)?, false) } else { (head, true) };
    let at = body.len();
    let delim = s[at..].chars().next()?;
    let ok = if digits { body.chars().count() <= 3 && matches!(delim, '.' | ')' | '-') } else { one_letter(&body) && matches!(delim, ')' | '-') };
    if ok { spaced(at + delim.len_utf8()).map(|n| (Family::Number(delim), n)) } else { None }
}

fn one_letter(s: &str) -> bool {
    let mut c = s.chars();
    matches!((c.next(), c.next()), (Some(a), None) if a.is_alphabetic())
}

/// One Word paragraph of a body block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Para {
    Text(Line),
    /// A list item; `marker` is the byte length of its marker (with the spaces after it) at
    /// the start of the line's text.
    Item {
        family: Family,
        line: Line,
        marker: usize,
    },
}

/// What a block becomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shape {
    /// Each printed line its own paragraph (letterhead, reference lines, signature, footer,
    /// images, stamps, tables).
    Lines,
    /// A heading of this level (1 = largest), its lines joined.
    Heading(u8, Line),
    /// Body text: paragraphs and list items.
    Body(Vec<Para>),
}

/// The printed lines as one line: joined by one space, never a line break.
pub fn join(lines: &[Line]) -> Line {
    let mut out: Line = Vec::new();
    for line in lines.iter().filter(|l| !line_text(l).trim().is_empty()) {
        let mut line = line.clone();
        if !out.is_empty() {
            if let Some(p) = out.last_mut().filter(|p| p.mark == Mark::Plain) {
                p.text.truncate(p.text.trim_end().len());
            }
            if let Some(p) = line.first_mut().filter(|p| p.mark == Mark::Plain) {
                p.text = p.text.trim_start().to_string();
            }
            match out.last_mut() {
                Some(p) if p.mark == Mark::Plain => p.text.push(' '),
                _ => out.push(Piece { text: " ".into(), mark: Mark::Plain, original: None, flag: None }),
            }
        }
        for p in line {
            match out.last_mut() {
                Some(last) if last.mark == Mark::Plain && p.mark == Mark::Plain => last.text.push_str(&p.text),
                _ => out.push(p),
            }
        }
    }
    out
}

/// The text height of a block, in pixels: its words' median box height, else its line height.
fn text_size(doc: &Document, b: &Block, nlines: usize) -> Option<u32> {
    let bb = b.bbox?;
    let inside = |w: [u32; 4]| {
        let (cx, cy) = (u64::from(w[0]) * 2 + u64::from(w[2]), u64::from(w[1]) * 2 + u64::from(w[3]));
        let (x, y, r, btm) = (u64::from(bb[0]) * 2, u64::from(bb[1]) * 2, u64::from(bb[0] + bb[2]) * 2, u64::from(bb[1] + bb[3]) * 2);
        cx >= x && cx < r && cy >= y && cy < btm
    };
    let mut hs: Vec<u32> = doc.pages.iter().filter(|p| p.i == b.page).flat_map(|p| &p.words).filter(|w| inside(w.bbox)).map(|w| w.bbox[3]).collect();
    if hs.is_empty() {
        let n = u32::try_from(nlines.max(1)).unwrap_or(u32::MAX);
        return (bb[3] > 0).then(|| bb[3] / n);
    }
    hs.sort_unstable();
    Some(hs[hs.len() / 2])
}

/// Sentence-closing punctuation: a line that ends with one is not a heading.
fn closes_sentence(s: &str) -> bool {
    s.trim_end().chars().last().is_some_and(|c| matches!(c, '.' | '،' | ',' | ';' | '؛' | '!' | '?' | '؟' | '…'))
}

/// A line short and wordy enough to be a heading.
fn heading_like(s: &str) -> bool {
    let t = s.trim();
    let letters = t.chars().filter(|c| c.is_alphabetic()).count();
    let other = t.chars().filter(|c| !c.is_whitespace() && !c.is_alphabetic()).count();
    let words = t.split_whitespace().count();
    (1..=12).contains(&words) && letters > 0 && letters >= other && !closes_sentence(t)
}

fn is_body(b: &Block) -> bool {
    b.kind == BlockKind::Paragraph
}

/// Taller than body text by this factor (in tenths) makes a heading.
const HEADING_RATIO: u32 = 13;

/// The shape of every block, by index in `Document::blocks`; `lines` from `ooxml::block_lines`.
pub fn shapes(doc: &Document, lines: &[Vec<Line>]) -> Vec<Shape> {
    let blocks = &doc.blocks;
    let text = |i: usize| lines.get(i).map(|ls| ls.iter().map(|l| line_text(l)).filter(|l| !l.trim().is_empty()).collect::<Vec<_>>()).unwrap_or_default();
    let sizes: Vec<Option<u32>> = blocks.iter().enumerate().map(|(i, b)| text_size(doc, b, text(i).len())).collect();
    // Body size: multi-line paragraphs, else every paragraph.
    let body: Option<u32> = {
        let pick = |multi: bool| {
            let mut v: Vec<u32> = (0..blocks.len()).filter(|&i| is_body(&blocks[i]) && (!multi || text(i).len() >= 2)).filter_map(|i| sizes[i]).collect();
            v.sort_unstable();
            v.get(v.len() / 2).copied()
        };
        pick(true).or_else(|| pick(false))
    };
    let taller = |i: usize| matches!((sizes[i], body), (Some(s), Some(b)) if b > 0 && s * 10 >= b * HEADING_RATIO);
    // Gap heuristic: set apart above more than below, followed by body text on the same page.
    let gap_heading = |i: usize| {
        let (Some(bb), Some(prev), Some(next)) = (blocks[i].bbox, i.checked_sub(1).and_then(|j| blocks.get(j)), blocks.get(i + 1)) else { return false };
        let (Some(pb), Some(nb)) = (prev.bbox, next.bbox) else { return false };
        if prev.page != blocks[i].page || next.page != blocks[i].page || !is_body(next) || prev.kind == BlockKind::Table {
            return false;
        }
        let lh = sizes[i].or(body).unwrap_or(bb[3]).max(1);
        let above = bb[1].saturating_sub(pb[1] + pb[3]);
        let below = nb[1].saturating_sub(bb[1] + bb[3]);
        let widest = blocks.iter().filter(|b| b.page == blocks[i].page && is_body(b)).filter_map(|b| b.bbox).map(|b| b[2]).max().unwrap_or(bb[2]);
        above * 10 >= lh * 15
            && above > below * 3 / 2
            && bb[2] * 3 <= widest * 2
            && text(i).first().is_some_and(|l| l.split_whitespace().count() <= 8 && marker(l).is_none())
    };
    // Heading candidates and their sizes.
    let mut heading: Vec<Option<Option<u32>>> = vec![None; blocks.len()];
    for (i, b) in blocks.iter().enumerate() {
        let t = text(i);
        let one_line = t.len() == 1 && heading_like(&t[0]);
        heading[i] = match b.kind {
            BlockKind::Heading => Some(sizes[i].filter(|_| taller(i))),
            BlockKind::Paragraph if one_line && taller(i) => Some(sizes[i]),
            BlockKind::Paragraph if one_line && !taller(i) && gap_heading(i) => Some(None),
            _ => None,
        };
    }
    // Levels: distinct sizes (within 10%), largest first; no size = one level below the sized ones.
    let mut levels: Vec<u32> = heading.iter().flatten().flatten().copied().collect();
    levels.sort_unstable_by(|a, b| b.cmp(a));
    let mut ranks: Vec<u32> = Vec::new();
    for s in levels {
        if ranks.last().is_none_or(|&r| s * 10 < r * 9) {
            ranks.push(s);
        }
    }
    let level_of = |size: Option<u32>| -> u8 {
        let n = match size {
            Some(s) => ranks.iter().position(|&r| s * 10 >= r * 9).unwrap_or(ranks.len()) + 1,
            None => ranks.len() + 1,
        };
        u8::try_from(n.clamp(1, 3)).unwrap_or(3)
    };
    // The marker family of a body block's first and last item, for one-line items.
    let first_family = |i: usize| blocks.get(i).filter(|b| is_body(b)).and_then(|_| text(i).first().and_then(|l| marker(l)).map(|m| m.0));
    let last_family = |i: usize| blocks.get(i).filter(|b| is_body(b)).and_then(|_| text(i).iter().rev().find_map(|l| marker(l)).map(|m| m.0));
    blocks
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let ls: Vec<Line> = lines.get(i).cloned().unwrap_or_default().into_iter().filter(|l| !line_text(l).trim().is_empty()).collect();
            if let Some(size) = heading[i] {
                return Shape::Heading(level_of(size), join(&ls));
            }
            if !is_body(b) {
                return Shape::Lines;
            }
            let fams: Vec<Option<Family>> = ls.iter().map(|l| marker(&line_text(l)).map(|m| m.0)).collect();
            let shared = fams.iter().flatten().any(|f| fams.iter().flatten().filter(|g| *g == f).count() >= 2);
            let neighbour = |f: Family| i.checked_sub(1).and_then(last_family) == Some(f) || first_family(i + 1) == Some(f);
            let list = shared || fams.first().copied().flatten().is_some_and(neighbour);
            if !list {
                return Shape::Body(vec![Para::Text(join(&ls))]);
            }
            let mut out: Vec<Para> = Vec::new();
            let mut lead: Vec<Line> = Vec::new();
            let mut item: Option<(Family, Vec<Line>)> = None;
            let flush = |item: &mut Option<(Family, Vec<Line>)>, out: &mut Vec<Para>| {
                if let Some((family, ls)) = item.take() {
                    let line = join(&ls);
                    let m = marker(&line_text(&line)).map_or(0, |m| m.1);
                    out.push(Para::Item { family, line, marker: m });
                }
            };
            for (l, f) in ls.into_iter().zip(fams) {
                match f {
                    Some(f) => {
                        flush(&mut item, &mut out);
                        if !lead.is_empty() {
                            out.push(Para::Text(join(&std::mem::take(&mut lead))));
                        }
                        item = Some((f, vec![l]));
                    }
                    None => match item.as_mut() {
                        Some((_, ls)) => ls.push(l),
                        None => lead.push(l),
                    },
                }
            }
            flush(&mut item, &mut out);
            if !lead.is_empty() {
                out.push(Para::Text(join(&lead)));
            }
            Shape::Body(out)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers() {
        let fam = |s: &str| marker(s).map(|m| m.0);
        assert_eq!(fam("• بند أول"), Some(Family::Bullet('•')));
        assert_eq!(fam("•item"), Some(Family::Bullet('•')));
        assert_eq!(fam("- item"), Some(Family::Bullet('-')));
        assert_eq!(fam("1. First"), Some(Family::Number('.')));
        assert_eq!(fam("١- البند"), Some(Family::Number('-')));
        assert_eq!(fam("(2) Second"), Some(Family::Number('(')));
        assert_eq!(fam("أ) الفقرة"), Some(Family::Number(')')));
        assert_eq!(marker("  2) x"), Some((Family::Number(')'), 5)));
        // Not markers: negative numbers, years, ranges, dates, initials, a bare marker.
        for s in ["-125,000", "2026. The year", "10-15 days", "15/3/2026", "A. Smith", "1.", "—", "*bold*", "1.5 kg"] {
            assert_eq!(fam(s), None, "{s}");
        }
    }

    fn line(s: &str) -> Line {
        vec![Piece { text: s.into(), mark: Mark::Plain, original: None, flag: None }]
    }

    #[test]
    fn join_never_breaks_and_keeps_marks() {
        let fixed = Piece { text: "160".into(), mark: Mark::Fixed, original: Some("150".into()), flag: None };
        let j = join(&[
            line("نود إعلامكم بأن  "),
            vec![fixed.clone(), Piece { text: " دينار".into(), mark: Mark::Plain, original: None, flag: None }],
            line("  فقط"),
        ]);
        assert_eq!(line_text(&j), "نود إعلامكم بأن 160 دينار فقط");
        assert_eq!(j.iter().filter(|p| p.mark == Mark::Fixed).count(), 1);
        assert!(!line_text(&j).contains('\n'));
        assert!(join(&[line(""), line("  ")]).is_empty());
    }
}
