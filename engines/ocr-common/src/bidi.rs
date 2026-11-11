//! Visual and logical order of a line (UAX #9 at paragraph level 1; no explicit embeddings,
//! overrides or isolates: neither a text layer nor a recogniser sees those).
//!
//! A text layer and a recogniser both give a line left to right, as it is drawn (visual order).
//! [`logical`] puts the units of a drawn right-to-left line back in the order they were typed: the
//! inverse of the bidirectional algorithm, with one reading for a drawn line that more than one
//! typed text draws the same (`pipeline::text`, the text layer). [`ocr_logical`] does the same for
//! a recogniser's characters, and says when the typed text is not settled by the drawing: it finds
//! every typed text that draws the line, checking each with [`display`] (the algorithm itself), and
//! a line no typed text draws (a misread) is not settled either.

/// Bidirectional character types (UAX #9), only those a text line needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bidi {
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
    /// A combining mark: it takes the type of the character it sits on.
    Nsm,
}

/// A right-to-left letter (Hebrew, Arabic and their presentation forms), not a digit, an Arabic
/// separator or a mark.
pub fn is_rtl_char(c: char) -> bool {
    matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
        && !matches!(c, '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}' | '\u{066A}'..='\u{066C}' | '\u{060C}' | '\u{0600}'..='\u{0605}')
        && !is_mark(c)
}

/// Arabic combining marks (harakat, shadda, sukun, superscript alef, Quranic marks).
pub fn is_mark(c: char) -> bool {
    matches!(c, '\u{0610}'..='\u{061A}' | '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{06D6}'..='\u{06DC}' | '\u{06DF}'..='\u{06E4}' | '\u{06E7}' | '\u{06E8}' | '\u{06EA}'..='\u{06ED}' | '\u{08D3}'..='\u{08FF}')
}

/// The type of a character that is not a mark.
pub fn class(c: char) -> Bidi {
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

/// A character of the Arabic script, letters, digits, separators or marks (what makes a line a
/// right-to-left paragraph for a recogniser: its training data is drawn so).
pub fn has_arabic_script(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c, '\u{0600}'..='\u{06FF}' | '\u{0750}'..='\u{077F}' | '\u{08A0}'..='\u{08FF}' | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFE}'))
}

/// The nearest strong type (R or L) from `i` in the direction `step`, if any.
fn strong(t: &[Bidi], i: usize, step: isize) -> Option<Bidi> {
    let mut k = i as isize + step;
    while k >= 0 && (k as usize) < t.len() {
        if matches!(t[k as usize], Bidi::R | Bidi::L) {
            return Some(t[k as usize]);
        }
        k += step;
    }
    None
}

/// Levels of the units of a drawn right-to-left line, `true` for left to right (level 2): the one
/// reading [`logical`] takes. A number inside a Latin run (that run on its left) is part of it.
fn inverse_levels(types: &[Bidi]) -> Vec<bool> {
    let mut t = types.to_vec();
    let n = t.len();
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
    t.iter().map(|b| *b != Bidi::R && *b != Bidi::Nsm).collect()
}

/// Reverse the runs at level 2, then the whole line (L2). The same steps turn logical order into
/// visual and visual back into logical.
fn reorder<T>(seq: &mut [T], level2: &[bool]) {
    let n = seq.len();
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
}

/// Units in visual order → logical order. A unit is one glyph: its type is its first character's.
/// Lines without a right-to-left letter are left to right and are returned as they are.
pub fn logical(mut seq: Vec<String>) -> Vec<String> {
    let t: Vec<Bidi> = seq.iter().map(|u| u.chars().next().map_or(Bidi::On, class)).collect();
    if !t.contains(&Bidi::R) {
        return seq;
    }
    let level2 = inverse_levels(&t);
    reorder(&mut seq, &level2);
    seq
}

/// The glyph a right-to-left run draws for a mirrored character (L4).
fn mirror(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        '‹' => '›',
        '›' => '‹',
        c => c,
    }
}

/// The opening bracket of a closing one.
fn opening_of(c: char) -> Option<char> {
    match c {
        ')' => Some('('),
        ']' => Some('['),
        '}' => Some('{'),
        _ => None,
    }
}

/// The bidirectional algorithm on a typed line in a right-to-left paragraph: the order it is drawn
/// in, left to right, with the brackets of right-to-left runs mirrored.
pub fn display(typed: &[char]) -> Vec<char> {
    let n = typed.len();
    let mut t: Vec<Bidi> = typed.iter().map(|&c| if is_mark(c) { Bidi::Nsm } else { class(c) }).collect();
    // W1: a mark takes the type of the character before it (the paragraph's at the start).
    for i in 0..n {
        if t[i] == Bidi::Nsm {
            t[i] = if i == 0 { Bidi::R } else { t[i - 1] };
        }
    }
    // W2: European digits after Arabic text are Arabic digits (the start of the line is not
    // Arabic text).
    let mut last: Option<Bidi> = None;
    for x in t.iter_mut() {
        match *x {
            Bidi::R | Bidi::L => last = Some(*x),
            Bidi::En if last == Some(Bidi::R) => *x = Bidi::An,
            _ => {}
        }
    }
    // W4.
    for i in 1..n.saturating_sub(1) {
        let (a, b) = (t[i - 1], t[i + 1]);
        if a == b && ((t[i] == Bidi::Cs && matches!(a, Bidi::En | Bidi::An)) || (t[i] == Bidi::Es && a == Bidi::En)) {
            t[i] = a;
        }
    }
    // W5.
    let mut i = 0;
    while i < n {
        if t[i] != Bidi::Et {
            i += 1;
            continue;
        }
        let j = (i..n).find(|&k| t[k] != Bidi::Et).unwrap_or(n);
        if (i > 0 && t[i - 1] == Bidi::En) || (j < n && t[j] == Bidi::En) {
            t[i..j].fill(Bidi::En);
        }
        i = j;
    }
    // W6, W7 (the start of the line counts as right to left).
    let mut last = Bidi::R;
    for x in t.iter_mut() {
        match *x {
            Bidi::Cs | Bidi::Es | Bidi::Et => *x = Bidi::On,
            Bidi::R | Bidi::L => last = *x,
            Bidi::En if last == Bidi::L => *x = Bidi::L,
            _ => {}
        }
    }
    // N0: a bracket pair with right-to-left text inside, or Latin inside and before, takes that
    // direction (numbers count as right to left).
    let strong_of = |b: Bidi| match b {
        Bidi::L => Some(Bidi::L),
        Bidi::R | Bidi::En | Bidi::An => Some(Bidi::R),
        _ => None,
    };
    let mut stack: Vec<(char, usize)> = Vec::new();
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (i, &c) in typed.iter().enumerate() {
        if t[i] != Bidi::On {
            continue;
        }
        if matches!(c, '(' | '[' | '{') {
            if stack.len() == 63 {
                break;
            }
            stack.push((c, i));
        } else if let Some(open) = opening_of(c)
            && let Some(k) = stack.iter().rposition(|s| s.0 == open)
        {
            pairs.push((stack[k].1, i));
            stack.truncate(k);
        }
    }
    pairs.sort_unstable();
    for (a, b) in pairs {
        let inside: Vec<Bidi> = t[a + 1..b].iter().filter_map(|x| strong_of(*x)).collect();
        let d = if inside.contains(&Bidi::R) {
            Some(Bidi::R)
        } else if inside.contains(&Bidi::L) {
            let before = t[..a].iter().rev().find_map(|x| strong_of(*x)).unwrap_or(Bidi::R);
            Some(if before == Bidi::L { Bidi::L } else { Bidi::R })
        } else {
            None
        };
        if let Some(d) = d {
            t[a] = d;
            t[b] = d;
        }
    }
    // N1/N2.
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
        t[i..j].fill(if left == Bidi::L && right == Bidi::L { Bidi::L } else { Bidi::R });
        i = j;
    }
    // I2, then L1: spaces at the end of the line are at the paragraph's level.
    let mut level2: Vec<bool> = t.iter().map(|b| *b != Bidi::R).collect();
    for i in (0..n).rev() {
        if !typed[i].is_whitespace() {
            break;
        }
        level2[i] = false;
    }
    let mut out: Vec<char> = typed.iter().zip(&level2).map(|(&c, &l2)| if l2 { c } else { mirror(c) }).collect();
    reorder(&mut out, &level2);
    out
}

/// A recogniser's line in logical order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ordered {
    /// The logical text (the reading [`logical`] takes, when it draws the line).
    pub text: String,
    /// Other typed texts that draw the same line.
    pub others: Vec<String>,
    /// One typed text draws this line, and it is `text`. Otherwise which one was typed is not
    /// known from the line (or the line is not a drawing of any typed text): the reader says so.
    pub settled: bool,
}

/// At most this many choices are tried for a line (2 per group of neutral characters between
/// Latin or numbers); a line with more is not settled.
const MAX_GROUPS: usize = 12;

/// A recogniser's characters (visual order, left to right) → logical order.
///
/// A line with a character of the Arabic script is a right-to-left paragraph; any other line is
/// left to right and keeps its order. Runs of spaces are one space, and the ends are trimmed.
/// Arabic letters read right to left; Latin, Western and Arabic-Indic numbers left to right, with
/// their signs, percent, separators and brackets where the bidirectional algorithm draws them
/// ("500- بحس" is "سحب -500", "08-11-2026 خيرات" is "تاريخ 2026-11-08"). Characters are never
/// added, dropped or changed, except brackets in right-to-left runs, which are drawn mirrored.
pub fn ocr_logical(visual: &str) -> Ordered {
    let text = visual.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    if !has_arabic_script(&text) {
        return Ordered { text, others: vec![], settled: true };
    }
    let v: Vec<char> = text.chars().collect();
    let n = v.len();
    // In a drawn right-to-left line a mark comes before (left of) its letter.
    let types: Vec<Bidi> = v.iter().map(|&c| if is_mark(c) { Bidi::R } else { class(c) }).collect();
    let flexible = |b: Bidi| matches!(b, Bidi::Ws | Bidi::On | Bidi::Cs | Bidi::Es | Bidi::Et);
    // Neutral characters next to Latin or numbers (without Arabic between) may be at either
    // level; group them by type and position. Others are at the paragraph's level.
    let mut group: Vec<Option<usize>> = vec![None; n];
    let mut groups = 0;
    let mut i = 0;
    while i < n {
        if types[i] == Bidi::R {
            i += 1;
            continue;
        }
        let j = (i..n).find(|&k| types[k] == Bidi::R).unwrap_or(n);
        if types[i..j].iter().any(|b| !flexible(*b)) {
            for k in i..j {
                if flexible(types[k]) {
                    if k == i || types[k - 1] != types[k] {
                        groups += 1;
                    }
                    group[k] = Some(groups - 1);
                }
            }
        }
        i = j;
    }
    let make = |level2: &[bool]| -> String {
        let mut c: Vec<char> = v.iter().zip(level2).map(|(&c, &l2)| if l2 { c } else { mirror(c) }).collect();
        reorder(&mut c, level2);
        c.into_iter().collect()
    };
    let draws = |s: &str| display(&s.chars().collect::<Vec<_>>()) == v;
    let default = make(&inverse_levels(&types));
    let mut found: Vec<String> = Vec::new();
    if groups <= MAX_GROUPS {
        for choice in 0u32..(1 << groups) {
            let level2: Vec<bool> = (0..n).map(|k| group[k].map_or(!flexible(types[k]) && types[k] != Bidi::R, |g| choice >> g & 1 == 1)).collect();
            let s = make(&level2);
            if !found.contains(&s) && draws(&s) {
                found.push(s);
            }
        }
    } else if draws(&default) {
        found.push(default.clone());
    }
    let settled = groups <= MAX_GROUPS && found.len() == 1 && found[0] == default;
    let text = if found.is_empty() || found.contains(&default) { default } else { found[0].clone() };
    let others = found.into_iter().filter(|s| *s != text).collect();
    Ordered { text, others, settled }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(s: &str) -> String {
        display(&s.chars().collect::<Vec<_>>()).into_iter().collect()
    }

    #[test]
    fn display_draws_as_the_bidi_algorithm_does() {
        // Pairs from python-bidi 0.6 (`get_display(s, base_dir="R")`).
        for (typed, drawn) in [
            ("سحب -500", "500- بحس"),
            ("التاريخ 2026/11/08", "2026/11/08 خيراتلا"),
            ("رسوم (خدمة)", "(ةمدخ) موسر"),
            ("-٥٠٠", "٥٠٠-"),
            ("مكتب Office 50%", "Office 50% بتكم"),
            ("اشتراك Microsoft 365", "Microsoft 365 كارتشا"),
            ("اشتراك 365 Microsoft", "Microsoft 365 كارتشا"),
            ("1,250.00 مدين", "نيدم 1,250.00"),
            ("الاسم", "مسالا"),
            ("تاريخ 2026-11-08", "08-11-2026 خيرات"),
            ("١٢٬٥٠٠٫٧٥-", "-١٢٬٥٠٠٫٧٥"),
            ("سحب -١٢٥", "١٢٥- بحس"),
            ("م\u{64F}ح\u{64E}م\u{651}\u{64E}د", "د\u{64E}\u{651}م\u{64E}ح\u{64F}م"),
        ] {
            assert_eq!(shown(typed), drawn, "{typed}");
        }
    }

    #[test]
    fn lines_without_arabic_keep_their_order() {
        for s in ["-1,250.00", "1,250.00 Dr", "2026/11/08", "08-11-2026", "Transfer fee 2.50 USD"] {
            assert_eq!(ocr_logical(s), Ordered { text: s.into(), others: vec![], settled: true });
        }
        assert_eq!(ocr_logical("  12  500 ").text, "12 500");
    }

    #[test]
    fn every_typed_text_comes_back_or_is_in_doubt() {
        for typed in [
            "الاسم",
            "سحب -500",
            "الرصيد -١٢٬٥٠٠٫٧٥ دينار",
            "تاريخ 2026-11-08",
            "التاريخ: 08/11/2026",
            "تاريخ ٠٨-١١-٢٠٢٦",
            "1,250.00 مدين",
            "-1,250.00 دائن",
            "١٬٢٥٠٫٠٠ Dr",
            "نسبة 50%",
            "رسوم (خدمة)",
            "ضريبة (VAT)",
            "العدد: 3092/ح/2024",
            "اشتراك Microsoft 365",
            "مولدة 50 KVA",
            "حوالة من ACME Ltd رقم 4471",
            "الهاتف 0770 123 4567",
            "م\u{64F}ح\u{64E}م\u{651}\u{64E}د",
        ] {
            let o = ocr_logical(&shown(typed));
            if o.settled {
                assert_eq!(o.text, typed);
            } else {
                assert!(o.text == typed || o.others.iter().any(|x| x == typed), "{typed}: {o:?}");
            }
        }
    }

    #[test]
    fn a_number_beside_latin_is_not_settled() {
        let o = ocr_logical("Microsoft 365 كارتشا");
        assert_eq!(o, Ordered { text: "اشتراك Microsoft 365".into(), others: vec!["اشتراك 365 Microsoft".into()], settled: false });
        // Nothing beside Latin to choose: settled.
        assert!(ocr_logical("UPS ةيراطب").settled && ocr_logical("500- بحس").settled);
    }
}
