//! The words (fils per dinar) and the figures (fraction digits) must agree on every currency.

use numparse::CurrencyRules;
use tafqit::{UNITS, Unit};

#[test]
fn every_currency_unit_matches_iso_4217() {
    let mut n = 0;
    for u in UNITS.iter().filter(|u| u.code.is_some()) {
        let iso = CurrencyRules::for_code(u.code).decimals;
        assert_eq!(u.sub_digits().unwrap_or(0), usize::from(iso), "{}: subunit ratio vs ISO 4217 minor units", u.id);
        n += 1;
    }
    assert!(n >= 14, "currency units: {n}");
}

#[test]
fn iraqi_dinar_has_1000_fils() {
    let iqd = Unit::find("IQD").expect("IQD unit");
    assert_eq!((iqd.sub.map(|s| s.ratio), iqd.sub_digits()), (Some(1000), Some(3)));
    assert_eq!(CurrencyRules::for_code(Some("IQD")).decimals, 3);
}
