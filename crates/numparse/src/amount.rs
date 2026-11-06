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
    /// More fraction digits than the currency allows (IQD has none).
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
    /// Fraction digits the currency uses (IQD 0, USD 2, KWD 3).
    pub decimals: u8,
}

impl CurrencyRules {
    pub fn for_code(code: Option<&str>) -> Self {
        let decimals = match code.map(|c| c.to_ascii_uppercase()) {
            Some(c) if c == "IQD" || c == "JPY" => 0,
            Some(c) if matches!(c.as_str(), "KWD" | "BHD" | "OMR" | "JOD" | "TND" | "LYD") => 3,
            Some(c) if c == "ANY" => 6,
            _ => 2,
        };
        Self { decimals }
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

/// Whether `filled` numbers with `distinct` values repeat too much to be a serial column.
///
/// A serial has one value per row, so a repeat takes a misread landing on the number of another
/// row, or a row printed twice. Those are events on single rows, each worth its own flag, and they
/// stay a small part of a column even on a poor scan: three in a page of forty is 7%. When more
/// than a quarter of the numbers repeat an earlier one, the column is something else (a code, a
/// quantity, numbering that starts again), and a flag on each row says nothing about any of them.
/// Fewer than three repeats say nothing about a column, however short it is.
pub fn too_repetitive_for_serial(filled: usize, distinct: usize) -> bool {
    let repeats = filled.saturating_sub(distinct);
    repeats >= 3 && repeats * 4 > filled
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
