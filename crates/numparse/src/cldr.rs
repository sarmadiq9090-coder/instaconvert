//! Which characters a number may be written with, by locale, from the CLDR number symbols
//! (decimal, group, minus, plus and percent signs, per digit system; `cldr_symbols.rs`, generated
//! by `crates/numparse/cldr/gen_symbols.py`).
//!
//! `number_charset` picks the locale a numeric cell is written in (its digit system, then the
//! locales its column's currency points to, else the market's) and lists every character of the
//! cell that is not a digit of that system or part of one of that locale's symbols. The parser
//! reads past some of them (spaces, `'`, `−`, direction marks); here none goes unreported.
//! Direction marks count as part of a symbol only where CLDR puts them: ALM in the Arabic minus
//! «؜-», LRM in the Arabic-script locales' Latin minus «‎-», RLM in the Sorani minus «‏-».

use crate::amount::CURRENCY_TOKENS;
use crate::script::{DigitScript, digit_value, is_bidi_mark, script_of};

/// A CLDR numbering system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum System {
    /// 0–9.
    Latn,
    /// Arabic-Indic ٠–٩.
    Arab,
    /// Extended Arabic-Indic ۰–۹.
    Arabext,
}

impl System {
    fn of(s: DigitScript) -> Self {
        match s {
            DigitScript::Western => Self::Latn,
            DigitScript::ArabicIndic => Self::Arab,
            DigitScript::Extended => Self::Arabext,
        }
    }

    /// The digits, for messages.
    pub fn digits(self) -> &'static str {
        match self {
            Self::Latn => "0–9",
            Self::Arab => "٠–٩",
            Self::Arabext => "۰–۹",
        }
    }
}

/// One locale's number symbols in one numbering system (CLDR `symbols-numberSystem-*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Symbols {
    pub locale: &'static str,
    pub system: System,
    pub decimal: &'static str,
    pub group: &'static str,
    pub minus: &'static str,
    pub plus: &'static str,
    pub percent: &'static str,
    /// The accounting format writes negatives in parentheses.
    pub paren_negative: bool,
}

/// The CLDR symbols of `locale` (e.g. "ar-IQ") in `system`; a regional locale missing from the
/// table falls back to its language ("ar-KW" → "ar").
pub fn symbols(locale: &str, system: System) -> Option<&'static Symbols> {
    let find = |l: &str| crate::cldr_symbols::SYMBOLS.iter().find(|s| s.locale.eq_ignore_ascii_case(l) && s.system == system);
    find(locale).or_else(|| locale.split_once('-').and_then(|(lang, _)| find(lang)))
}

/// The locales a column's currency points to, most likely first.
pub fn locales_for(currency: Option<&str>) -> &'static [&'static str] {
    let code = currency.map(str::to_ascii_uppercase);
    match code.as_deref() {
        Some("IQD") => &["ar-IQ", "ckb", "en"],
        Some("SAR") => &["ar-SA", "en"],
        Some("AED") => &["ar-AE", "en"],
        Some("KWD") => &["ar-KW", "en"],
        Some("JOD") => &["ar-JO", "en"],
        Some("QAR") => &["ar-QA", "en"],
        Some("BHD") => &["ar-BH", "en"],
        Some("OMR") => &["ar-OM", "en"],
        Some("EGP") => &["ar-EG", "en"],
        Some("SYP") => &["ar-SY", "en"],
        Some("LBP") => &["ar-LB", "fr", "en"],
        Some("YER") => &["ar-YE", "en"],
        Some("SDG") => &["ar-SD", "en"],
        Some("LYD") => &["ar-LY", "en"],
        Some("TND") => &["ar-TN", "fr"],
        Some("DZD") => &["ar-DZ", "fr"],
        Some("MAD") => &["ar-MA", "fr"],
        Some("TRY") => &["tr", "en"],
        Some("EUR") => &["de", "fr", "es", "it", "nl", "en"],
        Some("CHF") => &["de-CH", "fr-CH", "en"],
        Some("GBP") => &["en-GB"],
        Some("IRR") => &["fa"],
        Some("PKR") => &["ur", "en"],
        _ => &[],
    }
}

/// The market's locales for a digit system, when the currency says nothing about it.
fn market(system: System) -> &'static [&'static str] {
    match system {
        System::Latn => &["en", "ar"],
        System::Arab => &["ar", "ckb"],
        System::Arabext => &["fa", "ur"],
    }
}

/// What a numeric cell is written with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Charset {
    /// The locale the cell fits best.
    pub locale: &'static str,
    pub system: System,
    /// Characters that are neither digits of `system` nor part of a symbol of `locale`, in
    /// order, each once (direction marks are in `stray_marks`).
    pub foreign: Vec<char>,
    /// Direction marks (LRM, RLM, ALM, embeddings, isolates) that are not part of a symbol.
    pub stray_marks: Vec<char>,
}

impl Charset {
    pub fn ok(&self) -> bool {
        self.foreign.is_empty() && self.stray_marks.is_empty()
    }

    /// The foreign characters for a reader: each with its code point («' U+0027», «U+0020»).
    pub fn foreign_text(&self) -> String {
        self.foreign
            .iter()
            .map(|c| if c.is_whitespace() || c.is_control() { format!("U+{:04X}", u32::from(*c)) } else { format!("{c} U+{:04X}", u32::from(*c)) })
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The locale for a reader: its tag and digits ("ar-IQ ٠–٩").
    pub fn label(&self) -> String {
        format!("{} {}", self.locale, self.system.digits())
    }
}

/// Spaces that look alike in print: a locale grouping with one of them takes any.
const SPACE_LIKE: [char; 5] = [' ', '\u{00A0}', '\u{2009}', '\u{202F}', '\u{2007}'];

/// Spaces around a number and its currency (the parser's set).
const SPACES: [char; 7] = [' ', '\u{00A0}', '\u{2009}', '\u{202F}', '\t', '\r', '\n'];

/// The cell without the currency words the parser takes and one side marker (Dr/Cr,
/// Debit/Credit, «مدين»/«دائن», or a single letter) at its end or start, trimmed. The parser
/// reads that marker as the amount's side (`side`), never as part of the number; whether the
/// column confirms it is the numbers check's question (`num_unconfirmed_letter`, `num_wrong_side`).
fn core(raw: &str) -> Vec<char> {
    let mut s = raw.to_string();
    for t in CURRENCY_TOKENS {
        s = s.replace(t, " ");
    }
    let t = s.trim_matches(&SPACES[..]);
    let t = if let Some(n) = crate::side::mark_at_end(t) {
        &t[..t.len() - n]
    } else if let Some(n) = crate::side::mark_at_start(t) {
        &t[n..]
    } else {
        t
    };
    t.trim_matches(&SPACES[..]).chars().collect()
}

/// (foreign, stray marks) of `cs` against one locale's symbols.
fn scan(cs: &[char], sym: &Symbols) -> (Vec<char>, Vec<char>) {
    let mut tokens: Vec<Vec<char>> = Vec::new();
    for s in [sym.decimal, sym.group, sym.minus, sym.plus, sym.percent] {
        tokens.push(s.chars().collect());
        // The symbol without its direction marks: text often loses them.
        tokens.push(s.chars().filter(|c| !is_bidi_mark(*c)).collect());
    }
    let group: Vec<char> = sym.group.chars().collect();
    if group.len() == 1 && SPACE_LIKE.contains(&group[0]) {
        tokens.extend(SPACE_LIKE.iter().map(|c| vec![*c]));
    }
    if sym.paren_negative {
        tokens.extend([vec!['('], vec![')']]);
    }
    tokens.retain(|t| !t.is_empty());
    tokens.sort_by_key(|t| std::cmp::Reverse(t.len()));
    let (mut foreign, mut stray) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < cs.len() {
        if digit_value(cs[i]).is_some_and(|(_, s)| System::of(s) == sym.system) {
            i += 1;
            continue;
        }
        if let Some(t) = tokens.iter().find(|t| cs[i..].starts_with(t)) {
            i += t.len();
            continue;
        }
        let c = cs[i];
        let list = if is_bidi_mark(c) { &mut stray } else { &mut foreign };
        if !list.contains(&c) {
            list.push(c);
        }
        i += 1;
    }
    (foreign, stray)
}

/// The characters of a numeric cell against the CLDR symbols of its locale. `None` when the cell
/// has no digits or mixes digit systems (the parser reports that).
pub fn number_charset(raw: &str, currency: Option<&str>) -> Option<Charset> {
    let system = System::of(script_of(raw)?.ok()?);
    let cs = core(raw);
    let by_currency = locales_for(currency).iter().filter_map(|l| symbols(l, system)).collect::<Vec<_>>();
    let candidates = if by_currency.is_empty() { market(system).iter().filter_map(|l| symbols(l, system)).collect() } else { by_currency };
    candidates
        .into_iter()
        .map(|sym| {
            let (foreign, stray_marks) = scan(&cs, sym);
            Charset { locale: sym.locale, system, foreign, stray_marks }
        })
        .min_by_key(|c| c.foreign.len() + c.stray_marks.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(raw: &str, cur: Option<&str>) -> Charset {
        number_charset(raw, cur).unwrap_or_else(|| panic!("{raw:?}"))
    }

    #[test]
    fn the_table_has_the_market_locales() {
        let ar = symbols("ar-IQ", System::Arab).unwrap();
        assert_eq!((ar.decimal, ar.group, ar.minus, ar.percent), ("\u{066B}", "\u{066C}", "\u{061C}-", "\u{066A}\u{061C}"));
        assert_eq!(symbols("ar", System::Latn).unwrap().minus, "\u{200E}-");
        assert_eq!(symbols("ckb", System::Arab).unwrap().minus, "\u{200F}-");
        assert_eq!(symbols("en", System::Latn).unwrap().group, ",");
        assert_eq!(symbols("fr", System::Latn).unwrap().group, "\u{202F}");
        // A region missing from the table falls back to its language.
        assert_eq!(symbols("ar-XX", System::Arab).unwrap().locale, "ar");
        assert!(symbols("en", System::Arab).is_none());
    }

    #[test]
    fn clean_cells_fit_their_locale() {
        for (raw, cur, locale) in [
            ("1,234,567.50", None, "en"),
            ("-125,000", Some("IQD"), "ar-IQ"),
            ("(1,250.00)", Some("USD"), "en"),
            ("1,000 IQD", Some("IQD"), "ar-IQ"),
            ("25000 دينار", None, "en"),
            ("٣٤١٬٠٠٠٫٥٠", None, "ar"),
            ("\u{061C}-٥٨٩٬٠٠٠", Some("IQD"), "ar-IQ"),
            ("\u{200F}-١٢٥", Some("IQD"), "ckb"),
            ("\u{200E}-1,250", Some("SAR"), "ar-SA"),
            ("١٥٫٥\u{066A}\u{061C}", None, "ar"),
            ("1.234,56", Some("EUR"), "de"),
            ("1\u{202F}234,56", Some("EUR"), "fr"),
            ("1'234.50", Some("CHF"), "de-CH"),
            ("۱۲۳٫۴", None, "fa"),
            ("1,000 Dr", None, "en"),
        ] {
            let c = check(raw, cur);
            assert!(c.ok(), "{raw:?}: {c:?}");
            assert_eq!(c.locale, locale, "{raw:?}");
        }
    }

    #[test]
    fn anything_else_is_listed_never_dropped() {
        // Western separators with Arabic-Indic digits.
        let c = check("١٢,٥٠٠.٥", None);
        assert_eq!((c.locale, c.foreign.clone()), ("ar", vec![',', '.']));
        // Arabic separators with Western digits.
        assert_eq!(check("12٬500", None).foreign, vec!['\u{066C}']);
        // A space inside a number where groups are commas: two numbers may have been joined.
        assert_eq!(check("1 000 000", None).foreign, vec![' ']);
        assert_eq!(check("25 000", Some("IQD")).foreign, vec![' ']);
        // An apostrophe group or a U+2212 minus outside the locales that use them.
        assert_eq!(check("1'234", None).foreign, vec!['\'']);
        assert_eq!(check("\u{2212}7", None).foreign, vec!['\u{2212}']);
        // Parentheses where the accounting format has none.
        assert_eq!(check("(١٢٥)", Some("IQD")).foreign, vec!['(', ')']);
        // A direction mark that is not part of a symbol.
        let c = check("\u{200F}1,000", None);
        assert!(c.foreign.is_empty());
        assert_eq!(c.stray_marks, vec!['\u{200F}']);
        assert_eq!(check("1,0\u{202B}00", None).stray_marks, vec!['\u{202B}']);
        // ALM on its own, away from the minus.
        assert_eq!(check("٥٨٩\u{061C}٬٠٠٠", None).stray_marks, vec!['\u{061C}']);
        // Shown with code points.
        assert_eq!(check("1 000'5", None).foreign_text(), "U+0020, ' U+0027");
        assert_eq!(check("١,٥", None).label(), "ar ٠–٩");
    }

    /// The side markers the parser reads (numparse::side) are not characters of the number.
    #[test]
    fn side_markers_are_not_foreign() {
        for raw in ["200 Dr", "200 CR", "1,250.00 Cr.", "Dr 200", "DEBIT 1,000", "1,000 credit", "200Dr", "500 C", "D 500"] {
            assert!(check(raw, None).foreign.is_empty(), "{raw}");
        }
        for raw in ["٢٠٠ مدين", "مدين ٢٠٠", "١٬٠٠٠ دائن", "٥٠٠ م", "د ٥٠٠", "٢٠٠ دائن د.ع"] {
            assert!(check(raw, Some("IQD")).foreign.is_empty(), "{raw}");
        }
        // Only one marker, and only a whole word: other letters are still listed.
        assert_eq!(check("200 Dr x", None).foreign, vec![' ', 'D', 'r', 'x']);
        assert_eq!(check("200 Drs", None).foreign, vec![' ', 'D', 'r', 's']);
        assert_eq!(check("1 000 Cr", None).foreign, vec![' ']);
    }

    #[test]
    fn no_digits_or_mixed_digits_are_the_parsers_business() {
        assert!(number_charset("IQD", None).is_none());
        assert!(number_charset("١٢3", None).is_none());
    }
}
