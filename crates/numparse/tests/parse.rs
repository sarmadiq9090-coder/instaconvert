use model::{Calendar, Money};
use numparse::*;

#[test]
fn shared_normalize_vectors() {
    let v: serde_json::Value = serde_json::from_str(include_str!("normalize-vectors.json")).unwrap();
    let mut n = 0;
    for c in v["cases"].as_array().unwrap() {
        let input = c["input"].as_str().unwrap();
        let got = normalize_number(input);
        match (c.get("cleaned"), c.get("error")) {
            (Some(want), _) => assert_eq!(got.map(|x| x.cleaned()).as_deref().ok(), want.as_str(), "input {input:?}"),
            (_, Some(code)) => assert_eq!(got.err().map(|e| e.code()), code.as_str(), "input {input:?}"),
            _ => unreachable!(),
        }
        n += 1;
    }
    assert_eq!(n, 130);
    assert_eq!(golden(&v).len(), 107, "every InstaWords golden case");
}

/// The InstaWords golden cases: (id, input, cleaned, unit).
fn golden(v: &serde_json::Value) -> Vec<(&str, &str, &str, &str)> {
    v["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["src"] == "instawords golden")
        .map(|c| (c["id"].as_str().unwrap(), c["input"].as_str().unwrap(), c["cleaned"].as_str().unwrap(), c["unit"].as_str().unwrap()))
        .collect()
}

/// Every golden input read as an amount gives exactly its cleaned value, never rounded to the
/// currency: a fraction finer than the currency has (InstaWords rounds "0.999" SAR to one riyal)
/// is kept whole and flagged. IQD has 3 fils digits (ISO 4217), so "1500.125" IQD is clean.
#[test]
fn golden_inputs_as_amounts() {
    let v: serde_json::Value = serde_json::from_str(include_str!("normalize-vectors.json")).unwrap();
    let mut flagged = Vec::new();
    for (id, input, cleaned, unit) in golden(&v) {
        // Units that are not a currency code (riyal, lira, none, litre…) carry no decimals rule.
        let code = if unit.len() == 3 && unit.chars().all(|c| c.is_ascii_uppercase()) { unit } else { "ANY" };
        let rules = CurrencyRules::for_code(Some(code));
        let a = parse_amount(input, rules).unwrap_or_else(|e| panic!("{id} {input:?}: {e:?}"));
        let (int, frac) = cleaned.split_once('.').unwrap_or((cleaned, ""));
        let scale = u32::from(a.money.scale);
        assert!(frac.len() as u32 <= scale, "{id} {input:?}: scale {scale} loses digits of {cleaned}");
        let want: i128 = format!("{int}{frac:0<w$}", w = scale as usize).parse().unwrap();
        assert_eq!(a.money.minor, want, "{id} {input:?} ({unit}) must read as {cleaned}");
        let finer = frac.len() > usize::from(rules.decimals);
        let expect: Vec<Issue> = if finer { vec![Issue::TooManyDecimals] } else { vec![] };
        assert_eq!(a.issues, expect, "{id} {input:?} ({unit}, {} decimals)", rules.decimals);
        if finer {
            flagged.push(id);
        }
    }
    // InstaWords rounds these to the currency; here they are flagged.
    assert_eq!(flagged, ["G41", "G42", "G65", "G66", "G95"]);
}

fn amt(s: &str, dec: u8) -> Result<Amount, AmountError> {
    parse_amount(s, CurrencyRules { decimals: dec })
}

fn ok(s: &str, dec: u8) -> (Money, Vec<Issue>) {
    let a = amt(s, dec).unwrap_or_else(|e| panic!("{s:?}: {e:?}"));
    (a.money, a.issues)
}

#[test]
fn clean_amounts() {
    assert_eq!(ok("1,234,567", 0), (Money::new(1_234_567, 0), vec![]));
    assert_eq!(ok("35.13", 2), (Money::new(3513, 2), vec![]));
    assert_eq!(ok("٥٨٩٬٠٠٠", 0), (Money::new(589_000, 0), vec![]));
    assert_eq!(ok("١٢٣٫٥٠", 2), (Money::new(12350, 2), vec![]));
    assert_eq!(ok("-125,000", 0), (Money::new(-125_000, 0), vec![]));
    assert_eq!(ok("−7", 0), (Money::new(-7, 0), vec![]));
    assert_eq!(ok("1,000 IQD", 0), (Money::new(1000, 0), vec![]));
    assert_eq!(ok("1 000 000", 0), (Money::new(1_000_000, 0), vec![]));
    assert_eq!(ok("0", 0), (Money::new(0, 0), vec![]));
}

#[test]
fn flagged_amounts() {
    assert_eq!(ok("1,2345", 0).1, vec![Issue::AmbiguousSeparator, Issue::BadGrouping]);
    assert_eq!(ok("12,34,567", 0).1, vec![Issue::BadGrouping]);
    assert_eq!(ok("1٢3", 0).1, vec![Issue::MixedScripts]);
    assert_eq!(ok("\u{200F}1,000", 0).1, vec![Issue::BidiMarks]);
    assert_eq!(ok("125-", 0), (Money::new(-125, 0), vec![Issue::UnusualSign]));
    assert_eq!(ok("(125)", 0), (Money::new(-125, 0), vec![Issue::UnusualSign]));
    assert_eq!(ok("1.234.567", 0).1, vec![Issue::AmbiguousSeparator]);
    assert_eq!(ok("1.234,56", 2), (Money::new(123456, 2), vec![Issue::AmbiguousSeparator]));
    assert_eq!(ok("1,5", 2).1, vec![Issue::AmbiguousSeparator, Issue::BadGrouping]);
    assert_eq!(ok("100.50", 0).1, vec![Issue::TooManyDecimals]);
    assert_eq!(ok("100.00", 0).1, vec![], ".00 in a whole-unit currency is harmless");
}

#[test]
fn refused_amounts() {
    for s in ["", " ", "35.13.", ".5", "abc", "12a", "1..2", "1,,000", "--5", "1.2.3,4.5", "١٢٫٣٫٤", "$", "1234567890123456"] {
        assert!(amt(s, 2).is_err(), "{s:?} must be refused, got {:?}", amt(s, 2));
    }
}

#[test]
fn ints() {
    assert_eq!(parse_int("17"), Some((17, DigitScript::Western)));
    assert_eq!(parse_int("١٧"), Some((17, DigitScript::ArabicIndic)));
    assert_eq!(parse_int("1٧"), None);
    assert_eq!(parse_int("17a"), None);
}

#[test]
fn dates() {
    let d = parse_date("03/01/2026", true).unwrap();
    assert_eq!((d.iso(), d.cal), ("2026-01-03".to_string(), Calendar::Gregorian));
    assert_eq!(d.issues, vec![DateIssue::DayMonthAmbiguous]);
    assert_eq!(parse_date("2026-01-15", true).unwrap().iso(), "2026-01-15");
    assert_eq!(parse_date("15/01/2026", true).unwrap().issues, vec![]);
    assert_eq!(parse_date("١٥/٠١/٢٠٢٦", true).unwrap().iso(), "2026-01-15");
    let h = parse_date("12/03/1446", true).unwrap();
    assert_eq!((h.iso(), h.cal), ("1446-03-12".to_string(), Calendar::Hijri));
    assert_eq!(parse_date("03/01/024", true), Err(DateError::ThreeDigitYear));
    assert_eq!(parse_date("31/02/2026", true), Err(DateError::OutOfRange));
    assert_eq!(parse_date("29/02/2024", true).unwrap().iso(), "2024-02-29");
    assert_eq!(parse_date("1/13/2026", true), Err(DateError::OutOfRange));
    assert!(parse_date("3/1/26", true).unwrap().issues.contains(&DateIssue::TwoDigitYear));
    let s = parse_date("45678", true).unwrap();
    assert_eq!((s.iso(), s.issues), ("2025-01-21".to_string(), vec![DateIssue::ExcelSerial]));
    assert!(parse_date("2026/01", true).is_err());
    assert!(parse_date("hello", true).is_err());
}
