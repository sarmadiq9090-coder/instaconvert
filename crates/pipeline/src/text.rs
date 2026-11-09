//! Logical text from positioned text-layer characters (visual order in, logical out).
//!
//! A text layer gives glyphs with boxes; their left-to-right order on the page is the visual
//! order. Turning that back into the logical order people type:
//! - glyphs are ordered by the centre of their box; characters that share one glyph box (a
//!   lam-alef ligature read as ل + ا, "ﬁ" read as f + i) are one unit, in the layer's order, or
//!   reversed when only the reverse is a ligature (a reader reversed it in a right-to-left run);
//! - spaces without width (made up by the reader) split the characters they came between;
//! - Arabic marks (harakat) go with the letter they sit on;
//! - Arabic presentation forms (U+FB50–FDFF, U+FE70–FEFE: the stored shapes of letters) become
//!   the letters (their compatibility decomposition), so ﻻ is ل + ا in that order. Other
//!   compatibility characters (superscripts, fractions) are kept as they are: folding "²" into
//!   "2" would change a number without a word;
//! - a line with an Arabic letter is a right-to-left paragraph, and the inverse of the Unicode
//!   bidirectional algorithm (UAX #9, at paragraph level 1) puts its units back in logical order:
//!   Arabic runs read right to left, Latin and numbers left to right, Western and Arabic-Indic
//!   digits alike. A line without Arabic is left to right and stays as it is. Brackets need no
//!   mirroring: pdfium already reports the bracket glyphs of a right-to-left run as the logical
//!   characters.
//!
//! The visual order of a mixed line can come from more than one logical text ("رقم 5 Microsoft"
//! and "رقم Microsoft 5" draw the same); a number next to Latin text is read as part of that
//! Latin run. The digits of a number always keep their order.

use std::collections::HashSet;
use std::sync::OnceLock;

use model::TextChar;
use unicode_normalization::UnicodeNormalization;

fn is_rtl_char(c: char) -> bool {
    matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
        && !matches!(c, '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}' | '\u{066A}'..='\u{066C}' | '\u{060C}' | '\u{0600}'..='\u{0605}')
        && !is_mark(c)
}

/// Arabic combining marks (harakat, shadda, sukun, superscript alef, Quranic marks).
fn is_mark(c: char) -> bool {
    matches!(c, '\u{0610}'..='\u{061A}' | '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{06D6}'..='\u{06DC}' | '\u{06DF}'..='\u{06E4}' | '\u{06E7}' | '\u{06E8}' | '\u{06EA}'..='\u{06ED}' | '\u{08D3}'..='\u{08FF}')
}

/// Characters stored as shapes or ligatures that are folded to what they stand for.
fn is_presentation_form(c: char) -> bool {
    matches!(c, '\u{FB00}'..='\u{FB06}' | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}' | '\u{FF01}'..='\u{FF5E}')
}

/// A presentation form as its letters, in logical order ("ﻻ" → "لا"); other characters as they are.
fn unshape(c: char, out: &mut String) {
    if c == '\u{FEFF}' {
        return; // zero-width no-break space (a byte-order mark)
    }
    if is_presentation_form(c) {
        // The spacing forms of harakat (U+FE70..) decompose to a space and the mark.
        out.extend(c.to_string().nfkc().filter(|ch| *ch != ' '));
    } else {
        out.push(c);
    }
}

/// Bidirectional character types (UAX #9), only those a text line needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bidi {
    /// Strong right-to-left (Arabic letters: R and AL).
    R,
    /// Strong left-to-right.
    L,
    /// European (Western) digits.
    En,
    /// Arabic-Indic digits and the Arabic decimal and thousands separators.
    An,
    /// Separators inside a number: , . / : and the Arabic comma.
    Cs,
    /// Plus and minus.
    Es,
    /// Percent, currency and other number terminators.
    Et,
    Ws,
    /// Other neutrals (brackets, quotes, punctuation).
    On,
}

fn bidi(c: char) -> Bidi {
    match c {
        '0'..='9' | '\u{06F0}'..='\u{06F9}' => Bidi::En,
        '\u{0660}'..='\u{0669}' | '\u{066B}' | '\u{066C}' | '\u{0600}'..='\u{0605}' => Bidi::An,
        ',' | '.' | '/' | ':' | '\u{060C}' | '\u{00A0}' | '\u{202F}' => Bidi::Cs,
        '+' | '-' | '\u{2212}' => Bidi::Es,
        '#' | '$' | '%' | '\u{00A2}'..='\u{00A5}' | '\u{00B0}' | '\u{00B1}' | '\u{066A}' | '\u{2030}' | '\u{2031}' | '\u{20A0}'..='\u{20CF}' => Bidi::Et,
        c if c.is_whitespace() => Bidi::Ws,
        c if is_rtl_char(c) => Bidi::R,
        c if c.is_alphabetic() => Bidi::L,
        _ => Bidi::On,
    }
}

/// The letters of every Arabic ligature Unicode has a presentation form for ("لا", "لم", "الله"…).
fn ligatures() -> &'static HashSet<String> {
    static SET: OnceLock<HashSet<String>> = OnceLock::new();
    SET.get_or_init(|| {
        ('\u{FB50}'..='\u{FDFF}').chain('\u{FE70}'..='\u{FEFC}').map(|c| c.to_string().nfkc().collect::<String>()).filter(|s| s.chars().count() > 1).collect()
    })
}

/// The letters of one ligature glyph in logical order. pdfium gives them in the layer's order,
/// which for a glyph mapped to several letters in a right-to-left run is reversed ("ال" for the
/// lam-alef glyph). A cluster that is no ligature, but is one when reversed, was reversed.
fn ligature_order(text: &mut String) {
    if text.chars().count() < 2 || !text.chars().all(|c| is_rtl_char(c) && c.is_alphabetic()) {
        return;
    }
    let lig = ligatures();
    let fwd: String = text.nfc().collect();
    let rev: String = text.chars().rev().collect::<String>().nfc().collect();
    if !lig.contains(&fwd) && lig.contains(&rev) {
        *text = rev;
    }
}

/// One glyph position: its characters in logical order and its box.
struct Unit {
    text: String,
    x0: f32,
    x1: f32,
    space: bool,
}

/// Characters whose centre lies inside `bbox`, as one logical string. Lines are joined by a
/// space.
pub fn cell_text(chars: &[TextChar], bbox: [u32; 4]) -> String {
    let [x, y, w, h] = bbox.map(|v| v as f32);
    let inside: Vec<&TextChar> = chars
        .iter()
        .filter(|c| {
            let cx = c.bbox[0] + c.bbox[2] / 2.0;
            let cy = c.bbox[1] + c.bbox[3] / 2.0;
            cx >= x && cx <= x + w && cy >= y && cy <= y + h && !c.ch.is_control()
        })
        .collect();
    if inside.is_empty() {
        return String::new();
    }
    // Lines: cluster by vertical centre (keeping the layer's order inside each line).
    let mid = |c: &TextChar| c.bbox[1] + c.bbox[3] / 2.0;
    let mut by_y: Vec<usize> = (0..inside.len()).collect();
    by_y.sort_by(|&a, &b| mid(inside[a]).total_cmp(&mid(inside[b])));
    let mut lines: Vec<Vec<usize>> = Vec::new();
    for i in by_y {
        let c = inside[i];
        match lines.last_mut() {
            Some(l) if (mid(c) - mid(inside[l[0]])).abs() < inside[l[0]].bbox[3].max(c.bbox[3]) * 0.5 => l.push(i),
            _ => lines.push(vec![i]),
        }
    }
    let out: Vec<String> = lines
        .into_iter()
        .map(|mut l| {
            l.sort_unstable();
            line_text(&l.into_iter().map(|i| inside[i]).collect::<Vec<_>>())
        })
        .filter(|s| !s.is_empty())
        .collect();
    out.join(" ").nfc().collect::<String>().trim().to_string()
}

/// Units of a line in visual (left to right) order. `l` is in the layer's order.
///
/// A space without width is one the reader made up between two pieces of text (pdfium does);
/// where it sits says little (at the edge of a glyph, or of the previous text), so it splits the
/// two characters it came between in the layer, when they end up side by side.
fn units(l: &[&TextChar]) -> Vec<Unit> {
    let mut units: Vec<Unit> = Vec::new();
    let mut marks: Vec<&TextChar> = Vec::new();
    // (unit before, unit after) of each made-up space, by index in `units` before sorting.
    let mut breaks: Vec<(usize, usize)> = Vec::new();
    let mut pending_break = false;
    for c in l {
        if is_mark(c.ch) {
            marks.push(c);
            continue;
        }
        let (x0, x1) = (c.bbox[0], c.bbox[0] + c.bbox[2]);
        let space = c.ch.is_whitespace();
        if space && c.bbox[2] <= 0.0 {
            pending_break = !units.is_empty();
            continue;
        }
        // One glyph read as several characters: same box, one after the other in the layer.
        if !pending_break
            && let Some(u) = units.last_mut()
            && !space
            && !u.space
            && c.bbox[2] > 0.0
            && (u.x0 - x0).abs() < 0.5
        {
            unshape(c.ch, &mut u.text);
            u.x1 = u.x1.max(x1);
            continue;
        }
        if std::mem::take(&mut pending_break) {
            breaks.push((units.len() - 1, units.len()));
        }
        let mut text = String::new();
        if space {
            text.push(' ');
        } else {
            unshape(c.ch, &mut text);
        }
        units.push(Unit { text, x0, x1, space });
    }
    for u in &mut units {
        ligature_order(&mut u.text);
    }
    let mut order: Vec<usize> = (0..units.len()).collect();
    order.sort_by(|&a, &b| (units[a].x0 + units[a].x1).total_cmp(&(units[b].x0 + units[b].x1)));
    let mut pos = vec![0usize; units.len()];
    for (p, &i) in order.iter().enumerate() {
        pos[i] = p;
    }
    let split_after: Vec<usize> = breaks.iter().filter(|(a, b)| pos[*a].abs_diff(pos[*b]) == 1).map(|(a, b)| pos[*a].min(pos[*b])).collect();
    let mut slots: Vec<Option<Unit>> = units.into_iter().map(Some).collect();
    let mut units: Vec<Unit> = Vec::with_capacity(slots.len());
    for (p, &i) in order.iter().enumerate() {
        let u = slots[i].take().expect("each unit once");
        let x1 = u.x1;
        units.push(u);
        if split_after.contains(&p) {
            units.push(Unit { text: " ".into(), x0: x1, x1, space: true });
        }
    }
    units.retain(|u| !u.text.is_empty());
    // Each mark goes with the letter under it (or the nearest one).
    for m in marks {
        let cx = m.bbox[0] + m.bbox[2] / 2.0;
        let best = units.iter().enumerate().filter(|(_, u)| !u.space).min_by(|a, b| {
            let d = |u: &Unit| if cx >= u.x0 && cx <= u.x1 { 0.0 } else { (cx - (u.x0 + u.x1) / 2.0).abs() };
            d(a.1).total_cmp(&d(b.1))
        });
        match best {
            Some((i, _)) => units[i].text.push(m.ch),
            None => units.push(Unit { text: m.ch.to_string(), x0: cx, x1: cx, space: false }),
        }
    }
    units
}

fn line_text(l: &[&TextChar]) -> String {
    let hgt = l.iter().map(|c| c.bbox[3]).fold(0.0f32, f32::max).max(1.0);
    // Words by horizontal gaps; spaces (explicit, or generated by the layer) also split.
    let mut seq: Vec<String> = Vec::new();
    let mut last_end: Option<f32> = None;
    for u in units(l) {
        if u.space {
            last_end = None;
            if seq.last().is_some_and(|s| s != " ") {
                seq.push(" ".into());
            }
            continue;
        }
        if last_end.is_some_and(|e| u.x0 - e > hgt * 0.25) && seq.last().is_some_and(|s| s != " ") {
            seq.push(" ".into());
        }
        last_end = Some(last_end.map_or(u.x1, |e| e.max(u.x1)));
        seq.push(u.text);
    }
    while seq.last().is_some_and(|s| s == " ") {
        seq.pop();
    }
    logical(seq).concat()
}

/// The first character's type of a unit (a unit is one glyph: its characters share a type).
fn unit_type(u: &str) -> Bidi {
    u.chars().next().map_or(Bidi::On, bidi)
}

/// Units in visual order → logical order. Left-to-right lines are returned as they are.
fn logical(mut seq: Vec<String>) -> Vec<String> {
    let mut t: Vec<Bidi> = seq.iter().map(|u| unit_type(u)).collect();
    if !t.contains(&Bidi::R) {
        return seq;
    }
    let n = t.len();
    let strong = |t: &[Bidi], i: usize, step: isize| -> Option<Bidi> {
        let mut k = i as isize + step;
        while k >= 0 && (k as usize) < t.len() {
            if matches!(t[k as usize], Bidi::R | Bidi::L) {
                return Some(t[k as usize]);
            }
            k += step;
        }
        None
    };
    // W2: a number after Arabic text is an Arabic number. In visual order a number inside a
    // Latin run has that run on its left; otherwise the text before it is on its right.
    let base = t.clone();
    for i in 0..n {
        if t[i] == Bidi::En && strong(&base, i, -1) != Some(Bidi::L) && strong(&base, i, 1) == Some(Bidi::R) {
            t[i] = Bidi::An;
        }
    }
    // W4: one separator between two numbers of the same kind joins them.
    for i in 1..n.saturating_sub(1) {
        let (a, b) = (t[i - 1], t[i + 1]);
        if a == b && ((t[i] == Bidi::Cs && matches!(a, Bidi::En | Bidi::An)) || (t[i] == Bidi::Es && a == Bidi::En)) {
            t[i] = a;
        }
    }
    // W5: terminators next to European digits belong to the number.
    for i in 0..n {
        if t[i] != Bidi::Et {
            continue;
        }
        let j = (i..n).find(|&k| t[k] != Bidi::Et).unwrap_or(n);
        let touches = (i > 0 && t[i - 1] == Bidi::En) || (j < n && t[j] == Bidi::En);
        if touches {
            t[i..j].fill(Bidi::En);
        }
    }
    // W6: separators left over are neutral. W7: European digits inside a Latin run are Latin.
    for i in 0..n {
        if matches!(t[i], Bidi::Cs | Bidi::Es | Bidi::Et) {
            t[i] = Bidi::On;
        }
    }
    let after_w6 = t.clone();
    for i in 0..n {
        if t[i] == Bidi::En && strong(&after_w6, i, -1) == Some(Bidi::L) {
            t[i] = Bidi::L;
        }
    }
    // N1/N2: neutrals between two Latin units are Latin; any other neutral takes the paragraph's
    // direction. Numbers count as right-to-left here, and so do both ends of the line.
    let dir = |b: Bidi| if b == Bidi::L { Bidi::L } else { Bidi::R };
    let mut i = 0;
    while i < n {
        if !matches!(t[i], Bidi::Ws | Bidi::On) {
            i += 1;
            continue;
        }
        let j = (i..n).find(|&k| !matches!(t[k], Bidi::Ws | Bidi::On)).unwrap_or(n);
        let left = if i > 0 { dir(t[i - 1]) } else { Bidi::R };
        let right = if j < n { dir(t[j]) } else { Bidi::R };
        let d = if left == Bidi::L && right == Bidi::L { Bidi::L } else { Bidi::R };
        t[i..j].fill(d);
        i = j;
    }
    // Levels: right-to-left 1, everything else 2. Reverse the runs at level 2, then the whole
    // line (L2): that turns visual order back into logical.
    let level2: Vec<bool> = t.iter().map(|b| *b != Bidi::R).collect();
    let mut i = 0;
    while i < n {
        if !level2[i] {
            i += 1;
            continue;
        }
        let j = (i..n).find(|&k| !level2[k]).unwrap_or(n);
        seq[i..j].reverse();
        i = j;
    }
    seq.reverse();
    seq
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lay out `visual` (left→right glyph order) at 10 px per char.
    fn chars(visual: &str) -> Vec<TextChar> {
        visual.chars().enumerate().map(|(i, ch)| TextChar { ch, bbox: [10.0 * i as f32, 0.0, 9.0, 12.0] }).collect()
    }

    fn read(visual: &str) -> String {
        cell_text(&chars(visual), [0, 0, 1000, 20])
    }

    #[test]
    fn visual_to_logical() {
        // Visual order of the logical "إيداع 589,000" in an RTL line: "589,000 عاديإ".
        assert_eq!(read("589,000 عاديإ"), "إيداع 589,000");
        assert_eq!(read("1,234.50"), "1,234.50");
        // Mixed: logical "اشتراك Microsoft 365" displays as "Microsoft 365 كارتشا".
        assert_eq!(read("Microsoft 365 كارتشا"), "اشتراك Microsoft 365");
        assert_eq!(read("Transfer to ءامس"), "سماء Transfer to");
        assert_eq!(read("Transfer fee 2.50 USD"), "Transfer fee 2.50 USD");
    }

    #[test]
    fn numbers_inside_arabic_keep_their_digit_order() {
        // Glued to a word, and with both digit sets.
        assert_eq!(read("123مقر"), "رقم123");
        assert_eq!(read("١٢٬٥٠٠٫٧٥ ديصر"), "رصيد ١٢٬٥٠٠٫٧٥");
        assert_eq!(read("٧٥٠"), "٧٥٠");
        assert_eq!(read("2026/118 مقر ةروتاف"), "فاتورة رقم 2026/118");
        assert_eq!(read("رانيد 1,250.00 غلبمب"), "بمبلغ 1,250.00 دينار");
        // Two numbers in an Arabic line are two runs: the first one read is on the right.
        assert_eq!(read("200 100 نم"), "من 100 200");
    }

    #[test]
    fn hyphenated_dates_percent_and_signs_follow_the_bidi_algorithm() {
        // After Arabic text a date with hyphens displays with its parts reversed: "06-11-2026"
        // on the page is the logical "2026-11-06".
        assert_eq!(read("06-11-2026 خيرات"), "تاريخ 2026-11-06");
        // "%50" on the page is the logical "50%"; "500-" is "-500".
        assert_eq!(read("%50 ةبسن"), "نسبة 50%");
        assert_eq!(read("500- بحس"), "سحب -500");
        // Inside a Latin run the percent stays with its number.
        assert_eq!(read("Office 50% بتكم"), "مكتب Office 50%");
    }

    #[test]
    fn brackets_in_arabic_runs() {
        // "رسوم (خدمة)" is drawn "(ةمدخ) موسر" with mirrored bracket glyphs, which pdfium
        // reports as the logical characters: ")ةمدخ( موسر".
        assert_eq!(read(")ةمدخ( موسر"), "رسوم (خدمة)");
        assert_eq!(read(")VAT( ةبيرض"), "ضريبة (VAT)");
    }

    #[test]
    fn presentation_forms_are_normalised() {
        assert_eq!(read("\u{FEE1}"), "م");
        // "سلام" stored as shapes, visual order: meem, lam-alef (final), seen (initial).
        assert_eq!(read("\u{FEE1}\u{FEFC}\u{FEB3}"), "سلام");
        // "لا" isolated and "الله" as one ligature each.
        assert_eq!(read("\u{FEFB}"), "لا");
        assert_eq!(read("\u{FDF2}"), "الله");
        // Latin ligatures and full-width digits fold; a superscript does not (it is not a digit
        // of the amount: the number check must see it).
        assert_eq!(read("\u{FB01}le"), "file");
        assert_eq!(read("１２"), "12");
        assert_eq!(read("1,234²"), "1,234²");
        assert_eq!(read("\u{FEFF}12"), "12");
    }

    #[test]
    fn one_glyph_with_two_letters_keeps_their_order() {
        // A lam-alef glyph read as ل then ا, both with the glyph's box.
        let mut cs = chars("م");
        cs.push(TextChar { ch: 'ل', bbox: [10.0, 0.0, 9.0, 12.0] });
        cs.push(TextChar { ch: 'ا', bbox: [10.0, 0.0, 9.0, 12.0] });
        cs.push(TextChar { ch: 'س', bbox: [20.0, 0.0, 9.0, 12.0] });
        assert_eq!(cell_text(&cs, [0, 0, 100, 20]), "سلام");
        // The same glyph given as ا then ل (a right-to-left run reversed by the reader).
        cs.swap(1, 2);
        assert_eq!(cell_text(&cs, [0, 0, 100, 20]), "سلام");
        // "الله" as one glyph of four letters, reversed by the reader, and in order.
        let glyph = |t: &str| t.chars().map(|ch| TextChar { ch, bbox: [0.0, 0.0, 9.0, 12.0] }).collect::<Vec<_>>();
        assert_eq!(cell_text(&glyph("هللا"), [0, 0, 100, 20]), "الله");
        assert_eq!(cell_text(&glyph("الله"), [0, 0, 100, 20]), "الله");
        // Two letters that are a ligature both ways round, or neither: the layer's order is kept.
        assert_eq!(cell_text(&[TextChar { ch: 'ل', bbox: [0.0, 0.0, 9.0, 12.0] }, TextChar { ch: 'م', bbox: [0.0, 0.0, 9.0, 12.0] }], [0, 0, 100, 20]), "لم");
    }

    #[test]
    fn harakat_stay_on_their_letter() {
        // "مُحَمَّد": marks overlap their letter's box and may come in any order in the layer.
        let mut cs = chars("دمحم");
        cs.push(TextChar { ch: '\u{064F}', bbox: [31.0, 0.0, 5.0, 4.0] }); // damma on the first meem
        cs.push(TextChar { ch: '\u{0651}', bbox: [11.0, 0.0, 5.0, 4.0] }); // shadda on the second meem
        cs.push(TextChar { ch: '\u{064E}', bbox: [12.0, 0.0, 5.0, 4.0] }); // fatha on it too
        cs.push(TextChar { ch: '\u{064E}', bbox: [21.0, 0.0, 5.0, 4.0] }); // fatha on hah
        assert_eq!(cell_text(&cs, [0, 0, 100, 20]), "مُحَمَّد".nfc().collect::<String>());
    }

    #[test]
    fn made_up_spaces_split_the_characters_they_came_between() {
        // pdfium gives an Arabic run in logical order and adds a zero-width space at the left
        // edge of the word's last letter: "إيداع نقدي" drawn as "يدقن عاديإ" (10 px a glyph).
        let at = |ch: char, x: f32| TextChar { ch, bbox: [x, 0.0, 9.0, 12.0] };
        let mut cs: Vec<TextChar> = "إيداع".chars().zip([90.0, 80.0, 70.0, 60.0, 50.0]).map(|(c, x)| at(c, x)).collect();
        cs.push(TextChar { ch: ' ', bbox: [50.0, 10.0, 0.0, 0.0] });
        cs.extend("نقدي".chars().zip([30.0, 20.0, 10.0, 0.0]).map(|(c, x)| at(c, x)));
        assert_eq!(cell_text(&cs, [0, 0, 1000, 20]), "إيداع نقدي");
        // A made-up space before a number, placed over its last digit: not inside the number.
        let mut cs = vec![TextChar { ch: ' ', bbox: [75.0, 10.0, 0.0, 0.0] }];
        cs.extend(chars("1,250.00"));
        assert_eq!(cell_text(&cs, [0, 0, 1000, 20]), "1,250.00");
        // Between two pieces of text that are not side by side: no space in the middle.
        let mut cs = chars("12");
        cs.insert(0, TextChar { ch: '3', bbox: [20.0, 0.0, 9.0, 12.0] });
        cs.insert(1, TextChar { ch: ' ', bbox: [0.0, 10.0, 0.0, 0.0] });
        assert_eq!(cell_text(&cs, [0, 0, 1000, 20]), "123");
    }
}
