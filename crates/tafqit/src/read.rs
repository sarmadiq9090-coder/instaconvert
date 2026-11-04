//! Words → number, for checking an amount written in words against its figures.
//!
//! Strict on purpose: every word must be a number word, a joiner ("و", "and"), a known
//! filler ("فقط", "لا غير", "only", "say") or a currency/subunit word. Anything else
//! (a misread word, a typo) makes the whole reading `None`, so the check reports "could
//! not read the words" instead of comparing a guess.

use crate::{UNITS, Unit};

/// An amount read from words: whole units, and subunits when written ("… وخمسون فلساً").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WordsAmount {
    pub major: u128,
    pub minor: Option<u128>,
    /// The unit a currency word named, if any.
    pub unit: Option<&'static Unit>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tok {
    /// 0..=999 pieces that add up.
    Small(u128),
    /// A bare hundred word after a unit ("ثلاث مائة"): multiplies the units before it.
    Hundred,
    /// ×1000^k; `dual` = "ألفان" (two thousand by itself).
    Scale {
        pow: u32,
        dual: bool,
    },
    /// Currency word; `sub` = a subunit (فلس، هللة، cents); `dual` = the word itself means two (ديناران).
    Unit {
        sub: bool,
        dual: bool,
        unit: Option<&'static Unit>,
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

const AR_SCALES: &[(&str, u32, bool)] = &[
    ("الف", 1, false),
    ("الفا", 1, false),
    ("الاف", 1, false),
    ("الفان", 1, true),
    ("الفين", 1, true),
    ("مليون", 2, false),
    ("مليونا", 2, false),
    ("ملايين", 2, false),
    ("مليونان", 2, true),
    ("مليونين", 2, true),
    ("مليار", 3, false),
    ("مليارا", 3, false),
    ("مليارات", 3, false),
    ("ملياران", 3, true),
    ("مليارين", 3, true),
    ("تريليون", 4, false),
    ("تريليونا", 4, false),
    ("تريليونات", 4, false),
    ("تريليونان", 4, true),
    ("تريليونين", 4, true),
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
    &["فقط", "لا", "غير", "لاغير", "only", "say", "lt", "rupees", "a", "an", "the", "of", "total", "amount", "المبلغ", "مبلغ", "وقدره", "قدره", "فقط:"];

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

fn unit_word(w: &str) -> Option<Tok> {
    let has = |phrase: &str| phrase.split(' ').any(|p| fold(p) == w);
    let first = |phrase: &str| phrase.split(' ').next().map(fold).as_deref() == Some(w);
    for u in UNITS.iter() {
        let cur = u.code.map(|_| u);
        if let Some(f) = u.forms
            && [f.singular, f.dual, f.plural, f.accusative].into_iter().chain(f.one).any(has)
        {
            return Some(Tok::Unit { sub: false, dual: first(f.dual), unit: cur });
        }
        if let Some(e) = u.en
            && [e.singular, e.plural].into_iter().any(has)
        {
            return Some(Tok::Unit { sub: false, dual: false, unit: cur });
        }
        if let Some(sb) = u.sub {
            let f = sb.forms;
            if [f.singular, f.dual, f.plural, f.accusative].into_iter().any(has) || sb.en.is_some_and(|e| has(e.singular) || has(e.plural)) {
                return Some(Tok::Unit { sub: true, dual: first(f.dual), unit: None });
            }
        }
    }
    if SUB_WORDS.contains(&w) {
        return Some(Tok::Unit { sub: true, dual: false, unit: None });
    }
    EXTRA_UNITS.contains(&w).then_some(Tok::Unit { sub: false, dual: false, unit: None })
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
        return Some(Tok::Scale { pow: *p, dual: *d });
    }
    match w {
        "thousand" => return Some(Tok::Scale { pow: 1, dual: false }),
        "million" => return Some(Tok::Scale { pow: 2, dual: false }),
        "billion" => return Some(Tok::Scale { pow: 3, dual: false }),
        "trillion" => return Some(Tok::Scale { pow: 4, dual: false }),
        _ => {}
    }
    unit_word(w)
}

/// Tokenise one word: try it whole, then without a leading "و" (وخمسون), then English
/// hyphenated tens ("twenty-one").
fn tokens(word: &str, out: &mut Vec<Tok>) -> Option<()> {
    let w = fold(word.trim_matches(|c: char| matches!(c, '.' | '،' | ',' | ':' | '(' | ')' | '-' | '/' | '«' | '»' | '"')));
    if let Some(t) = word_tok(&w) {
        out.push(t);
        return Some(());
    }
    if let Some(rest) = w.strip_prefix('و')
        && let Some(t) = word_tok(rest)
    {
        out.push(Tok::And);
        out.push(t);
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

/// Sum of one run of number tokens ("مليون ومائتان وخمسون ألفاً").
fn value(toks: &[Tok]) -> Option<u128> {
    let (mut total, mut cur) = (0u128, 0u128);
    let mut saw = false;
    let mut prev: Option<Tok> = None;
    for t in toks {
        match *t {
            Tok::Small(v) => {
                cur = cur.checked_add(v)?;
                saw = true;
            }
            Tok::Hundred => {
                // "ثلاث مائة" (no "و" between): 3 × 100; "مائة" alone or after "و": 100.
                let after_unit = matches!(prev, Some(Tok::Small(v)) if (1..=9).contains(&v));
                if after_unit {
                    let u = cur % 10;
                    cur = cur - u + u * 100;
                } else {
                    cur = cur.checked_add(100)?;
                }
                saw = true;
            }
            Tok::Scale { pow, dual } => {
                let k = 1000u128.checked_pow(pow)?;
                let n = if dual {
                    2
                } else if cur == 0 {
                    1
                } else {
                    cur
                };
                total = total.checked_add(n.checked_mul(k)?)?;
                cur = 0;
                saw = true;
            }
            Tok::And | Tok::Filler | Tok::Unit { .. } => {}
        }
        prev = Some(*t);
    }
    saw.then(|| total + cur)
}

fn is_num(t: &Tok) -> bool {
    matches!(t, Tok::Small(_) | Tok::Hundred | Tok::Scale { .. })
}

/// Read an amount written in words (Arabic or English). `None` when any word is not
/// understood, or no number word is present.
pub fn read_words(text: &str) -> Option<WordsAmount> {
    let mut toks = Vec::new();
    for w in text.split(|c: char| c.is_whitespace() || c == '\u{200F}' || c == '\u{200E}') {
        if w.is_empty() {
            continue;
        }
        tokens(w, &mut toks)?;
    }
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
            t if is_num(&t) => last.nums.push(t),
            _ => {}
        }
    }
    // "دينار عراقي واحد": the count follows the noun. "ديناران": the noun is the count.
    for i in 0..segs.len() {
        let empty = !segs[i].nums.iter().any(is_num);
        if empty && segs.get(i + 1).is_some_and(|n| n.nums == [Tok::Small(1)] && n.unit.is_none()) {
            segs[i].nums = vec![Tok::Small(1)];
            segs[i + 1].nums.clear();
        } else if empty && matches!(segs[i].unit, Some(Tok::Unit { dual: true, .. })) {
            segs[i].nums = vec![Tok::Small(2)];
        }
    }
    let (mut major, mut minor, mut unit) = (None, None, None);
    for s in &segs {
        if !s.nums.iter().any(is_num) {
            continue;
        }
        let v = value(&s.nums)?;
        match s.unit {
            Some(Tok::Unit { sub: true, .. }) if minor.is_none() => minor = Some(v),
            Some(Tok::Unit { sub: false, unit: u, .. }) if major.is_none() => {
                major = Some(v);
                unit = u;
            }
            None if major.is_none() && minor.is_none() => major = Some(v),
            // Numbers we cannot place (a second amount, a stray count): not understood.
            _ => return None,
        }
    }
    if major.is_none() && minor.is_none() {
        return None;
    }
    Some(WordsAmount { major: major.unwrap_or(0), minor, unit })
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
