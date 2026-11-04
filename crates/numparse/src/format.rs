//! `format_like`: write a suggested value the way the original cell was printed, so a
//! repair of "845,000" reads "865,000" (not "865000"), "(١٢٬٥٠٠٫٠٠)" stays in
//! Arabic-Indic digits with ٬ ٫ and parentheses, and currency words stay where they were.
//! Only the shape is copied; the digits always come from the typed value.

use model::Money;

use crate::script::{DigitScript, digit_value};
use crate::{CurrencyRules, parse_amount};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sign {
    Leading(char),
    Trailing(char),
    Parens,
    /// `Dr`/`Cr` (case as printed): Dr = negative.
    DrCr {
        upper: bool,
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
    let scale = parse_amount(raw, CurrencyRules { decimals: 6 }).map_or(0, |a| a.money.scale);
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
            prefix = p[..p.len() - 1].to_string();
            suffix = s[1..].to_string();
            Sign::Parens
        } else if let Some(c) = p.chars().last().filter(|c| matches!(c, '-' | '\u{2212}')) {
            prefix = p[..p.len() - c.len_utf8()].to_string();
            Sign::Leading(c)
        } else if let Some(c) = s.chars().next().filter(|c| matches!(c, '-' | '\u{2212}')) {
            suffix = s[c.len_utf8()..].to_string();
            Sign::Trailing(c)
        } else if s.len() >= 2 && (s[..2].eq_ignore_ascii_case("dr") || s[..2].eq_ignore_ascii_case("cr")) {
            let upper = s[..2].chars().all(|c| c.is_ascii_uppercase());
            let space = s.len() != suffix.len();
            suffix = s[2..].to_string();
            Sign::DrCr { upper, space }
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
/// sign style, currency affixes). Falls back to plain ASCII (`Money`'s Display) when the
/// original has no digits.
pub fn format_like(original: &str, value: Money) -> String {
    let Some(sh) = shape(original) else { return value.to_string() };
    // Show at least the original's decimals; never drop the value's own.
    let v = if value.scale < sh.scale { value.rescale(sh.scale).unwrap_or(value) } else { value };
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
        core.push(sh.dec);
        core.extend(frac.bytes().map(|b| digit(b - b'0', sh.script)));
    }
    let signed = match (sh.sign, neg) {
        (Sign::Parens, true) => format!("({core})"),
        (Sign::Trailing(c), true) => format!("{core}{c}"),
        (Sign::Leading(c), true) => format!("{c}{core}"),
        (Sign::DrCr { upper, space }, _) => {
            let t = if neg { "Dr" } else { "Cr" };
            let t = if upper { t.to_ascii_uppercase() } else { t.to_string() };
            format!("{core}{}{t}", if space { " " } else { "" })
        }
        (_, true) => format!("-{core}"),
        (_, false) => core,
    };
    format!("{}{signed}{}", sh.prefix, sh.suffix)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(minor: i128, scale: u8) -> Money {
        Money::new(minor, scale)
    }

    #[test]
    fn western_grouping_and_decimals() {
        assert_eq!(format_like("845,000", m(865_000, 0)), "865,000");
        assert_eq!(format_like("845000", m(865_000, 0)), "865000", "no grouping stays none");
        assert_eq!(format_like("1,234.50", m(123_456, 2)), "1,234.56");
        assert_eq!(format_like("1,234.50", m(1_234, 0)), "1,234.00", "keeps the printed decimals");
        assert_eq!(format_like("IQD 845,000", m(1_865_000, 0)), "IQD 1,865,000");
        assert_eq!(format_like("1.234.567", m(1_234_568, 0)), "1.234.568", "dot grouping");
        assert_eq!(format_like("", m(5, 0)), "5");
    }

    #[test]
    fn arabic_indic_with_arabic_separators() {
        assert_eq!(format_like("٨٤٥٬٠٠٠", m(865_000, 0)), "٨٦٥٬٠٠٠");
        assert_eq!(format_like("١٢٬٥٠٠٫٧٥", m(1_250_025, 2)), "١٢٬٥٠٠٫٢٥");
        assert_eq!(format_like("٣٥٠ د.ع", m(250, 0)), "٢٥٠ د.ع");
    }

    #[test]
    fn negative_styles() {
        assert_eq!(format_like("(845,000)", m(-865_000, 0)), "(865,000)");
        assert_eq!(format_like("(١٢٬٥٠٠)", m(-13_500, 0)), "(١٣٬٥٠٠)");
        assert_eq!(format_like("(845,000)", m(865_000, 0)), "865,000", "a positive repair drops the brackets");
        assert_eq!(format_like("845,000-", m(-865_000, 0)), "865,000-");
        assert_eq!(format_like("−845,000", m(-1_000, 0)), "−1,000");
        assert_eq!(format_like("845,000 Dr", m(-865_000, 0)), "865,000 Dr");
        assert_eq!(format_like("845,000CR", m(865_000, 0)), "865,000CR");
        assert_eq!(format_like("845,000", m(-5, 0)), "-5");
    }

    #[test]
    fn round_trips_through_the_parser() {
        for (orig, v) in [("845,000", m(865_000, 0)), ("(١٢٬٥٠٠٫٠٠)", m(-1_350_000, 2)), ("1,234.50-", m(-99, 2))] {
            let s = format_like(orig, v);
            let back = parse_amount(&s, CurrencyRules { decimals: 6 }).unwrap().money;
            assert!(back.same_value(v), "{orig} → {s}");
        }
    }
}
