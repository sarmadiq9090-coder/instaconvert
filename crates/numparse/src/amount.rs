//! `parse_amount`: money in integer minor units, with every oddity reported.

use model::Money;

use crate::script::{DigitScript, digit_value, is_bidi_mark};

/// Same space set as tafket (NOT `char::is_whitespace`).
const SPACES: [char; 7] = [' ', '\u{00A0}', '\u{2009}', '\u{202F}', '\t', '\r', '\n'];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Issue {
    /// Western and Arabic-Indic digits in one token.
    MixedScripts,
    /// Grouping is not 1–3 digits then groups of exactly 3 (`1,2345`, `12,34,567`).
    BadGrouping,
    /// The decimal separator cannot be told from a grouping one (`1.234.567`, `1.234,5`).
    AmbiguousSeparator,
    /// LRM/RLM/ALM or other invisible direction marks were removed.
    BidiMarks,
    /// Sign given as trailing `-`, parentheses or Cr/Dr: read correctly, but worth a look.
    UnusualSign,
    /// More fraction digits than the currency allows (IQD 3, USD 2, JPY none).
    TooManyDecimals,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AmountError {
    Empty,
    /// Letters, stray symbols, two decimal points…
    NotANumber,
    TooLarge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Amount {
    pub money: Money,
    pub script: DigitScript,
    pub issues: Vec<Issue>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurrencyRules {
    /// Fraction digits the currency uses: its ISO 4217 minor unit (IQD 3, USD 2, JPY 0).
    pub decimals: u8,
}

/// ISO 4217 minor units of every active currency whose minor unit is not 2 digits
/// (list one, 2026). Any other code, and no code, uses 2. Codes with no minor unit
/// (XAU, XDR, XXX …) are not money on a statement and also fall back to 2.
pub const ISO_4217_NOT_TWO: &[(&str, u8)] = &[
    ("BHD", 3),
    ("BIF", 0),
    ("CLF", 4),
    ("CLP", 0),
    ("DJF", 0),
    ("GNF", 0),
    ("IQD", 3),
    ("ISK", 0),
    ("JOD", 3),
    ("JPY", 0),
    ("KMF", 0),
    ("KRW", 0),
    ("KWD", 3),
    ("LYD", 3),
    ("OMR", 3),
    ("PYG", 0),
    ("RWF", 0),
    ("TND", 3),
    ("UGX", 0),
    ("UYI", 0),
    ("UYW", 4),
    ("VND", 0),
    ("VUV", 0),
    ("XAF", 0),
    ("XOF", 0),
    ("XPF", 0),
];

/// Currencies whose minor unit exists on paper but is not used in practice, so statements
/// write whole units (Iraqi fils): one ',' or '.' before exactly three digits groups
/// thousands, and "1.000" is never read as one unit without a flag.
const WHOLE_UNITS_IN_PRACTICE: &[&str] = &["IQD"];

impl CurrencyRules {
    /// `ANY` (not an ISO code) is the parsers' own "any currency": up to 6 fraction digits.
    pub fn for_code(code: Option<&str>) -> Self {
        let decimals = match code.map(|c| c.trim().to_ascii_uppercase()) {
            Some(c) if c == "ANY" => 6,
            Some(c) => ISO_4217_NOT_TWO.iter().find(|(k, _)| *k == c).map_or(2, |(_, d)| *d),
            None => 2,
        };
        Self { decimals }
    }

    /// True for a currency written in whole units in practice (see `WHOLE_UNITS_IN_PRACTICE`).
    pub fn whole_units_in_practice(code: Option<&str>) -> bool {
        code.is_some_and(|c| WHOLE_UNITS_IN_PRACTICE.iter().any(|k| k.eq_ignore_ascii_case(c.trim())))
    }
}

/// Currency words and symbols that may sit beside an amount.
const CURRENCY_TOKENS: &[&str] = &["IQD", "USD", "SAR", "AED", "KWD", "EUR", "د.ع", "دينار", "$", "€", "ر.س"];

pub fn parse_amount(raw: &str, rules: CurrencyRules) -> Result<Amount, AmountError> {
    let mut issues = Vec::new();
    let mut s: String = String::with_capacity(raw.len());
    for c in raw.chars() {
        if SPACES.contains(&c) {
            continue;
        }
        if is_bidi_mark(c) {
            push(&mut issues, Issue::BidiMarks);
            continue;
        }
        s.push(c);
    }
    if s.is_empty() {
        return Err(AmountError::Empty);
    }
    for t in CURRENCY_TOKENS {
        if let Some(r) = s.strip_suffix(t) {
            s = r.to_string();
        } else if let Some(r) = s.strip_prefix(t) {
            s = r.to_string();
        }
    }
    // Sign.
    let mut neg = false;
    let upper = s.to_ascii_uppercase();
    if upper.ends_with("DR") || upper.ends_with("CR") {
        neg = upper.ends_with("DR");
        s.truncate(s.len() - 2);
        push(&mut issues, Issue::UnusualSign);
    }
    if let Some(inner) = s.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
        neg = true;
        s = inner.to_string();
        push(&mut issues, Issue::UnusualSign);
    }
    if let Some(r) = s.strip_prefix(['-', '\u{2212}']) {
        neg = !neg;
        s = r.to_string();
    } else if let Some(r) = s.strip_suffix(['-', '\u{2212}']) {
        neg = !neg;
        s = r.to_string();
        push(&mut issues, Issue::UnusualSign);
    } else if let Some(r) = s.strip_prefix('+') {
        s = r.to_string();
    }
    if s.is_empty() {
        return Err(AmountError::NotANumber);
    }

    // Tokenise into digits and separators.
    #[derive(Clone, Copy, PartialEq)]
    enum Sep {
        Comma, // , (ambiguous by itself)
        Dot,   // . (ambiguous by itself)
        Group, // ٬ U+066C, always grouping
        Dec,   // ٫ U+066B, always decimal
    }
    let mut digits: Vec<u8> = Vec::new();
    let mut seps: Vec<(usize, Sep)> = Vec::new(); // (position in digits, sep)
    let mut script: Option<DigitScript> = None;
    for c in s.chars() {
        if let Some((d, sc)) = digit_value(c) {
            match script {
                None => script = Some(sc),
                Some(x) if x != sc => push(&mut issues, Issue::MixedScripts),
                _ => {}
            }
            digits.push(d);
            continue;
        }
        let sep = match c {
            ',' => Sep::Comma,
            '.' => Sep::Dot,
            '\u{066C}' | '\u{2019}' | '\'' => Sep::Group,
            '\u{066B}' => Sep::Dec,
            _ => return Err(AmountError::NotANumber),
        };
        if seps.last().is_some_and(|(p, _)| *p == digits.len()) {
            return Err(AmountError::NotANumber); // two separators in a row
        }
        seps.push((digits.len(), sep));
    }
    let script = script.ok_or(AmountError::NotANumber)?;
    if seps.first().is_some_and(|(p, _)| *p == 0) || seps.last().is_some_and(|(p, _)| *p == digits.len()) {
        // ".5" is fine in tafket but on a statement a leading/trailing separator
        // usually means a lost digit ("35.13."): refuse.
        return Err(AmountError::NotANumber);
    }

    // Decide which separator (if any) is the decimal point.
    let n = digits.len();
    let dec_idx: Option<usize> = {
        let decs: Vec<usize> = seps.iter().enumerate().filter(|(_, (_, k))| *k == Sep::Dec).map(|(i, _)| i).collect();
        if decs.len() > 1 {
            return Err(AmountError::NotANumber);
        }
        if let Some(&i) = decs.first() {
            if i != seps.len() - 1 {
                return Err(AmountError::NotANumber);
            }
            Some(i)
        } else {
            let commas = seps.iter().filter(|(_, k)| *k == Sep::Comma).count();
            let dots = seps.iter().filter(|(_, k)| *k == Sep::Dot).count();
            let last = seps.len().checked_sub(1);
            match (commas, dots) {
                (0, 0) => None,
                (_, 0) => {
                    // Only commas: grouping. A single comma followed by 1–2 digits could be a decimal comma.
                    let (p, _) = seps[seps.len() - 1];
                    if commas == 1 && n - p != 3 {
                        push(&mut issues, Issue::AmbiguousSeparator);
                    }
                    None
                }
                (0, 1) => last,
                (0, _) => {
                    push(&mut issues, Issue::AmbiguousSeparator);
                    None
                }
                (_, _) => {
                    // Both: the last kind is the decimal, and it must appear once, at the end.
                    let (_, k) = seps[seps.len() - 1];
                    let same = seps.iter().filter(|(_, x)| *x == k).count();
                    if same != 1 {
                        return Err(AmountError::NotANumber);
                    }
                    if k == Sep::Comma {
                        push(&mut issues, Issue::AmbiguousSeparator); // 1.234,56 (European)
                    }
                    last
                }
            }
        }
    };

    let int_end = dec_idx.map_or(n, |i| seps[i].0);
    // Grouping check on the integer part.
    let groups: Vec<usize> = seps.iter().take(dec_idx.unwrap_or(seps.len())).map(|(p, _)| *p).collect();
    if !groups.is_empty() {
        let mut prev = 0;
        let mut ok = groups[0] >= 1 && groups[0] <= 3;
        for (j, &g) in groups.iter().enumerate() {
            if j > 0 && g - prev != 3 {
                ok = false;
            }
            prev = g;
        }
        if int_end - prev != 3 {
            ok = false;
        }
        if !ok {
            push(&mut issues, Issue::BadGrouping);
        }
    }
    let int_digits = &digits[..int_end];
    let frac_digits = &digits[int_end..];
    let significant = int_digits.iter().skip_while(|d| **d == 0).count();
    if significant > crate::MAX_INTEGER_DIGITS {
        return Err(AmountError::TooLarge);
    }
    if frac_digits.len() > usize::from(rules.decimals) && frac_digits.iter().skip(usize::from(rules.decimals)).any(|d| *d != 0) {
        push(&mut issues, Issue::TooManyDecimals);
    }
    if frac_digits.len() > 6 {
        return Err(AmountError::TooLarge);
    }
    let mut minor: i128 = 0;
    for d in int_digits.iter().chain(frac_digits) {
        minor = minor * 10 + i128::from(*d);
    }
    if neg {
        minor = -minor;
    }
    Ok(Amount { money: Money::new(minor, frac_digits.len() as u8), script, issues })
}

/// A plain non-negative integer (serial numbers): digits only, one script.
pub fn parse_int(raw: &str) -> Option<(u64, DigitScript)> {
    let t: String = raw.chars().filter(|c| !SPACES.contains(c) && !is_bidi_mark(*c)).collect();
    if t.is_empty() || t.chars().count() > 12 {
        return None;
    }
    let mut v: u64 = 0;
    let mut sc = None;
    for c in t.chars() {
        let (d, s) = digit_value(c)?;
        if sc.is_some_and(|x| x != s) {
            return None;
        }
        sc = Some(s);
        v = v * 10 + u64::from(d);
    }
    Some((v, sc?))
}

fn push(v: &mut Vec<Issue>, i: Issue) {
    if !v.contains(&i) {
        v.push(i);
    }
}

/// What one amount's text says about the separator convention of its column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SepUse {
    /// Comma groups, dot is decimal ("1,234,567", "35.13", "1,234.50").
    English,
    /// Dot groups, comma is decimal ("1.234.567", "35,13", "1.234,50").
    European,
    /// One ',' or '.' followed by exactly three digits: "1,234" / "1.234" read either way.
    Ambiguous(char),
    /// Nothing to tell (no separator, Arabic ٬ ٫, or not a number).
    Silent,
}

/// The separator convention one amount's text settles, if any. Read per column by the
/// numbers check: "1.234" is 1.234 in an English column and 1234 in a European one.
pub fn separator_use(raw: &str) -> SepUse {
    let mut seps: Vec<(char, usize)> = Vec::new();
    let mut n = 0usize;
    for c in raw.chars() {
        if digit_value(c).is_some() {
            n += 1;
        } else if matches!(c, ',' | '.') && n > 0 {
            seps.push((c, n));
        }
    }
    let commas = seps.iter().filter(|s| s.0 == ',').count();
    let dots = seps.len() - commas;
    let after_last = seps.last().map_or(0, |s| n - s.1);
    match (commas, dots) {
        (0, 0) => SepUse::Silent,
        (c, d) if c > 0 && d > 0 => match seps.last().map(|s| s.0) {
            Some('.') => SepUse::English,
            _ => SepUse::European,
        },
        (c, 0) if c >= 2 => SepUse::English,
        (0, d) if d >= 2 => SepUse::European,
        (1, 0) | (0, 1) if after_last == 3 => SepUse::Ambiguous(seps[0].0),
        (1, 0) if (1..=2).contains(&after_last) => SepUse::European,
        (0, 1) if (1..=2).contains(&after_last) => SepUse::English,
        _ => SepUse::Silent,
    }
}

#[cfg(test)]
mod sep_tests {
    use super::*;

    #[test]
    fn iso_4217_minor_units() {
        let d = |c: &str| CurrencyRules::for_code(Some(c)).decimals;
        // Iraqi dinar: 1 dinar = 1000 fils.
        assert_eq!((d("IQD"), d("iqd"), d(" IQD ")), (3, 3, 3));
        for (c, want) in [("KWD", 3), ("BHD", 3), ("OMR", 3), ("JOD", 3), ("TND", 3), ("LYD", 3), ("JPY", 0), ("KRW", 0), ("CLF", 4)] {
            assert_eq!(d(c), want, "{c}");
        }
        for c in ["USD", "EUR", "SAR", "AED", "QAR", "EGP", "MAD", "GBP", "TRY", "IRR", "SYP", "LBP"] {
            assert_eq!(d(c), 2, "{c}");
        }
        assert_eq!((CurrencyRules::for_code(None).decimals, d("ANY")), (2, 6));
        let mut codes: Vec<&str> = ISO_4217_NOT_TWO.iter().map(|(c, _)| *c).collect();
        assert!(codes.is_sorted(), "keep the table sorted");
        codes.dedup();
        assert_eq!(codes.len(), ISO_4217_NOT_TWO.len());
        assert!(ISO_4217_NOT_TWO.iter().all(|(c, d)| c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase()) && *d != 2 && *d <= 4));
    }

    #[test]
    fn iqd_fils_are_money_not_an_issue() {
        let iqd = CurrencyRules::for_code(Some("IQD"));
        let a = parse_amount("1,250,000.250", iqd).unwrap();
        assert_eq!((a.money, a.issues), (Money::new(1_250_000_250, 3), vec![]));
        assert_eq!(a.money.minor_string(), "1250000250");
        assert_eq!(parse_amount("100.50", iqd).unwrap().issues, vec![]);
        assert_eq!(parse_amount("1.2345", iqd).unwrap().issues, vec![Issue::TooManyDecimals]);
        assert!(CurrencyRules::whole_units_in_practice(Some("iqd")));
        assert!(!CurrencyRules::whole_units_in_practice(Some("KWD")) && !CurrencyRules::whole_units_in_practice(None));
    }

    #[test]
    fn separator_use_per_cell() {
        assert_eq!(separator_use("1,234,567"), SepUse::English);
        assert_eq!(separator_use("35.13"), SepUse::English);
        assert_eq!(separator_use("1,234.50"), SepUse::English);
        assert_eq!(separator_use("1.234.567"), SepUse::European);
        assert_eq!(separator_use("1.234,50"), SepUse::European);
        assert_eq!(separator_use("35,13"), SepUse::European);
        assert_eq!(separator_use("1,234"), SepUse::Ambiguous(','));
        assert_eq!(separator_use("(1.234)"), SepUse::Ambiguous('.'));
        assert_eq!(separator_use("١٢٬٥٠٠٫٧٥"), SepUse::Silent);
        assert_eq!(separator_use("845000"), SepUse::Silent);
    }
}
