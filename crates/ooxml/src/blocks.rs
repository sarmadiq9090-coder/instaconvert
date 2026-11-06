//! A block's text as the exporters write it: each printed line in pieces, with the fixes the
//! user made to its words applied and marked, so a file shows what Review showed.
//!
//! The matching is the Review screen's (`blockWords` and `marked` in
//! `ui/features/review/review.js`), and must stay the same. A word belongs to the first block of
//! its page that holds its box's centre. It is then matched to a whole token of the block's text
//! by its own text AND its occurrence: the k-th "150" on the scan, in reading order, is the k-th
//! "150" token. Never by position alone, never by substring. A fix with no such token is added
//! at the end of the block, so it is never lost.

use std::collections::{HashMap, HashSet};

use model::{Block, BlockKind, Document, Target, Word};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Plain,
    /// The text is the user's fix; `Piece::original` has the word as read.
    Fixed,
    /// The word has an open flag (`Piece::flag`).
    Open,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub text: String,
    pub mark: Mark,
    /// The word as read, when a fix replaced it.
    pub original: Option<String>,
    /// Index in `Document::flags` of the open flag on this word.
    pub flag: Option<usize>,
}

impl Piece {
    fn plain(text: &str) -> Self {
        Self { text: text.to_string(), mark: Mark::Plain, original: None, flag: None }
    }
}

/// One printed line.
pub type Line = Vec<Piece>;

/// The text of a line, whatever is marked in it.
pub fn line_text(line: &[Piece]) -> String {
    line.iter().map(|p| p.text.as_str()).collect()
}

/// The lines of every block, by block index in `Document::blocks`.
pub fn block_lines(doc: &Document) -> Vec<Vec<Line>> {
    let mut open: HashMap<(u32, usize), usize> = HashMap::new();
    for (i, f) in doc.flags.iter().enumerate() {
        if f.is_open()
            && let Some(Target::Word(p, w)) = f.target()
        {
            open.entry((p, w)).or_insert(i);
        }
    }
    let wants = |p: u32, i: usize, w: &Word| w.fix.is_some() || open.contains_key(&(p, i));
    let pages: HashMap<u32, &[Word]> =
        doc.pages.iter().filter(|p| p.words.iter().enumerate().any(|(i, w)| wants(p.i, i, w))).map(|p| (p.i, p.words.as_slice())).collect();
    let mut claimed: HashSet<(u32, usize)> = HashSet::new();
    doc.blocks
        .iter()
        .map(|b| {
            let Some((words, bbox)) = pages.get(&b.page).copied().zip(text_box(b)) else { return plain_lines(&b.text) };
            let own: Vec<usize> = (0..words.len()).filter(|&i| holds(bbox, words[i].bbox) && claimed.insert((b.page, i))).collect();
            lines_of(&b.text, b.page, words, &own, &open)
        })
        .collect()
}

/// The box of a block that holds words (stamps, images and tables hold none).
fn text_box(b: &Block) -> Option<[u32; 4]> {
    b.bbox.filter(|_| !matches!(b.kind, BlockKind::Stamp | BlockKind::Image | BlockKind::Table))
}

fn holds(b: [u32; 4], w: [u32; 4]) -> bool {
    let (b, w) = (b.map(u64::from), w.map(u64::from));
    let (cx, cy) = (2 * w[0] + w[2], 2 * w[1] + w[3]);
    cx >= 2 * b[0] && cx < 2 * (b[0] + b[2]) && cy >= 2 * b[1] && cy < 2 * (b[1] + b[3])
}

fn plain_lines(text: &str) -> Vec<Line> {
    text.split('\n').map(|l| vec![Piece::plain(l.trim_end_matches('\r'))]).collect()
}

/// Block words in reading order on the scan: line by line, top to bottom, then right to left in
/// an RTL block and left to right in an LTR one. A word joins a line while its centre is within
/// half a height of the line's first word.
fn reading_order(own: &[usize], words: &[Word], rtl: bool) -> Vec<usize> {
    let cy = |i: usize| 2 * u64::from(words[i].bbox[1]) + u64::from(words[i].bbox[3]);
    let h = |i: usize| u64::from(words[i].bbox[3]);
    let mut by_y = own.to_vec();
    by_y.sort_by_key(|&i| cy(i));
    let mut out = Vec::with_capacity(by_y.len());
    let mut line: Vec<usize> = Vec::new();
    for i in by_y {
        if line.first().is_some_and(|&a| cy(i) - cy(a) >= h(a).min(h(i))) {
            flush(&mut line, words, rtl, &mut out);
        }
        line.push(i);
    }
    flush(&mut line, words, rtl, &mut out);
    out
}

fn flush(line: &mut Vec<usize>, words: &[Word], rtl: bool, out: &mut Vec<usize>) {
    line.sort_by_key(|&i| words[i].bbox[0]);
    if rtl {
        line.reverse();
    }
    out.append(line);
}

fn lines_of(text: &str, page: u32, words: &[Word], own: &[usize], open: &HashMap<(u32, usize), usize>) -> Vec<Line> {
    let rtl = crate::first_strong_rtl(text).unwrap_or(true);
    // The words worth marking, by text and occurrence in reading order.
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut want: HashMap<(&str, usize), usize> = HashMap::new();
    for i in reading_order(own, words, rtl) {
        let w = &words[i];
        let k = seen.entry(w.text.as_str()).or_default();
        if w.fix.is_some() || open.contains_key(&(page, i)) {
            want.insert((w.text.as_str(), *k), i);
        }
        *k += 1;
    }
    let piece = |i: usize| {
        let w = &words[i];
        let flag = open.get(&(page, i)).copied();
        let mark = if flag.is_some() {
            Mark::Open
        } else if w.fix.is_some() {
            Mark::Fixed
        } else {
            Mark::Plain
        };
        let shown = w.fix.as_ref().map_or(w.text.as_str(), |f| f.raw.as_str());
        Piece { text: shown.to_string(), mark, original: w.fix.as_ref().map(|f| f.original.clone()), flag }
    };
    let mut tokens: HashMap<&str, usize> = HashMap::new();
    let mut used: HashSet<usize> = HashSet::new();
    let mut out: Vec<Line> = Vec::new();
    for raw in text.split('\n') {
        let mut line: Line = Vec::new();
        for tok in tokens_of(raw.trim_end_matches('\r')) {
            let hit = if tok.chars().all(char::is_whitespace) {
                None
            } else {
                let k = tokens.entry(tok).or_default();
                let hit = want.get(&(tok, *k)).copied();
                *k += 1;
                hit
            };
            match hit {
                Some(i) => {
                    used.insert(i);
                    line.push(piece(i));
                }
                None => match line.last_mut() {
                    Some(p) if p.mark == Mark::Plain => p.text.push_str(tok),
                    _ => line.push(Piece::plain(tok)),
                },
            }
        }
        out.push(line);
    }
    // Reading order, so the result does not depend on the map's order.
    let mut rest: Vec<usize> = want.values().copied().filter(|i| !used.contains(i) && words[*i].fix.is_some()).collect();
    rest.sort_unstable();
    if let Some(last) = out.last_mut() {
        for i in rest {
            last.push(Piece::plain(" "));
            last.push(piece(i));
        }
    }
    out
}

/// A line cut into runs of whitespace and of everything else, in order.
fn tokens_of(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut space = None;
    for (i, c) in s.char_indices() {
        let is = c.is_whitespace();
        if space.is_some_and(|sp| sp != is) {
            out.push(&s[start..i]);
            start = i;
        }
        space = Some(is);
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::doc;
    use model::{BlockAlign, Page, Value};

    fn word(t: &str, x: u32, y: u32) -> Word {
        Word { text: t.into(), bbox: [x, y, 40, 20], fix: None }
    }

    fn letter(text: &str, words: Vec<Word>) -> Document {
        let mut d = doc(vec![]);
        d.blocks = vec![Block {
            page: 0,
            kind: BlockKind::Paragraph,
            text: text.into(),
            bbox: Some([0, 0, 500, 200]),
            align: BlockAlign::Start,
            table: None,
            crop_ref: None,
        }];
        d.pages = vec![Page { i: 0, dpi: 150, width: 500, height: 200, words, ..Default::default() }];
        d
    }

    fn edit(d: &mut Document, i: usize, raw: &str) {
        model::user_edit(d, &format!("word/0/{i}"), raw.into(), Value::Text { s: raw.into() }).unwrap();
    }

    fn texts(d: &Document) -> Vec<String> {
        block_lines(d)[0].iter().map(|l| line_text(l)).collect()
    }

    /// RTL: on the scan the first of two equal words is the right-hand one. The fix goes to the
    /// token the user saw it on, not to the first equal text.
    #[test]
    fn the_right_occurrence_is_fixed() {
        let mut d =
            letter("المبلغ 150 ثم 150 فقط", vec![word("المبلغ", 400, 0), word("150", 300, 0), word("ثم", 200, 0), word("150", 100, 0), word("فقط", 0, 0)]);
        edit(&mut d, 3, "160");
        assert_eq!(texts(&d), ["المبلغ 150 ثم 160 فقط"]);
        let line = &block_lines(&d)[0][0];
        let fixed: Vec<_> = line.iter().filter(|p| p.mark == Mark::Fixed).collect();
        assert_eq!(fixed.len(), 1);
        assert_eq!((fixed[0].text.as_str(), fixed[0].original.as_deref()), ("160", Some("150")));
    }

    /// A substring never matches: "15" in "150" stays, and each line keeps its breaks.
    #[test]
    fn only_whole_tokens_on_their_own_lines() {
        let mut d = letter("Paid 150\nDue  15", vec![word("Paid", 0, 0), word("150", 50, 0), word("Due", 0, 40), word("15", 50, 40)]);
        edit(&mut d, 3, "16");
        assert_eq!(texts(&d), ["Paid 150", "Due  16"]);
    }

    /// A fix whose word is not a token of the text is added at the end, never lost.
    #[test]
    fn a_fix_with_no_token_is_added_at_the_end() {
        let mut d = letter("Paid in full", vec![word("Paid", 0, 0), word("ful1", 50, 0)]);
        edit(&mut d, 1, "full");
        let lines = block_lines(&d);
        assert_eq!(line_text(&lines[0][0]), "Paid in full full");
        assert_eq!(lines[0][0].last().unwrap().original.as_deref(), Some("ful1"));
    }

    /// A word outside every text block changes nothing in them.
    #[test]
    fn a_word_outside_the_block_changes_nothing() {
        let mut d = letter("Paid 150", vec![word("150", 50, 300)]);
        d.pages[0].words.push(word("150", 50, 0));
        edit(&mut d, 0, "160");
        assert_eq!(texts(&d), ["Paid 150"]);
        assert!(block_lines(&d)[0][0].iter().all(|p| p.mark == Mark::Plain));
    }

    /// An open flag on a word marks it; undoing a fix restores the text as read.
    #[test]
    fn open_flags_and_undo() {
        let mut d = letter("Paid 150", vec![word("Paid", 0, 0), word("150", 50, 0)]);
        let mut f = model::Flag::new("pipeline", "pipe_text_unclear");
        f.id = "f0".into();
        f.cell = Some("word/0/1".into());
        d.flags.push(f);
        let line = &block_lines(&d)[0][0];
        assert_eq!(line.last().unwrap().mark, Mark::Open);
        assert_eq!(line.last().unwrap().flag, Some(0));
        edit(&mut d, 0, "Payd");
        assert_eq!(texts(&d), ["Payd 150"]);
        let id = d.flags.iter().find(|f| f.check == "user").unwrap().id.clone();
        model::apply_decision(&mut d, &id, model::Decision::Reopen).unwrap();
        assert_eq!(texts(&d), ["Paid 150"]);
    }

    /// With no fix the text stays exactly as read, spaces and all.
    #[test]
    fn nothing_to_mark_keeps_the_text() {
        let d = letter("Paid  150\r\nDue", vec![word("Paid", 0, 0)]);
        assert_eq!(texts(&d), ["Paid  150", "Due"]);
    }
}
