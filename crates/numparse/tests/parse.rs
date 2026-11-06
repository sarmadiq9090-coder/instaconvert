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
    assert_eq!(n, 70);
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
    assert_eq!(ok("100.00", 0).1, vec![], "JPY .00 is harmless");
}

/// ISO 4217 minor units: IQD has three (1 dinar = 1000 fils), like KWD.
#[test]
fn currency_minor_units() {
    let dec = |c: Option<&str>| CurrencyRules::for_code(c).decimals;
    assert_eq!([dec(Some("IQD")), dec(Some("iqd")), dec(Some("KWD")), dec(Some("USD")), dec(Some("JPY")), dec(None)], [3, 3, 3, 2, 0, 2]);
    assert!(CurrencyRules::whole_units_in_practice(Some("IQD")) && CurrencyRules::whole_units_in_practice(Some(" iqd ")));
    assert!(!CurrencyRules::whole_units_in_practice(Some("KWD")) && !CurrencyRules::whole_units_in_practice(None));
}

/// IQD amounts at the figures' own scale: whole dinars stay whole, fils are exact minor units.
#[test]
fn iqd_whole_dinars_and_fils() {
    let iqd = |s: &str| {
        let a = parse_amount(s, CurrencyRules::for_code(Some("IQD"))).unwrap_or_else(|e| panic!("{s:?}: {e:?}"));
        (a.money, a.issues)
    };
    // Whole dinars, as statements write them.
    assert_eq!(iqd("1,500,000"), (Money::new(1_500_000, 0), vec![]));
    assert_eq!(iqd("١٬٥٠٠٬٠٠٠"), (Money::new(1_500_000, 0), vec![]));
    assert_eq!(iqd("1,500,000 IQD"), (Money::new(1_500_000, 0), vec![]));
    // Fils: 1000 dinars 500 fils is 1000500 minor units at scale 3.
    let (m, issues) = iqd("1,000.500");
    assert_eq!((m.minor_string(), m.scale, issues), ("1000500".to_string(), 3, vec![]));
    assert!(m.same_value(Money::new(10_005, 1)));
    assert_eq!(iqd("١٬٠٠٠٫٥٠٠"), (Money::new(1_000_500, 3), vec![]));
    assert_eq!(iqd("1,500.125"), (Money::new(1_500_125, 3), vec![]));
    assert_eq!(iqd("100.50"), (Money::new(10_050, 2), vec![]), "500 fils, no longer too many decimals");
    assert_eq!(iqd("100.5005").1, vec![Issue::TooManyDecimals]);
    assert_eq!(iqd("100.5000").1, vec![], "trailing zeros are harmless");
    // "1,000" / "1.000" parse by the market default (the numbers check flags the doubt):
    // the value never depends on the currency's minor unit, only on the text.
    assert_eq!(iqd("1,000"), (Money::new(1000, 0), vec![]));
    assert_eq!(iqd("1.000"), (Money::new(1000, 3), vec![]));
}

#[test]
fn kwd_and_usd_unchanged() {
    let p = |s: &str, c: &str| {
        let a = parse_amount(s, CurrencyRules::for_code(Some(c))).unwrap();
        (a.money, a.issues)
    };
    assert_eq!(p("5.250", "KWD"), (Money::new(5250, 3), vec![]));
    assert_eq!(p("5.2505", "KWD").1, vec![Issue::TooManyDecimals]);
    assert_eq!(p("1,234.50", "USD"), (Money::new(123_450, 2), vec![]));
    assert_eq!(p("100.505", "USD").1, vec![Issue::TooManyDecimals]);
    assert_eq!(p("100.50", "JPY").1, vec![Issue::TooManyDecimals]);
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
