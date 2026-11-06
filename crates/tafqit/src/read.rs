//! Words → number, for checking an amount written in words against its figures.
//!
//! Strict on purpose: every word must be a number word, a joiner ("و", "and"), a known
//! filler ("فقط", "لا غير", "only", "say") or a currency/subunit word. Anything else
//! (a misread word, a typo) makes the whole reading `None`, so the check reports "could
//! not read the words" instead of comparing a guess.

use crate::{UNITS, Unit};

/// An amount read from words: whole units, and subunits when written ("… وخمسون فلساً").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordsAmount {
    pub major: u128,
    pub minor: Option<u128>,
    /// Currencies consistent with EVERY currency word in the text. Empty = the text names
    /// no currency. More than one = ambiguous ("ريال" alone: SAR, QAR, OMR…): the caller
    /// must decide with the figures' own currency, never by picking the first.
    pub units: Vec<&'static Unit>,
    /// The text names a currency. With `units` empty: a currency we do not know
    /// (rupees…), which the caller must flag, never treat as "none named".
    pub currency_named: bool,
}

impl WordsAmount {
    /// The one currency the words name, if exactly one.
    pub fn unit(&self) -> Option<&'static Unit> {
        match self.units.as_slice() {
            [u] => Some(*u),
            _ => None,
        }
    }
}

/// Arabic letters folded so spelling variants compare equal: hamza forms of alef, alef
/// maqsura, taa marbuta, tanween and other marks, tatweel. (ئ stays: مائة/مئة are listed.)
fn fold(w: &str) -> String {
    w.chars()
        .filter_map(|c| match c {
            'أ' | 'إ' | 'آ' | 'ٱ' => Some('ا'),
            'ى' => Some('ي'),
            'ة' => Some('ه'),
            '\u{064B}'..='\u{065F}' | '\u{0670}' | 'ـ' => None,
            c => Some(c.to_lowercase().next().unwrap_or(c)),
        })
        .collect()
}

/// The forms of a scale word; each allows only some counts before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// ألف، مليون، thousand: any count, or none (= one).
    Plain,
    /// ألفا، مليونا (spelled the same once tanween is folded away): with no count it is
    /// the dual construct (ألفا دينار = 2000); after a count it is the accusative that
    /// only follows 11–99 (أحد عشر ألفًا).
    Acc,
    /// ألفاً، مليوناً with tanween written (U+064B, seen on the raw word before folding):
    /// the accusative singular. Alone it is one (1000); after a count, 11–99 only.
    AccOne,
    /// ألفان، ألفين، ألفي: two, by itself only.
    Dual,
    /// آلاف، ملايين: after 3–10 only (ثلاثة آلاف، مائة وثلاثة آلاف).
    Plural,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tok {
    /// 0..=999 pieces that add up.
    Small(u128),
    /// A bare hundred word after a unit ("ثلاث مائة"): multiplies the units before it.
    Hundred,
    /// ×1000^k, in one of its grammatical forms.
    Scale {
        pow: u32,
        form: Form,
    },
    /// Currency word; `sub` = a subunit (فلس، هللة، cents); `dual` = the word itself means two (ديناران).
    Unit {
        sub: bool,
        dual: bool,
    },
    And,
    Filler,
}

const AR_SMALL: &[(&str, u128)] = &[
    ("صفر", 0),
    ("واحد", 1),
    ("واحده", 1),
    ("احد", 1),
    ("احدي", 1),
    ("اثنان", 2),
    ("اثنين", 2),
    ("اثنتان", 2),
    ("اثنتين", 2),
    ("اثنا", 2),
    ("اثني", 2),
    ("اثنتا", 2),
    ("اثنتي", 2),
    ("ثلاثه", 3),
    ("ثلاث", 3),
    ("اربعه", 4),
    ("اربع", 4),
    ("خمسه", 5),
    ("خمس", 5),
    ("سته", 6),
    ("ست", 6),
    ("سبعه", 7),
    ("سبع", 7),
    ("ثمانيه", 8),
    ("ثماني", 8),
    ("ثمان", 8),
    ("تسعه", 9),
    ("تسع", 9),
    ("عشره", 10),
    ("عشر", 10),
    ("عشرون", 20),
    ("عشرين", 20),
    ("ثلاثون", 30),
    ("ثلاثين", 30),
    ("اربعون", 40),
    ("اربعين", 40),
    ("خمسون", 50),
    ("خمسين", 50),
    ("ستون", 60),
    ("ستين", 60),
    ("سبعون", 70),
    ("سبعين", 70),
    ("ثمانون", 80),
    ("ثمانين", 80),
    ("تسعون", 90),
    ("تسعين", 90),
    ("مائتان", 200),
    ("مائتين", 200),
    ("مائتا", 200),
    ("مائتي", 200),
    ("مئتان", 200),
    ("مئتين", 200),
    ("مئتا", 200),
    ("مئتي", 200),
    ("ثلاثمائه", 300),
    ("ثلاثمئه", 300),
    ("اربعمائه", 400),
    ("اربعمئه", 400),
    ("خمسمائه", 500),
    ("خمسمئه", 500),
    ("ستمائه", 600),
    ("ستمئه", 600),
    ("سبعمائه", 700),
    ("سبعمئه", 700),
    ("ثمانمائه", 800),
    ("ثمانمئه", 800),
    ("ثمانيمائه", 800),
    ("تسعمائه", 900),
    ("تسعمئه", 900),
];

const AR_SCALES: &[(&str, u32, Form)] = &[
    ("الف", 1, Form::Plain),
    ("الفا", 1, Form::Acc),
    ("الاف", 1, Form::Plural),
    ("الفان", 1, Form::Dual),
    ("الفين", 1, Form::Dual),
    ("الفي", 1, Form::Dual),
    ("مليون", 2, Form::Plain),
    ("مليونا", 2, Form::Acc),
    ("ملايين", 2, Form::Plural),
    ("مليونان", 2, Form::Dual),
    ("مليونين", 2, Form::Dual),
    ("مليوني", 2, Form::Dual),
    ("مليار", 3, Form::Plain),
    ("مليارا", 3, Form::Acc),
    ("مليارات", 3, Form::Plural),
    ("ملياران", 3, Form::Dual),
    ("مليارين", 3, Form::Dual),
    ("ملياري", 3, Form::Dual),
    ("تريليون", 4, Form::Plain),
    ("تريليونا", 4, Form::Acc),
    ("تريليونات", 4, Form::Plural),
    ("تريليونان", 4, Form::Dual),
    ("تريليونين", 4, Form::Dual),
    ("تريليوني", 4, Form::Dual),
];

const EN_SMALL: &[(&str, u128)] = &[
    ("zero", 0),
    ("one", 1),
    ("two", 2),
    ("three", 3),
    ("four", 4),
    ("five", 5),
    ("six", 6),
    ("seven", 7),
    ("eight", 8),
    ("nine", 9),
    ("ten", 10),
    ("eleven", 11),
    ("twelve", 12),
    ("thirteen", 13),
    ("fourteen", 14),
    ("fifteen", 15),
    ("sixteen", 16),
    ("seventeen", 17),
    ("eighteen", 18),
    ("nineteen", 19),
    ("twenty", 20),
    ("thirty", 30),
    ("forty", 40),
    ("fourty", 40),
    ("fifty", 50),
    ("sixty", 60),
    ("seventy", 70),
    ("eighty", 80),
    ("ninety", 90),
];

const FILLERS: &[&str] =
    // Never a currency word here: a currency dropped as filler hides a mismatch.
    &["فقط", "لا", "غير", "لاغير", "only", "say", "a", "an", "the", "of", "total", "amount", "المبلغ", "مبلغ", "وقدره", "قدره", "فقط:"];

/// Currency and subunit words (folded) beyond the catalog's own forms.
const EXTRA_UNITS: &[&str] = &[
    "دينار",
    "دنانير",
    "دينارا",
    "ديناران",
    "دينارين",
    "ريال",
    "ريالات",
    "ريالا",
    "دولار",
    "دولارات",
    "دولارا",
    "درهم",
    "دراهم",
    "جنيه",
    "عراقي",
    "عراقيه",
    "سعودي",
    "سعوديه",
    "كويتي",
    "اماراتي",
    "امريكي",
    "اميركي",
    "dinar",
    "dinars",
    "iraqi",
    "riyal",
    "riyals",
    "dollar",
    "dollars",
    "us",
    "usd",
    "iqd",
    "sar",
    // Currencies the catalog does not have: named, so "currency unknown", never dropped.
    "rupee",
    "rupees",
    "روبيه",
    "روبيات",
    "pound",
    "pounds",
    "sterling",
    "lira",
    "liras",
    "ليره",
    "ليرات",
    "yen",
    "yuan",
    "franc",
    "francs",
];
const SUB_WORDS: &[&str] = &[
    "فلس",
    "فلسا",
    "فلوس",
    "فلسان",
    "هلله",
    "هللات",
    "هللتان",
    "قرش",
    "قروش",
    "قرشا",
    "سنت",
    "سنتات",
    "سنتا",
    "بيسه",
    "بيسات",
    "مليم",
    "مليمات",
    "fils",
    "halala",
    "halalas",
    "cent",
    "cents",
    "piastre",
    "piastres",
    "baisa",
    "millime",
    "millimes",
];

/// Every folded word of a unit's names (major) or of its subunit's names.
fn names(u: &Unit, sub: bool) -> Vec<String> {
    let mut phrases: Vec<&str> = Vec::new();
    if sub {
        if let Some(sb) = u.sub {
            let f = sb.forms;
            phrases.extend([f.singular, f.dual, f.plural, f.accusative]);
            phrases.extend(sb.en.iter().flat_map(|e| [e.singular, e.plural]));
        }
    } else {
        if let Some(f) = u.forms {
            phrases.extend([f.singular, f.dual, f.plural, f.accusative]);
            phrases.extend(f.one);
        }
        phrases.extend(u.en.iter().flat_map(|e| [e.singular, e.plural]));
        phrases.extend(u.aliases.iter().copied());
    }
    let mut v: Vec<String> = phrases.iter().flat_map(|p| p.split(' ')).map(fold).collect();
    if !sub && let Some(c) = u.code {
        v.push(c.to_ascii_lowercase());
    }
    v
}

/// Spellings the catalog does not list, mapped to the one it does.
fn canonical(w: &str) -> &str {
    match w {
        "اميركي" => "امريكي",
        "اميركيه" => "امريكيه",
        "فلسا" | "فلوس" => "فلس",
        x => x,
    }
}

fn unit_word(w: &str) -> Option<Tok> {
    let w = canonical(w);
    let first = |phrase: &str| phrase.split(' ').next().map(fold).as_deref() == Some(w);
    for u in UNITS.iter() {
        if names(u, false).iter().any(|n| n == w) {
            return Some(Tok::Unit { sub: false, dual: u.forms.is_some_and(|f| first(f.dual)) });
        }
        if names(u, true).iter().any(|n| n == w) {
            return Some(Tok::Unit { sub: true, dual: u.sub.is_some_and(|s| first(s.forms.dual)) });
        }
    }
    if SUB_WORDS.contains(&w) {
        return Some(Tok::Unit { sub: true, dual: false });
    }
    EXTRA_UNITS.contains(&w).then_some(Tok::Unit { sub: false, dual: false })
}

/// The catalog units consistent with every currency word: each major word must be one
/// of the unit's names, each subunit word one of its subunit's names (subunit words
/// the catalog does not know, like "fils" variants, constrain nothing). `None` = the
/// words contradict each other ("دينار سعودي").
fn candidates(major: &[String], sub: &[String]) -> Option<Vec<&'static Unit>> {
    if major.is_empty() && sub.is_empty() {
        return Some(Vec::new());
    }
    let known_sub = |w: &String| UNITS.iter().any(|u| names(u, true).contains(w));
    let v: Vec<&'static Unit> = UNITS
        .iter()
        .filter(|u| u.code.is_some())
        .filter(|u| {
            let (m, s) = (names(u, false), names(u, true));
            major.iter().all(|w| m.contains(w)) && sub.iter().filter(|w| known_sub(w)).all(|w| s.contains(w))
        })
        .collect();
    // A word the catalog does not know (rupees): the currency is unknown, not absent.
    // Every word known but no unit fits them all ("دينار سعودي"): contradictory, None.
    let known = |w: &String| UNITS.iter().any(|u| names(u, false).contains(w) || names(u, true).contains(w));
    if v.is_empty() && !major.iter().all(known) {
        return Some(Vec::new());
    }
    (!v.is_empty()).then_some(v)
}

fn word_tok(w: &str) -> Option<Tok> {
    if w.is_empty() {
        return Some(Tok::Filler);
    }
    if matches!(w, "و" | "and") {
        return Some(Tok::And);
    }
    if FILLERS.contains(&w) {
        return Some(Tok::Filler);
    }
    if matches!(w, "مائه" | "مئه" | "مائة" | "hundred") {
        return Some(Tok::Hundred);
    }
    if let Some((_, v)) = AR_SMALL.iter().chain(EN_SMALL).find(|(k, _)| *k == w) {
        return Some(Tok::Small(*v));
    }
    if let Some((_, p, d)) = AR_SCALES.iter().find(|(k, _, _)| *k == w) {
        return Some(Tok::Scale { pow: *p, form: *d });
    }
    match w {
        "thousand" => return Some(Tok::Scale { pow: 1, form: Form::Plain }),
        "million" => return Some(Tok::Scale { pow: 2, form: Form::Plain }),
        "billion" => return Some(Tok::Scale { pow: 3, form: Form::Plain }),
        "trillion" => return Some(Tok::Scale { pow: 4, form: Form::Plain }),
        _ => {}
    }
    unit_word(w)
}

/// Tokenise one word: try it whole, then without a leading "و" (وخمسون), then English
/// hyphenated tens ("twenty-one").
fn tokens(word: &str, out: &mut Vec<Tok>) -> Option<()> {
    let w = fold(word.trim_matches(|c: char| matches!(c, '.' | '،' | ',' | ':' | '(' | ')' | '-' | '/' | '«' | '»' | '"')));
    // Folding drops tanween, which is what tells «ألفاً» (one thousand, accusative) from
    // «ألفا» (two thousand, construct dual): read it from the raw word.
    let tanween = word.contains('\u{064B}');
    let mark = |t: Tok| match t {
        Tok::Scale { pow, form: Form::Acc } if tanween => Tok::Scale { pow, form: Form::AccOne },
        t => t,
    };
    if let Some(t) = word_tok(&w) {
        out.push(mark(t));
        return Some(());
    }
    if let Some(rest) = w.strip_prefix('و')
        && let Some(t) = word_tok(rest)
    {
        out.push(Tok::And);
        out.push(mark(t));
        return Some(());
    }
    if w.contains('-') {
        for p in w.split('-') {
            out.push(word_tok(p)?);
        }
        return Some(());
    }
    None
}

/// A number token and whether a joiner ("و", "and") came right before it.
type Num = (Tok, bool);

/// One group 1..=999 at the front of `t`: [hundreds] [rest], where hundreds is a fused
/// word (ثلاثمائة, مائتان), "N مائة"/"N hundred" with no joiner inside, or مائة alone; rest
/// is a teen/ten/unit, "unit و ten" (خمسة وعشرون), "ten unit" (twenty one), or "unit عشر"
/// (ثلاثة عشر). English puts the ten first, Arabic the unit first; each only its own
/// order. Returns (value, tokens used); anything else is not a group.
fn group(t: &[Num], en: bool, after_scale: bool) -> Option<(u128, usize)> {
    let small = |i: usize| match t.get(i) {
        Some((Tok::Small(v), j)) => Some((*v, *j)),
        _ => None,
    };
    let hundred_at = |i: usize| matches!(t.get(i), Some((Tok::Hundred, false)));
    let (mut v, mut i) = (0u128, 0usize);
    match (small(0), t.first()) {
        (Some((h, _)), _) if h >= 100 && h % 100 == 0 => (v, i) = (h, 1),
        (Some((d, _)), _) if (1..=9).contains(&d) && hundred_at(1) => (v, i) = (d * 100, 2),
        // A bare "hundred" after a scale ("One Thousand Hundred") is not English: refused.
        (_, Some((Tok::Hundred, _))) if en && after_scale => return None,
        (_, Some((Tok::Hundred, _))) => (v, i) = (100, 1),
        _ => {}
    }
    match small(i) {
        Some((x, _)) if en && (20..=90).contains(&x) && x % 10 == 0 => {
            v += x;
            i += 1;
            // English "twenty one": a unit straight after the ten, no joiner.
            if let Some((u, false)) = small(i)
                && (1..=9).contains(&u)
            {
                v += u;
                i += 1;
            }
        }
        Some((u, _)) if (1..=9).contains(&u) => {
            v += u;
            i += 1;
            match small(i).filter(|_| !en) {
                // Arabic "خمسة وعشرون": unit, joiner, ten.
                Some((x, true)) if (20..=90).contains(&x) && x % 10 == 0 => {
                    v += x;
                    i += 1;
                }
                // Arabic teens "ثلاثة عشر", "أحد عشر": unit then عشر with no joiner.
                Some((10, false)) => {
                    v += 10;
                    i += 1;
                }
                _ => {}
            }
        }
        Some((x, _)) if (10..=19).contains(&x) || (!en && (20..=90).contains(&x) && x % 10 == 0) => {
            v += x;
            i += 1;
        }
        _ => {}
    }
    (i > 0 && v > 0).then_some((v, i))
}

/// The value of one run of number tokens, by a strict grammar:
/// `number := zero | (group? scale)* group?` with scales strictly decreasing, each scale
/// form taking only its own counts ([`Form`]), and after a scale only smaller parts:
/// in Arabic each part after a scale starts with «و» («مليون وواحد»; «مليون واحد» and
/// «مليون ألف» are refused), in English a scale with no count may only come first
/// ("Million Thousand" is refused). Anything else: `None`, never a guess.
fn value(toks: &[Tok], en: bool) -> Option<u128> {
    let mut t: Vec<Num> = Vec::new();
    let mut joined = false;
    for x in toks {
        match x {
            Tok::And => joined = true,
            Tok::Filler | Tok::Unit { .. } => {}
            x => {
                t.push((*x, joined));
                joined = false;
            }
        }
    }
    if t.is_empty() {
        return None;
    }
    if t.iter().any(|(x, _)| *x == Tok::Small(0)) {
        return (t.len() == 1).then_some(0);
    }
    let (mut total, mut i, mut last_pow) = (0u128, 0usize, u32::MAX);
    while i < t.len() {
        let after_scale = last_pow != u32::MAX;
        if after_scale && !en && !t[i].1 {
            return None;
        }
        let (g, used) = group(&t[i..], en, after_scale).map_or((None, 0), |(v, n)| (Some(v), n));
        i += used;
        match t.get(i) {
            Some((Tok::Scale { pow, form }, _)) => {
                if *pow >= last_pow {
                    return None;
                }
                let n = match (form, g) {
                    (Form::Plain, Some(g)) => g,
                    // No count: "ألف" = one thousand, only first (or joined, in Arabic).
                    (Form::Plain, None) if !after_scale || !en => 1,
                    (Form::Acc, None) | (Form::Dual, None) => 2,
                    (Form::AccOne, None) => 1,
                    (Form::Acc | Form::AccOne, Some(g)) if (11..=99).contains(&(g % 100)) => g,
                    (Form::Plural, Some(g)) if (3..=10).contains(&(g % 100)) => g,
                    _ => return None,
                };
                total = total.checked_add(n.checked_mul(1000u128.checked_pow(*pow)?)?)?;
                last_pow = *pow;
                i += 1;
            }
            // The last group (units below the smallest scale), then nothing else.
            None => total = total.checked_add(g?)?,
            Some(_) => return None,
        }
    }
    Some(total)
}

fn is_num(t: &Tok) -> bool {
    matches!(t, Tok::Small(_) | Tok::Hundred | Tok::Scale { .. })
}

/// Read an amount written in words (Arabic or English). `None` when any word is not
/// understood, the number words are ill-formed, the currency words contradict each
/// other, or no number word is present.
pub fn read_words(text: &str) -> Option<WordsAmount> {
    let mut toks = Vec::new();
    let (mut major_words, mut sub_words) = (Vec::new(), Vec::new());
    for w in text.split(|c: char| c.is_whitespace() || c == '\u{200F}' || c == '\u{200E}') {
        if w.is_empty() {
            continue;
        }
        let from = toks.len();
        tokens(w, &mut toks)?;
        if let Some(Tok::Unit { sub, .. }) = toks[from..].iter().find(|t| matches!(t, Tok::Unit { .. })) {
            let f = fold(w.trim_matches(|c: char| matches!(c, '.' | '،' | ',' | ':' | '(' | ')' | '-' | '/' | '«' | '»' | '"')));
            let f = canonical(f.strip_prefix('و').filter(|r| unit_word(r).is_some()).unwrap_or(&f)).to_string();
            if *sub { sub_words.push(f) } else { major_words.push(f) }
        }
    }
    let units = candidates(&major_words, &sub_words)?;
    // English or Arabic number grammar (they order tens and units differently).
    let en = !text.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c));
    // Segments: the number words before each currency word (the last one may have none).
    struct Seg {
        nums: Vec<Tok>,
        unit: Option<Tok>,
    }
    let mut segs = vec![Seg { nums: vec![], unit: None }];
    for t in toks {
        let last = segs.last_mut()?;
        match t {
            Tok::Unit { .. } if last.unit.is_none() => last.unit = Some(t),
            Tok::Unit { .. } => {} // an adjective after the currency word ("دينار عراقي")
            t if is_num(&t) && last.unit.is_some() => segs.push(Seg { nums: vec![t], unit: None }),
            t if is_num(&t) || t == Tok::And => last.nums.push(t),
            _ => {}
        }
    }
    let only_nums = |s: &Seg| s.nums.iter().copied().filter(is_num).collect::<Vec<_>>();
    // "دينار عراقي واحد": the count follows the noun. "ديناران": the noun is the count.
    for i in 0..segs.len() {
        let empty = only_nums(&segs[i]).is_empty();
        if empty && segs.get(i + 1).is_some_and(|n| only_nums(n) == [Tok::Small(1)] && n.unit.is_none()) {
            segs[i].nums = vec![Tok::Small(1)];
            segs[i + 1].nums.clear();
        } else if empty && matches!(segs[i].unit, Some(Tok::Unit { dual: true, .. })) {
            segs[i].nums = vec![Tok::Small(2)];
        }
    }
    let (mut major, mut minor) = (None, None);
    for s in &segs {
        if only_nums(s).is_empty() {
            continue;
        }
        let v = value(&s.nums, en)?;
        match s.unit {
            Some(Tok::Unit { sub: true, .. }) if minor.is_none() => minor = Some(v),
            Some(Tok::Unit { sub: false, .. }) if major.is_none() && minor.is_none() => major = Some(v),
            None if major.is_none() && minor.is_none() => major = Some(v),
            // Numbers we cannot place (a second amount, a stray count): not understood.
            _ => return None,
        }
    }
    if major.is_none() && minor.is_none() {
        return None;
    }
    let currency_named = !major_words.is_empty() || !sub_words.is_empty();
    Some(WordsAmount { major: major.unwrap_or(0), minor, units, currency_named })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(s: &str) -> Option<(u128, Option<u128>)> {
        read_words(s).map(|w| (w.major, w.minor))
    }

    #[test]
    fn arabic() {
        assert_eq!(r("فقط مليون وخمسمائة ألف دينار عراقي لا غير"), Some((1_500_000, None)));
        assert_eq!(r("ألفان وخمسمائة ريال سعودي"), Some((2_500, None)));
        assert_eq!(r("مائتا ألف ريال"), Some((200_000, None)));
        assert_eq!(r("ثلاثة آلاف"), Some((3_000, None)));
        assert_eq!(r("أحد عشر ألفاً"), Some((11_000, None)));
        assert_eq!(r("ثلاث مائة وخمسون الف دينار"), Some((350_000, None)), "spelled apart, no hamza");
        assert_eq!(r("مليون وألف وخمسة ريالات"), Some((1_001_005, None)));
        assert_eq!(r("ألف وخمسمائة دينار عراقي ومائة وخمسة وعشرون فلساً"), Some((1_500, Some(125))));
        assert_eq!(r("خمسون هللة"), Some((0, Some(50))));
        assert_eq!(r("مليون وخمسمائة ألف دينار مزور"), None, "an unknown word is never skipped");
        assert_eq!(r("دينار عراقي"), None, "no number word");
        assert_eq!(r("اثنا عشر مليارا وثلاثمائة ألف"), Some((12_000_300_000, None)));
        assert_eq!(r("مائة وخمسة"), Some((105, None)));
    }

    /// Dual and construct forms of the scales are two, not one.
    #[test]
    fn dual_scales() {
        for (w, v) in [
            ("ألفا دينار", 2_000),
            ("ألفان", 2_000),
            ("ألفين", 2_000),
            ("ألفي دينار", 2_000),
            ("مليونا دينار", 2_000_000),
            ("مليونان", 2_000_000),
            ("مليونين", 2_000_000),
            ("مليوني دينار", 2_000_000),
            ("مليارا", 2_000_000_000),
            ("أحد عشر ألفاً", 11_000),
            ("خمسة وعشرون مليونًا", 25_000_000),
            ("مائة وثلاثة آلاف", 103_000),
            ("مليون وألف", 1_001_000),
            ("مليون وواحد", 1_000_001),
            ("ألفان وخمسمائة", 2_500),
            // Tanween written: the accusative singular, one thousand / million.
            ("ألفاً", 1_000),
            ("ألفًا", 1_000),
            ("مليوناً", 1_000_000),
            ("وقدره ألفاً دينار", 1_000),
            ("خمسة عشر ألفاً", 15_000),
        ] {
            assert_eq!(r(w), Some((v, None)), "{w}");
        }
    }

    /// Every ill-formed sequence is `None` (flag, never guess).
    #[test]
    fn ill_formed_is_none() {
        for bad in [
            "Twelve Hundred",
            "Five Three",
            "ألف مليون",
            "خمسة ثلاثة",
            "مليون مليون",
            "ألفان ألف",
            "خمسة ألفان",
            "ثلاثة ومائة",
            "Twenty Thirty",
            "One Hundred Two Hundred",
            "عشرون خمسة",
            "Five and Twenty",
            "خمسة عشرون",
            "صفر وخمسة",
            "Thousand Million Dinars",
            "خمسون ألف دينار وخمسة",
            "مليون واحد",
            "مليون ألف",
            "Million Thousand",
            "One Thousand Hundred",
            "One Million Hundred Dinars",
            "ثلاثة ألفاً",
            "One Million Thousand",
            "ثلاثة ألفا",
            "خمسون آلاف",
            "آلاف",
            "خمسة ألفان",
            "ثلاثة ألفي",
        ] {
            assert_eq!(r(bad), None, "{bad}");
        }
    }

    #[test]
    fn currency_is_every_word_not_the_first_match() {
        let codes = |s: &str| read_words(s).unwrap().units.iter().filter_map(|u| u.code).collect::<Vec<_>>();
        assert_eq!(codes("مائة ريال عماني"), vec!["OMR"]);
        assert_eq!(codes("مائة ريال سعودي"), vec!["SAR"]);
        assert_eq!(codes("مائة دينار عراقي"), vec!["IQD"]);
        assert!(codes("مائة ريال").len() > 1, "ريال alone is ambiguous");
        assert!(codes("مائة").is_empty(), "no currency named");
        assert_eq!(codes("خمسون هللة"), vec!["SAR"]);
        assert_eq!(read_words("مائة دينار سعودي"), None, "contradicting currency words");
        // A currency the catalog does not know is named, not dropped.
        let w = read_words("One Hundred Rupees Only").unwrap();
        assert!(w.units.is_empty() && w.currency_named && w.major == 100);
        assert!(!read_words("مائة").unwrap().currency_named);
    }

    #[test]
    fn english() {
        assert_eq!(r("Say One Million Two Hundred Fifty Thousand Iraqi Dinars Only"), Some((1_250_000, None)));
        assert_eq!(r("Twenty-One Riyals"), Some((21, None)));
        assert_eq!(r("One Thousand Two Hundred Fifty Saudi Riyals and Seventy-Five Halalas"), Some((1_250, Some(75))));
    }

    #[test]
    fn round_trips_tafqit() {
        use crate::{Lang, Opts, tafqit};
        for n in [
            0u64,
            1,
            2,
            3,
            11,
            19,
            20,
            21,
            99,
            100,
            101,
            200,
            201,
            999,
            1000,
            1001,
            2000,
            2500,
            11000,
            200_000,
            274_500,
            1_001_005,
            999_999_999,
            12_345_678_901,
        ] {
            for lang in [Lang::Ar, Lang::En] {
                for unit in ["IQD", "none"] {
                    let w = tafqit(&n.to_string(), unit, &Opts { lang, ..Default::default() }).unwrap();
                    assert_eq!(r(&w), Some((u128::from(n), None)), "{w}");
                }
            }
        }
    }
}
