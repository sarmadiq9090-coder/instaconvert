//! IQD in words: 1 dinar = 1000 fils (ISO 4217 minor unit 3). Whole dinars carry no fils
//! ("1,500,000", never "… وصفر فلس"), and fils read back to the same amount.

use model::Money;
use tafqit::{Lang, Opts, Unit, money_words, read_words, tafqit};

fn words(x: &str, lang: Lang) -> String {
    tafqit(x, "IQD", &Opts { lang, ..Default::default() }).unwrap_or_else(|e| panic!("{x}: {e:?}"))
}

#[test]
fn iqd_subunit_is_a_thousand_fils() {
    let iqd = Unit::find("IQD").unwrap();
    assert_eq!((iqd.sub.map(|s| s.ratio), iqd.sub_digits()), (Some(1000), Some(3)));
}

#[test]
fn iqd_fils_in_arabic() {
    for (x, want) in [
        // InstaWords golden G38.
        ("1500.125", "ألف وخمسمائة دينار عراقي ومائة وخمسة وعشرون فلساً"),
        ("1000.500", "ألف دينار عراقي وخمسمائة فلس"),
        ("100.5", "مائة دينار عراقي وخمسمائة فلس"),
        ("2.250", "ديناران عراقيان ومائتان وخمسون فلساً"),
        ("0.001", "فلس واحد"),
        ("0.002", "فلسان"),
        ("0.003", "ثلاثة فلوس"),
        ("0.011", "أحد عشر فلساً"),
        ("0.500", "خمسمائة فلس"),
        // Whole dinars: no fils, whether or not ".000" is written.
        ("1500000", "مليون وخمسمائة ألف دينار عراقي"),
        ("1500000.000", "مليون وخمسمائة ألف دينار عراقي"),
        ("1.000", "دينار عراقي واحد"),
    ] {
        assert_eq!(words(x, Lang::Ar), want, "{x}");
    }
}

#[test]
fn iqd_fils_in_english() {
    assert_eq!(words("1500.125", Lang::En), "One Thousand Five Hundred Iraqi Dinars and One Hundred Twenty-Five Fils");
    assert_eq!(words("1000.500", Lang::En), "One Thousand Iraqi Dinars and Five Hundred Fils");
    assert_eq!(words("1500000.000", Lang::En), "One Million Five Hundred Thousand Iraqi Dinars");
}

#[test]
fn money_words_follow_the_figures_scale() {
    // Integer minor units at the figures' own scale: 1500.125, 1,500,000 and 100.50.
    let ar = |m: Money| money_words(m, Some("IQD"), Lang::Ar).unwrap();
    assert_eq!(ar(Money::new(1_500_125, 3)), "ألف وخمسمائة دينار عراقي ومائة وخمسة وعشرون فلساً");
    assert_eq!(ar(Money::new(1_500_000, 0)), "مليون وخمسمائة ألف دينار عراقي");
    assert_eq!(ar(Money::new(10_050, 2)), "مائة دينار عراقي وخمسمائة فلس");
}

#[test]
fn iqd_fils_read_back() {
    for (x, major, minor) in [("1500.125", 1500, Some(125)), ("1000.500", 1000, Some(500)), ("1500000", 1_500_000, None)] {
        let w = read_words(&words(x, Lang::Ar)).unwrap_or_else(|| panic!("{x}"));
        assert_eq!((w.major, w.minor), (major, minor), "{x}");
        assert_eq!(w.units.iter().map(|u| u.id).collect::<Vec<_>>(), ["IQD"], "{x}");
    }
    // Fils alone name no single currency (KWD, BHD, JOD… have fils too): the caller decides.
    let w = read_words(&words("0.011", Lang::Ar)).unwrap();
    assert_eq!((w.major, w.minor), (0, Some(11)));
    assert!(w.units.len() > 1 && w.units.iter().any(|u| u.id == "IQD"));
}
