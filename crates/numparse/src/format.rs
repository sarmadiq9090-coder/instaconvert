//! `format_like`: write a suggested value the way the original cell was printed, so a
//! repair of "845,000" reads "865,000" (not "865000"), "(١٢٬٥٠٠٫٠٠)" stays in
//! Arabic-Indic digits with ٬ ٫ and parentheses, and currency words stay where they were.
//! Only the shape is copied; the digits always come from the typed value.

use model::{Money, Role};

use crate::script::{DigitScript, digit_value};
use crate::side::{Side, counterpart, mark_at_end, mark_at_start, side_of};
use crate::{CurrencyRules, Issue, Sides, parse_amount_in};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Sign {
    Leading(char),
    Trailing(char),
    Parens,
    /// A Dr/Cr, Debit/Credit, مدين/دائن (or letter) marker, as printed, with the space beside it.
    Mark {
        tok: String,
        leading: bool,
        space: bool,
    },
    None,
}

/// The printed shape of an amount.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shape {
    prefix: String,
    suffix: String,
    sign: Sign,
    script: DigitScript,
    group: Option<char>,
    dec: char,
    scale: u8,
}

fn shape(raw: &str) -> Option<Shape> {
    let chars: Vec<char> = raw.chars().collect();
    let first = chars.iter().position(|c| digit_value(*c).is_some())?;
    let last = chars.iter().rposition(|c| digit_value(*c).is_some())?;
    let core: Vec<char> = chars[first..=last].to_vec();
    let mut prefix: String = chars[..first].iter().collect();
    let mut suffix: String = chars[last + 1..].iter().collect();
    let script = digit_value(core[0]).map(|x| x.1)?;
    // Separators inside the number, in order.
    let seps: Vec<(usize, char)> = core.iter().enumerate().filter(|(_, c)| digit_value(**c).is_none()).map(|(i, c)| (i, *c)).collect();
    let scale = parse_amount_in(raw, CurrencyRules { decimals: 6 }, Sides { role: None, letters: true }).map_or(0, |a| a.money.scale);
    let (dec, group) = if scale > 0 {
        let d = seps.last().map(|x| x.1).unwrap_or('.');
        (d, seps.iter().rev().skip(1).map(|x| x.1).next())
    } else {
        let dflt = if script == DigitScript::Western { '.' } else { '\u{066B}' };
        (dflt, seps.first().map(|x| x.1))
    };
    // Sign markers live in the affixes; what remains there (currency, spaces) is kept.
    let sign = {
        let p = prefix.trim_end();
        let s = suffix.trim_start();
        if p.ends_with('(') && s.starts_with(')') {
            // '(' and ')' are one byte each, so these are char boundaries.
            prefix = p[..p.len() - 1].to_string();
            suffix = s[1..].to_string();
            Sign::Parens
        } else if let Some(c) = p.chars().last().filter(|c| matches!(c, '-' | '\u{2212}')) {
            prefix = p[..p.len() - c.len_utf8()].to_string();
            Sign::Leading(c)
        } else if let Some(c) = s.chars().next().filter(|c| matches!(c, '-' | '\u{2212}')) {
            suffix = s[c.len_utf8()..].to_string();
            Sign::Trailing(c)
        } else if let Some(n) = mark_at_start(s) {
            let space = s.len() != suffix.len();
            let tok = s[..n].to_string();
            suffix = s[n..].to_string();
            Sign::Mark { tok, leading: false, space }
        } else if let Some(n) = mark_at_end(p) {
            let space = p.len() != prefix.len();
            let tok = p[p.len() - n..].to_string();
            prefix = p[..p.len() - n].to_string();
            Sign::Mark { tok, leading: true, space }
        } else {
            Sign::None
        }
    };
    Some(Shape { prefix, suffix, sign, script, group, dec, scale })
}

fn digit(d: u8, s: DigitScript) -> char {
    let base = match s {
        DigitScript::Western => '0' as u32,
        DigitScript::ArabicIndic => 0x0660,
        DigitScript::Extended => 0x06F0,
    };
    char::from_u32(base + u32::from(d)).unwrap_or('?')
}

/// `value` written in the shape of `original` (digit script, grouping, decimal mark,
/// sign style, currency affixes).
///
/// The result always parses back (`parse_amount`) to exactly `value`; when the shape
/// cannot carry it (e.g. dot grouping and no decimal mark left for a fraction) the
/// answer is `None`, which means: offer no suggestion. Use [`show_like`] for display text.
///
/// A Dr/Cr marker is read the signed way (Cr positive, Dr negative), as in a balance column;
/// use [`format_like_in`] for a debit or credit column.
pub fn format_like(original: &str, value: Money) -> Option<String> {
    fmt(original, value, None)
}

/// [`format_like`] for a cell of a column with this role: in a debit or credit column the
/// printed marker is kept as it is (the value is a positive amount on that side).
pub fn format_like_in(original: &str, value: Money, role: Role) -> Option<String> {
    fmt(original, value, Some(role))
}

fn fmt(original: &str, value: Money, role: Option<Role>) -> Option<String> {
    let s = match shape(original) {
        Some(sh) => shaped(&sh, value, role),
        None => value.to_string(),
    };
    round_trips(&s, value, role).then_some(s)
}

/// Text for a message: [`format_like`], else plain ASCII (which always parses back).
pub fn show_like(original: &str, value: Money) -> String {
    format_like(original, value).unwrap_or_else(|| value.to_string())
}

/// Text for a message about a cell of a column with this role: [`format_like_in`], else plain ASCII.
pub fn show_like_in(original: &str, value: Money, role: Role) -> String {
    format_like_in(original, value, role).unwrap_or_else(|| value.to_string())
}

fn round_trips(s: &str, value: Money, role: Option<Role>) -> bool {
    // The original's letters were the column's to confirm; the shape only keeps them.
    parse_amount_in(s, CurrencyRules { decimals: 6 }, Sides { role, letters: true })
        .is_ok_and(|a| a.money.same_value(value) && !a.issues.iter().any(|i| matches!(i, Issue::SignConflict | Issue::WrongSide)))
}

fn shaped(sh: &Shape, value: Money, role: Option<Role>) -> String {
    // Show at least the original's decimals; never drop the value's own.
    let v = if value.scale < sh.scale { value.rescale(sh.scale).unwrap_or(value) } else { value };
    // A decimal mark equal to the grouping mark ("1.234.567" + a fraction) cannot be read
    // back: use the other mark of the same script.
    let dec = match (sh.group, sh.dec) {
        (Some(g), d) if g == d => match g {
            '.' => ',',
            ',' => '.',
            '\u{066C}' => '\u{066B}',
            _ => '.',
        },
        (_, d) => d,
    };
    let neg = v.minor < 0;
    let plain = Money::new(v.minor.abs(), v.scale).to_string();
    let (int, frac) = plain.split_once('.').unwrap_or((&plain, ""));
    let mut core = String::new();
    let n = int.len();
    for (i, b) in int.bytes().enumerate() {
        if i > 0
            && (n - i).is_multiple_of(3)
            && let Some(g) = sh.group
        {
            core.push(g);
        }
        core.push(digit(b - b'0', sh.script));
    }
    if !frac.is_empty() {
        core.push(dec);
        core.extend(frac.bytes().map(|b| digit(b - b'0', sh.script)));
    }
    let signed = match (&sh.sign, neg) {
        (Sign::Parens, true) => format!("({core})"),
        (Sign::Trailing(c), true) => format!("{core}{c}"),
        (Sign::Leading(c), true) => format!("{c}{core}"),
        (Sign::Mark { tok, leading, space }, _) => {
            let signed_col = !matches!(role, Some(Role::Debit | Role::Credit));
            let printed = side_of(tok);
            // Signed: the marker carries the sign. Debit/credit column: it stays, and a
            // negative value (which that column cannot carry) is written with "-" and refused.
            let (t, minus) = if signed_col {
                let want = if neg { Side::Debit } else { Side::Credit };
                (if printed == Some(want) { tok.clone() } else { counterpart(tok).unwrap_or_else(|| tok.clone()) }, "")
            } else {
                (tok.clone(), if neg { "-" } else { "" })
            };
            let sp = if *space { " " } else { "" };
            if *leading { format!("{t}{sp}{minus}{core}") } else { format!("{minus}{core}{sp}{t}") }
        }
        (_, true) => format!("-{core}"),
        (_, false) => core,
    };
    format!("{}{signed}{}", sh.prefix, sh.suffix)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_amount;

    fn m(minor: i128, scale: u8) -> Money {
        Money::new(minor, scale)
    }

    #[test]
    fn western_grouping_and_decimals() {
        assert_eq!(format_like("845,000", m(865_000, 0)).unwrap(), "865,000");
        assert_eq!(format_like("845000", m(865_000, 0)).unwrap(), "865000", "no grouping stays none");
        assert_eq!(format_like("1,234.50", m(123_456, 2)).unwrap(), "1,234.56");
        assert_eq!(format_like("1,234.50", m(1_234, 0)).unwrap(), "1,234.00", "keeps the printed decimals");
        assert_eq!(format_like("IQD 845,000", m(1_865_000, 0)).unwrap(), "IQD 1,865,000");
        assert_eq!(format_like("1.234.567", m(1_234_568, 0)).unwrap(), "1.234.568", "dot grouping");
        assert_eq!(format_like("", m(5, 0)).unwrap(), "5");
    }

    #[test]
    fn arabic_indic_with_arabic_separators() {
        assert_eq!(format_like("٨٤٥٬٠٠٠", m(865_000, 0)).unwrap(), "٨٦٥٬٠٠٠");
        assert_eq!(format_like("١٢٬٥٠٠٫٧٥", m(1_250_025, 2)).unwrap(), "١٢٬٥٠٠٫٢٥");
        assert_eq!(format_like("٣٥٠ د.ع", m(250, 0)).unwrap(), "٢٥٠ د.ع");
    }

    #[test]
    fn negative_styles() {
        assert_eq!(format_like("(845,000)", m(-865_000, 0)).unwrap(), "(865,000)");
        assert_eq!(format_like("(١٢٬٥٠٠)", m(-13_500, 0)).unwrap(), "(١٣٬٥٠٠)");
        assert_eq!(format_like("(845,000)", m(865_000, 0)).unwrap(), "865,000", "a positive repair drops the brackets");
        assert_eq!(format_like("845,000-", m(-865_000, 0)).unwrap(), "865,000-");
        assert_eq!(format_like("−845,000", m(-1_000, 0)).unwrap(), "−1,000");
        assert_eq!(format_like("845,000 Dr", m(-865_000, 0)).unwrap(), "865,000 Dr");
        assert_eq!(format_like("845,000CR", m(865_000, 0)).unwrap(), "865,000CR");
        assert_eq!(format_like("845,000", m(-5, 0)).unwrap(), "-5");
    }

    #[test]
    fn round_trips_through_the_parser() {
        for (orig, v) in [("845,000", m(865_000, 0)), ("(١٢٬٥٠٠٫٠٠)", m(-1_350_000, 2)), ("1,234.50-", m(-99, 2))] {
            let s = format_like(orig, v).unwrap();
            let back = parse_amount(&s, CurrencyRules { decimals: 6 }).unwrap().money;
            assert!(back.same_value(v), "{orig} → {s}");
        }
    }

    #[test]
    fn multibyte_affixes_do_not_panic() {
        // Each of these used to slice "€"/"﷼" at byte 2 and panic.
        for orig in ["845,000€", "100 ﷼", "€", "1,000 ر.س", "٥٠٠ ﷼", "12 €Dr"] {
            let _ = format_like(orig, m(865_000, 0));
            let _ = show_like(orig, m(-1, 2));
        }
        assert_eq!(show_like("845,000€", m(865_000, 0)).replace('€', ""), "865,000");
    }

    #[test]
    fn every_output_parses_back_to_the_value() {
        // Dot grouping with a fraction: the decimal mark becomes ',' so it reads back.
        assert_eq!(format_like("1.234.567", m(123_456_789, 2)).as_deref(), Some("1.234.567,89"));
        let shapes = ["845,000", "1.234.567", "1,234.50", "(١٢٬٥٠٠٫٠٠)", "٨٤٥٬٠٠٠", "845,000-", "845,000 Dr", "IQD 845,000", "1 234 567", "845000"];
        let values = [m(0, 0), m(5, 0), m(-5, 0), m(1_234_567, 0), m(123_456_789, 2), m(-100_001, 3), m(7, 6)];
        for o in shapes {
            for v in values {
                if let Some(s) = format_like(o, v) {
                    let back = parse_amount(&s, CurrencyRules { decimals: 6 }).unwrap().money;
                    assert!(back.same_value(v), "{o} + {v} → {s} reads back as {back}");
                }
                let shown = show_like(o, v);
                assert!(round_trips(&shown, v, None), "{o} + {v} → shown {shown}");
            }
        }
    }
}
