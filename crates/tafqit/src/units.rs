//! Units from InstaWords (tafket) `data/units.json`, the subset statements and invoices use.
//! GENERATED from tafket src/generated/units-data.ts (2026-11-04); edit there, then regenerate.

use crate::{EnForms, Forms, Gender, Sub, Unit};

pub static UNITS: &[Unit] = &[
    Unit { id: "none", code: None, aliases: &["بدون", "none"], forms: None, en: None, sub: None },
    Unit {
        id: "SAR",
        code: Some("SAR"),
        aliases: &["ريال سعودي"],
        forms: Some(Forms {
            singular: "ريال سعودي", dual: "ريالان سعوديان", plural: "ريالات سعودية", accusative: "ريالاً سعودياً", gender: Gender::M, one: None
        }),
        en: Some(EnForms { singular: "Saudi Riyal", plural: "Saudi Riyals", one: None }),
        sub: Some(Sub {
            forms: Forms { singular: "هللة", dual: "هللتان", plural: "هللات", accusative: "هللة", gender: Gender::F, one: None },
            en: Some(EnForms { singular: "Halala", plural: "Halalas", one: None }),
            ratio: 100,
        }),
    },
    Unit {
        id: "AED",
        code: Some("AED"),
        aliases: &["درهم إماراتي", "د.إ"],
        forms: Some(Forms {
            singular: "درهم إماراتي",
            dual: "درهمان إماراتيان",
            plural: "دراهم إماراتية",
            accusative: "درهماً إماراتياً",
            gender: Gender::M,
            one: None,
        }),
        en: Some(EnForms { singular: "UAE Dirham", plural: "UAE Dirhams", one: None }),
        sub: Some(Sub {
            forms: Forms { singular: "فلس", dual: "فلسان", plural: "فلوس", accusative: "فلساً", gender: Gender::M, one: None },
            en: Some(EnForms { singular: "Fils", plural: "Fils", one: None }),
            ratio: 100,
        }),
    },
    Unit {
        id: "QAR",
        code: Some("QAR"),
        aliases: &["ريال قطري", "ر.ق"],
        forms: Some(Forms {
            singular: "ريال قطري", dual: "ريالان قطريان", plural: "ريالات قطرية", accusative: "ريالاً قطرياً", gender: Gender::M, one: None
        }),
        en: Some(EnForms { singular: "Qatari Riyal", plural: "Qatari Riyals", one: None }),
        sub: Some(Sub {
            forms: Forms { singular: "درهم", dual: "درهمان", plural: "دراهم", accusative: "درهماً", gender: Gender::M, one: None },
            en: Some(EnForms { singular: "Dirham", plural: "Dirhams", one: None }),
            ratio: 100,
        }),
    },
    Unit {
        id: "KWD",
        code: Some("KWD"),
        aliases: &["دينار كويتي"],
        forms: Some(Forms {
            singular: "دينار كويتي",
            dual: "ديناران كويتيان",
            plural: "دنانير كويتية",
            accusative: "ديناراً كويتياً",
            gender: Gender::M,
            one: None,
        }),
        en: Some(EnForms { singular: "Kuwaiti Dinar", plural: "Kuwaiti Dinars", one: None }),
        sub: Some(Sub {
            forms: Forms { singular: "فلس", dual: "فلسان", plural: "فلوس", accusative: "فلساً", gender: Gender::M, one: None },
            en: Some(EnForms { singular: "Fils", plural: "Fils", one: None }),
            ratio: 1000,
        }),
    },
    Unit {
        id: "BHD",
        code: Some("BHD"),
        aliases: &["دينار بحريني"],
        forms: Some(Forms {
            singular: "دينار بحريني",
            dual: "ديناران بحرينيان",
            plural: "دنانير بحرينية",
            accusative: "ديناراً بحرينياً",
            gender: Gender::M,
            one: None,
        }),
        en: Some(EnForms { singular: "Bahraini Dinar", plural: "Bahraini Dinars", one: None }),
        sub: Some(Sub {
            forms: Forms { singular: "فلس", dual: "فلسان", plural: "فلوس", accusative: "فلساً", gender: Gender::M, one: None },
            en: Some(EnForms { singular: "Fils", plural: "Fils", one: None }),
            ratio: 1000,
        }),
    },
    Unit {
        id: "OMR",
        code: Some("OMR"),
        aliases: &["ريال عماني"],
        forms: Some(Forms {
            singular: "ريال عماني", dual: "ريالان عمانيان", plural: "ريالات عمانية", accusative: "ريالاً عمانياً", gender: Gender::M, one: None
        }),
        en: Some(EnForms { singular: "Omani Rial", plural: "Omani Rials", one: None }),
        sub: Some(Sub {
            forms: Forms { singular: "بيسة", dual: "بيستان", plural: "بيسات", accusative: "بيسة", gender: Gender::F, one: None },
            en: Some(EnForms { singular: "Baisa", plural: "Baisa", one: None }),
            ratio: 1000,
        }),
    },
    Unit {
        id: "IQD",
        code: Some("IQD"),
        aliases: &["دينار عراقي"],
        forms: Some(Forms {
            singular: "دينار عراقي",
            dual: "ديناران عراقيان",
            plural: "دنانير عراقية",
            accusative: "ديناراً عراقياً",
            gender: Gender::M,
            one: None,
        }),
        en: Some(EnForms { singular: "Iraqi Dinar", plural: "Iraqi Dinars", one: None }),
        sub: Some(Sub {
            forms: Forms { singular: "فلس", dual: "فلسان", plural: "فلوس", accusative: "فلساً", gender: Gender::M, one: None },
            en: Some(EnForms { singular: "Fils", plural: "Fils", one: None }),
            ratio: 1000,
        }),
    },
    Unit {
        id: "JOD",
        code: Some("JOD"),
        aliases: &["دينار أردني"],
        forms: Some(Forms {
            singular: "دينار أردني",
            dual: "ديناران أردنيان",
            plural: "دنانير أردنية",
            accusative: "ديناراً أردنياً",
            gender: Gender::M,
            one: None,
        }),
        en: Some(EnForms { singular: "Jordanian Dinar", plural: "Jordanian Dinars", one: None }),
        sub: Some(Sub {
            forms: Forms { singular: "فلس", dual: "فلسان", plural: "فلوس", accusative: "فلساً", gender: Gender::M, one: None },
            en: Some(EnForms { singular: "Fils", plural: "Fils", one: None }),
            ratio: 1000,
        }),
    },
    Unit {
        id: "EGP",
        code: Some("EGP"),
        aliases: &["جنيه مصري", "ج.م"],
        forms: Some(Forms {
            singular: "جنيه مصري", dual: "جنيهان مصريان", plural: "جنيهات مصرية", accusative: "جنيهاً مصرياً", gender: Gender::M, one: None
        }),
        en: Some(EnForms { singular: "Egyptian Pound", plural: "Egyptian Pounds", one: None }),
        sub: Some(Sub {
            forms: Forms { singular: "قرش", dual: "قرشان", plural: "قروش", accusative: "قرشاً", gender: Gender::M, one: None },
            en: Some(EnForms { singular: "Piastre", plural: "Piastres", one: None }),
            ratio: 100,
        }),
    },
    Unit {
        id: "LYD",
        code: Some("LYD"),
        aliases: &["دينار ليبي", "د.ل"],
        forms: Some(Forms {
            singular: "دينار ليبي", dual: "ديناران ليبيان", plural: "دنانير ليبية", accusative: "ديناراً ليبياً", gender: Gender::M, one: None
        }),
        en: Some(EnForms { singular: "Libyan Dinar", plural: "Libyan Dinars", one: None }),
        sub: Some(Sub {
            forms: Forms { singular: "درهم", dual: "درهمان", plural: "دراهم", accusative: "درهماً", gender: Gender::M, one: None },
            en: Some(EnForms { singular: "Dirham", plural: "Dirhams", one: None }),
            ratio: 1000,
        }),
    },
    Unit {
        id: "TND",
        code: Some("TND"),
        aliases: &["دينار تونسي", "د.ت"],
        forms: Some(Forms {
            singular: "دينار تونسي",
            dual: "ديناران تونسيان",
            plural: "دنانير تونسية",
            accusative: "ديناراً تونسياً",
            gender: Gender::M,
            one: None,
        }),
        en: Some(EnForms { singular: "Tunisian Dinar", plural: "Tunisian Dinars", one: None }),
        sub: Some(Sub {
            forms: Forms { singular: "مليم", dual: "مليمان", plural: "مليمات", accusative: "مليماً", gender: Gender::M, one: None },
            en: Some(EnForms { singular: "Millime", plural: "Millimes", one: None }),
            ratio: 1000,
        }),
    },
    Unit {
        id: "MAD",
        code: Some("MAD"),
        aliases: &["درهم مغربي", "د.م"],
        forms: Some(Forms {
            singular: "درهم مغربي", dual: "درهمان مغربيان", plural: "دراهم مغربية", accusative: "درهماً مغربياً", gender: Gender::M, one: None
        }),
        en: Some(EnForms { singular: "Moroccan Dirham", plural: "Moroccan Dirhams", one: None }),
        sub: Some(Sub {
            forms: Forms {
                singular: "سنتيم", dual: "سنتيمان", plural: "سنتيمات", accusative: "سنتيماً", gender: Gender::M, one: None
            },
            en: Some(EnForms { singular: "Centime", plural: "Centimes", one: None }),
            ratio: 100,
        }),
    },
    Unit {
        id: "USD",
        code: Some("USD"),
        aliases: &["دولار أمريكي", "دولار أميركي", "دولار امريكي", "$"],
        forms: Some(Forms {
            singular: "دولار أمريكي",
            dual: "دولاران أمريكيان",
            plural: "دولارات أمريكية",
            accusative: "دولاراً أمريكياً",
            gender: Gender::M,
            one: None,
        }),
        en: Some(EnForms { singular: "US Dollar", plural: "US Dollars", one: None }),
        sub: Some(Sub {
            forms: Forms { singular: "سنت", dual: "سنتان", plural: "سنتات", accusative: "سنتاً", gender: Gender::M, one: None },
            en: Some(EnForms { singular: "Cent", plural: "Cents", one: None }),
            ratio: 100,
        }),
    },
    Unit {
        id: "EUR",
        code: Some("EUR"),
        aliases: &["يورو أوروبي", "€"],
        forms: Some(Forms { singular: "يورو", dual: "يوروان", plural: "يورو", accusative: "يورو", gender: Gender::M, one: None }),
        en: Some(EnForms { singular: "Euro", plural: "Euros", one: None }),
        sub: Some(Sub {
            forms: Forms { singular: "سنت", dual: "سنتان", plural: "سنتات", accusative: "سنتاً", gender: Gender::M, one: None },
            en: Some(EnForms { singular: "Cent", plural: "Cents", one: None }),
            ratio: 100,
        }),
    },
    Unit {
        id: "riyal",
        code: None,
        aliases: &["ريال"],
        forms: Some(Forms { singular: "ريال", dual: "ريالان", plural: "ريالات", accusative: "ريالاً", gender: Gender::M, one: None }),
        en: Some(EnForms { singular: "Riyal", plural: "Riyals", one: None }),
        sub: None,
    },
    Unit {
        id: "lira",
        code: None,
        aliases: &["ليرة"],
        forms: Some(Forms { singular: "ليرة", dual: "ليرتان", plural: "ليرات", accusative: "ليرة", gender: Gender::F, one: None }),
        en: Some(EnForms { singular: "Lira", plural: "Lira", one: None }),
        sub: None,
    },
    Unit {
        id: "ton",
        code: None,
        aliases: &["طن", "t"],
        forms: Some(Forms { singular: "طن", dual: "طنان", plural: "أطنان", accusative: "طناً", gender: Gender::M, one: None }),
        en: Some(EnForms { singular: "Tonne", plural: "Tonnes", one: None }),
        sub: None,
    },
    Unit {
        id: "liter",
        code: None,
        aliases: &["لتر", "ليتر", "L"],
        forms: Some(Forms { singular: "لتر", dual: "لتران", plural: "لترات", accusative: "لتراً", gender: Gender::M, one: None }),
        en: Some(EnForms { singular: "Litre", plural: "Litres", one: None }),
        sub: Some(Sub {
            forms: Forms {
                singular: "مليلتر", dual: "مليلتران", plural: "مليلترات", accusative: "مليلتراً", gender: Gender::M, one: None
            },
            en: Some(EnForms { singular: "Millilitre", plural: "Millilitres", one: None }),
            ratio: 1000,
        }),
    },
    Unit {
        id: "km_per_hour",
        code: None,
        aliases: &["كيلومتر في الساعة", "كم/س", "km/h"],
        forms: Some(Forms {
            singular: "كيلومتر في الساعة",
            dual: "كيلومتران في الساعة",
            plural: "كيلومترات في الساعة",
            accusative: "كيلومتراً في الساعة",
            gender: Gender::M,
            one: Some("كيلومتر واحد في الساعة"),
        }),
        en: Some(EnForms { singular: "Kilometre per Hour", plural: "Kilometres per Hour", one: None }),
        sub: None,
    },
];
