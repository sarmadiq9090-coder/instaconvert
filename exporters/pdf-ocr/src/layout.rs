//! Where each invisible run goes. Input: a text and the box it was read from (PDF
//! points). Output: runs of one font and one direction, each with its own x position and
//! horizontal scale, in visual (left-to-right) order.

use ooxml::{first_strong_rtl, is_arabic};

use crate::{Face, Fonts};

/// How the text relates to its box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// The box is exactly the word (OCR token / text-layer word): stretch to fill it.
    Exact,
    /// The box is a whole cell: natural width, aligned to the start of the text's direction.
    Cell,
    /// A cell holding a number: aligned to the end (right).
    CellEnd,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub text: String,
    pub face: Face,
    pub rtl: bool,
    /// Left edge and baseline, PDF points from the top-left corner.
    pub x: f32,
    pub baseline: f32,
    pub size: f32,
    pub scale_x: f32,
}

/// Same space set as numparse/tafket.
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\u{00A0}' | '\u{2009}' | '\u{202F}' | '\t' | '\r' | '\n')
}

/// Arabic-block characters (letters, Arabic-Indic digits, ٫ ٬ ،) use the Arabic font.
fn arabic_block(c: char) -> bool {
    matches!(c, '\u{0600}'..='\u{06FF}' | '\u{0750}'..='\u{077F}' | '\u{08A0}'..='\u{08FF}' | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
}

/// Bidi marks carry no glyph and confuse extraction: never drawn.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200B}'..='\u{200D}' | '\u{FEFF}')
}

/// One word split into font runs (logical order). A run is RTL when it holds an Arabic letter.
fn font_runs(fonts: &Fonts, word: &str) -> Vec<(Face, bool, String)> {
    let mut out: Vec<(Face, String)> = Vec::new();
    for c in word.chars().filter(|c| !is_mark(*c)) {
        let face = if arabic_block(c) { Face::Arabic } else { Face::Latin };
        // A character neither font has is left out of the hidden layer (never a .notdef box).
        if !fonts.covers(face, c) {
            continue;
        }
        match out.last_mut() {
            Some((f, s)) if *f == face => s.push(c),
            _ => out.push((face, c.to_string())),
        }
    }
    out.into_iter().map(|(f, s)| (f, s.chars().any(is_arabic), s)).collect()
}

/// Visual order of words: in an RTL paragraph, runs of non-Arabic words stay left-to-right
/// inside and the runs go right-to-left; in an LTR paragraph the reverse. (A UAX#9
/// approximation at word level: enough for statement cells and OCR lines.)
fn visual_order(rtl_words: &[bool], para_rtl: bool) -> Vec<usize> {
    // Consecutive words that run against the paragraph direction form one group.
    let mut groups: Vec<(bool, Vec<usize>)> = Vec::new();
    for (i, &r) in rtl_words.iter().enumerate() {
        let against = r != para_rtl;
        match groups.last_mut() {
            Some((true, g)) if against => g.push(i),
            _ => groups.push((against, vec![i])),
        }
    }
    if para_rtl {
        groups.reverse();
    }
    let mut out = Vec::new();
    for (against, g) in groups {
        // The group's own direction decides its inner visual order.
        if para_rtl != against {
            out.extend(g.into_iter().rev());
        } else {
            out.extend(g);
        }
    }
    out
}

/// Place `text` in `bbox` = [x, y, w, h] (points).
pub fn place(fonts: &Fonts, text: &str, bbox: [f32; 4], fit: Fit) -> Vec<Placed> {
    let [x, y, w, h] = bbox;
    if w <= 0.0 || h <= 0.0 {
        return Vec::new();
    }
    let words: Vec<Vec<(Face, bool, String)>> = text.split(is_space).filter(|s| !s.is_empty()).map(|s| font_runs(fonts, s)).filter(|r| !r.is_empty()).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let size = match fit {
        Fit::Exact => h * 0.8,
        Fit::Cell | Fit::CellEnd => (h * 0.55).min(14.0),
    }
    .max(1.0);
    let word_rtl: Vec<bool> = words.iter().map(|r| r.iter().any(|x| x.1)).collect();
    let para_rtl = first_strong_rtl(text).unwrap_or(false);
    // Natural widths in points.
    let run_w = |f: Face, s: &str, rtl: bool| fonts.advance_em(f, s, rtl) * size;
    let word_w: Vec<f32> = words.iter().map(|r| r.iter().map(|(f, rtl, s)| run_w(*f, s, *rtl)).sum()).collect();
    let space = fonts.advance_em(Face::Latin, " ", false) * size;
    let natural: f32 = word_w.iter().sum::<f32>() + space * (words.len() - 1) as f32;
    if natural <= 0.0 {
        return Vec::new();
    }
    let pad = if fit == Fit::Exact { 0.0 } else { (w * 0.03).min(3.0) };
    let room = (w - 2.0 * pad).max(1.0);
    let scale = match fit {
        Fit::Exact => room / natural,
        _ => (room / natural).min(1.0),
    };
    let used = natural * scale;
    let end_aligned = fit == Fit::CellEnd || (fit == Fit::Cell && para_rtl);
    let mut cx = if end_aligned { x + w - pad - used } else { x + pad };
    let baseline = match fit {
        Fit::Exact => y + h * 0.8,
        _ => y + h * 0.5 + size * 0.35,
    };
    let mut out = Vec::new();
    for wi in visual_order(&word_rtl, para_rtl) {
        let runs = &words[wi];
        let order: Vec<usize> = if word_rtl[wi] { (0..runs.len()).rev().collect() } else { (0..runs.len()).collect() };
        for ri in order {
            let (face, rtl, s) = &runs[ri];
            let rw = run_w(*face, s, *rtl) * scale;
            out.push(Placed { text: s.clone(), face: *face, rtl: *rtl, x: cx, baseline, size, scale_x: scale });
            cx += rw;
        }
        cx += space * scale;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(p: &[Placed]) -> Vec<&str> {
        p.iter().map(|r| r.text.as_str()).collect()
    }

    #[test]
    fn words_in_visual_order() {
        assert_eq!(visual_order(&[true, true], true), vec![1, 0], "Arabic: first word on the right");
        assert_eq!(visual_order(&[false, false], false), vec![0, 1]);
        // "Transfer to شركة النور": the Arabic pair reads right-to-left inside.
        assert_eq!(visual_order(&[false, false, true, true], false), vec![0, 1, 3, 2]);
        // "تحويل إلى ABC Ltd": the Latin pair stays left-to-right, on the left.
        assert_eq!(visual_order(&[true, true, false, false], true), vec![2, 3, 1, 0]);
    }

    #[test]
    fn exact_fit_fills_the_box_and_cells_align() {
        let f = Fonts::load().unwrap();
        let p = place(&f, "إيداع نقدي", [100.0, 10.0, 80.0, 12.0], Fit::Exact);
        assert_eq!(texts(&p), vec!["نقدي", "إيداع"]);
        assert!(p.iter().all(|r| r.rtl && r.face == Face::Arabic));
        assert!((p[0].x - 100.0).abs() < 0.01);
        let last = p.last().unwrap();
        let end = last.x + f.advance_em(last.face, &last.text, true) * last.size * last.scale_x;
        assert!((end - 180.0).abs() < 0.5, "{end}");
        // Arabic-Indic number: Arabic font, but LTR so the digits keep their order.
        let n = place(&f, "٥٨٩٬٠٠٠", [0.0, 0.0, 200.0, 20.0], Fit::CellEnd);
        assert_eq!(n.len(), 1);
        assert!(!n[0].rtl && n[0].face == Face::Arabic);
        assert!(n[0].x > 100.0, "end-aligned");
        // "(٥٠)": brackets come from the Latin font, digits from the Arabic one.
        let b = place(&f, "(٥٠)", [0.0, 0.0, 200.0, 20.0], Fit::Cell);
        assert_eq!(texts(&b), vec!["(", "٥٠", ")"]);
        // Bidi marks and characters with no glyph are dropped, never boxed.
        assert_eq!(texts(&place(&f, "\u{200F}123\u{1F600}", [0.0, 0.0, 50.0, 10.0], Fit::Cell)), vec!["123"]);
    }
}
