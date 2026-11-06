//! Tafqit: amounts in words (Arabic and English), a Rust port of InstaWords (tafket)
//! `src/lang/ar.ts`, `src/lang/en.ts` and `src/engine.ts`, checked against its golden cases.
//! [`read_words`] goes the other way (words → number) for the words-vs-figures check;
//! it is strict: anything it does not understand makes it return `None`, never a guess.

mod read;
mod units;

pub use read::{WordsAmount, read_words};
pub use units::UNITS;

use numparse::normalize_number;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gender {
    M,
    F,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Forms {
    pub singular: &'static str,
    pub dual: &'static str,
    pub plural: &'static str,
    pub accusative: &'static str,
    pub gender: Gender,
    pub one: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnForms {
    pub singular: &'static str,
    pub plural: &'static str,
    pub one: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sub {
    pub forms: Forms,
    pub en: Option<EnForms>,
    pub ratio: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unit {
    pub id: &'static str,
    pub code: Option<&'static str>,
    pub aliases: &'static [&'static str],
    pub forms: Option<Forms>,
    pub en: Option<EnForms>,
    pub sub: Option<Sub>,
}

impl Unit {
    /// By id, ISO code, or alias.
    pub fn find(key: &str) -> Option<&'static Unit> {
        let k = key.trim();
        UNITS.iter().find(|u| u.id.eq_ignore_ascii_case(k) || u.code.is_some_and(|c| c.eq_ignore_ascii_case(k)) || u.aliases.contains(&k))
    }
    /// Fraction digits of the subunit (fils 1000 → 3).
    pub fn sub_digits(&self) -> Option<usize> {
        self.sub.map(|s| s.ratio.to_string().len() - 1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    Ar,
    En,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Hundreds {
    /// مائة (default)
    #[default]
    Maa,
    /// مئة
    Mia,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Opts {
    pub lang: Lang,
    pub hundreds: Hundreds,
    pub prefix: String,
    pub suffix: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Invalid,
    TooLarge,
    TooManyDecimals,
    FractionNotSupported,
    UnknownUnit,
    NoLanguageForms,
}

pub const MAX_INTEGER_DIGITS: usize = 15;
const WAW: &str = " و";
const ZERO: &str = "صفر";

const ONES_M: [&str; 11] = ["", "واحد", "اثنان", "ثلاثة", "أربعة", "خمسة", "ستة", "سبعة", "ثمانية", "تسعة", "عشرة"];
const ONES_F: [&str; 11] = ["", "واحدة", "اثنتان", "ثلاث", "أربع", "خمس", "ست", "سبع", "ثماني", "تسع", "عشر"];
const TEENS_M: [&str; 10] = ["", "أحد عشر", "اثنا عشر", "ثلاثة عشر", "أربعة عشر", "خمسة عشر", "ستة عشر", "سبعة عشر", "ثمانية عشر", "تسعة عشر"];
const TEENS_F: [&str; 10] = ["", "إحدى عشرة", "اثنتا عشرة", "ثلاث عشرة", "أربع عشرة", "خمس عشرة", "ست عشرة", "سبع عشرة", "ثماني عشرة", "تسع عشرة"];
const COMPOUND_F: [&str; 10] = ["", "إحدى", "اثنتان", "ثلاث", "أربع", "خمس", "ست", "سبع", "ثماني", "تسع"];
const TENS: [&str; 10] = ["", "", "عشرون", "ثلاثون", "أربعون", "خمسون", "ستون", "سبعون", "ثمانون", "تسعون"];
const HUNDREDS_MAA: [&str; 10] = ["", "مائة", "مائتان", "ثلاثمائة", "أربعمائة", "خمسمائة", "ستمائة", "سبعمائة", "ثمانمائة", "تسعمائة"];
const HUNDREDS_MIA: [&str; 10] = ["", "مئة", "مئتان", "ثلاثمئة", "أربعمئة", "خمسمئة", "ستمئة", "سبعمئة", "ثمانمئة", "تسعمئة"];
/// (singular, dual, plural, accusative), index = k (1 = thousands … 4 = trillions).
const SCALES: [(&str, &str, &str, &str); 5] = [
    ("", "", "", ""),
    ("ألف", "ألفان", "آلاف", "ألفاً"),
    ("مليون", "مليونان", "ملايين", "مليوناً"),
    ("مليار", "ملياران", "مليارات", "ملياراً"),
    ("تريليون", "تريليونان", "تريليونات", "تريليوناً"),
];

const EN_SMALL: [&str; 20] = [
    "Zero",
    "One",
    "Two",
    "Three",
    "Four",
    "Five",
    "Six",
    "Seven",
    "Eight",
    "Nine",
    "Ten",
    "Eleven",
    "Twelve",
    "Thirteen",
    "Fourteen",
    "Fifteen",
    "Sixteen",
    "Seventeen",
    "Eighteen",
    "Nineteen",
];
const EN_TENS: [&str; 10] = ["", "", "Twenty", "Thirty", "Forty", "Fifty", "Sixty", "Seventy", "Eighty", "Ninety"];
const EN_SCALES: [&str; 5] = ["", "Thousand", "Million", "Billion", "Trillion"];

/// 3-digit groups, least significant first.
fn groups(digits: &str) -> Vec<u32> {
    let b = digits.as_bytes();
    let mut out = Vec::new();
    let mut end = b.len();
    while end > 0 {
        let start = end.saturating_sub(3);
        out.push(digits[start..end].parse().unwrap_or(0));
        end = start;
    }
    out
}

fn last_two(digits: &str) -> u32 {
    digits[digits.len().saturating_sub(2)..].parse().unwrap_or(0)
}

// ------------------------------------------------------------------ Arabic

fn ar_group(g: u32, gender: Gender, hf: Hundreds, construct: bool) -> String {
    let (h, r) = (g / 100, g % 100);
    let mut parts: Vec<String> = Vec::new();
    if h > 0 {
        let table = if hf == Hundreds::Maa { HUNDREDS_MAA } else { HUNDREDS_MIA };
        let dual_construct = if hf == Hundreds::Maa { "مائتا" } else { "مئتا" };
        parts.push(if h == 2 && r == 0 && construct { dual_construct.into() } else { table[h as usize].into() });
    }
    let (ones, teens, compound) = match gender {
        Gender::M => (ONES_M, TEENS_M, ONES_M),
        Gender::F => (
            ONES_F,
            TEENS_F,
            [
                COMPOUND_F[0],
                COMPOUND_F[1],
                COMPOUND_F[2],
                COMPOUND_F[3],
                COMPOUND_F[4],
                COMPOUND_F[5],
                COMPOUND_F[6],
                COMPOUND_F[7],
                COMPOUND_F[8],
                COMPOUND_F[9],
                "",
            ],
        ),
    };
    if (1..=10).contains(&r) {
        parts.push(ones[r as usize].into());
    } else if (11..=19).contains(&r) {
        parts.push(teens[(r - 10) as usize].into());
    } else if r >= 20 {
        let (u, t) = (r % 10, r / 10);
        parts.push(if u == 0 { TENS[t as usize].into() } else { format!("{}{WAW}{}", compound[u as usize], TENS[t as usize]) });
    }
    parts.join(WAW)
}

fn ar_scale(g: u32, k: usize, hf: Hundreds, construct: bool) -> String {
    let (singular, dual, plural, accusative) = SCALES[k];
    if g == 1 {
        return singular.into();
    }
    if g == 2 {
        return dual.into();
    }
    let r = g % 100;
    let noun = if r <= 2 {
        singular
    } else if r <= 10 {
        plural
    } else if construct {
        singular
    } else {
        accusative
    };
    format!("{} {noun}", ar_group(g, Gender::M, hf, true))
}

fn ar_integer(digits: &str, gender: Gender, hf: Hundreds, noun_follows: bool) -> String {
    if digits == "0" {
        return ZERO.into();
    }
    let gs = groups(digits);
    let mut parts = Vec::new();
    for k in (1..gs.len()).rev() {
        if gs[k] == 0 {
            continue;
        }
        let is_last = gs[..k].iter().all(|x| *x == 0);
        parts.push(ar_scale(gs[k], k, hf, is_last && noun_follows));
    }
    if gs[0] > 0 {
        parts.push(ar_group(gs[0], gender, hf, false));
    }
    parts.join(WAW)
}

fn ar_count(digits: &str, f: &Forms, hf: Hundreds) -> String {
    match digits {
        "0" => format!("{ZERO} {}", f.singular),
        "1" => f.one.map(String::from).unwrap_or_else(|| format!("{} {}", f.singular, if f.gender == Gender::M { ONES_M[1] } else { ONES_F[1] })),
        "2" => f.dual.into(),
        _ => {
            let r = last_two(digits);
            let noun = if r <= 2 {
                f.singular
            } else if r <= 10 {
                f.plural
            } else {
                f.accusative
            };
            format!("{} {noun}", ar_integer(digits, f.gender, hf, true))
        }
    }
}

fn ar_plain(int: &str, frac: &str, hf: Hundreds) -> String {
    let it = ar_integer(int, Gender::M, hf, false);
    if frac.is_empty() {
        return it;
    }
    let lead = frac.len() - frac.trim_start_matches('0').len();
    let rest = &frac[lead..];
    let mut words: Vec<String> = vec![ZERO.into(); lead];
    if !rest.is_empty() {
        words.push(ar_integer(rest, Gender::M, hf, false));
    }
    format!("{it} فاصلة {}", words.join(" "))
}

// ------------------------------------------------------------------ English

fn en_group(g: u32) -> String {
    let (h, r) = (g / 100, g % 100);
    let mut parts: Vec<String> = Vec::new();
    if h > 0 {
        parts.push(format!("{} Hundred", EN_SMALL[h as usize]));
    }
    if r > 0 && r < 20 {
        parts.push(EN_SMALL[r as usize].into());
    } else if r >= 20 {
        let t = EN_TENS[(r / 10) as usize];
        parts.push(if r % 10 > 0 { format!("{t}-{}", EN_SMALL[(r % 10) as usize]) } else { t.into() });
    }
    parts.join(" ")
}

fn en_integer(digits: &str) -> String {
    if digits == "0" {
        return EN_SMALL[0].into();
    }
    let gs = groups(digits);
    let mut parts = Vec::new();
    for k in (0..gs.len()).rev() {
        if gs[k] == 0 {
            continue;
        }
        parts.push(if k == 0 { en_group(gs[k]) } else { format!("{} {}", en_group(gs[k]), EN_SCALES[k]) });
    }
    parts.join(" ")
}

fn en_count(digits: &str, f: &EnForms) -> String {
    if digits == "1" {
        return f.one.map(String::from).unwrap_or_else(|| format!("One {}", f.singular));
    }
    format!("{} {}", en_integer(digits), f.plural)
}

// ------------------------------------------------------------------ engine

fn increment(digits: &str) -> String {
    let mut a: Vec<u8> = digits.bytes().collect();
    let mut i = a.len();
    loop {
        if i == 0 {
            a.insert(0, b'1');
            break;
        }
        i -= 1;
        if a[i] == b'9' {
            a[i] = b'0';
        } else {
            a[i] += 1;
            break;
        }
    }
    String::from_utf8(a).unwrap_or_default()
}

/// Round half-up to `d` fraction digits; returns (integer, subunit digits).
fn round_half_up(int: &str, frac: &str, d: usize) -> Result<(String, String), Error> {
    let mut digits = format!("{int}{:0<d$}", &frac[..frac.len().min(d)]);
    if frac.as_bytes().get(d).is_some_and(|c| *c >= b'5') {
        digits = increment(&digits);
    }
    let cut = digits.len() - d;
    let i = digits[..cut].trim_start_matches('0');
    let i = if i.is_empty() { "0" } else { i };
    if i.len() > MAX_INTEGER_DIGITS {
        return Err(Error::TooLarge);
    }
    Ok((i.to_string(), digits[cut..].to_string()))
}

/// Words for `input` (any digits and separators numparse accepts) in `unit`
/// (id, ISO code or alias; "none" for a plain number).
pub fn tafqit(input: &str, unit: &str, o: &Opts) -> Result<String, Error> {
    let n = normalize_number(input).map_err(|_| Error::Invalid)?;
    let u = Unit::find(unit).ok_or(Error::UnknownUnit)?;
    let body = phrase(&n.integer, &n.fraction, u, o)?;
    let mut parts = Vec::new();
    for p in [o.prefix.trim(), body.as_str(), o.suffix.trim()] {
        if !p.is_empty() {
            parts.push(p);
        }
    }
    Ok(parts.join(" "))
}

fn phrase(int: &str, frac: &str, u: &Unit, o: &Opts) -> Result<String, Error> {
    if int.len() > MAX_INTEGER_DIGITS {
        return Err(Error::TooLarge);
    }
    let Some(forms) = u.forms else {
        if frac.len() > 15 {
            return Err(Error::TooManyDecimals);
        }
        return Ok(match o.lang {
            Lang::Ar => ar_plain(int, frac, o.hundreds),
            Lang::En => {
                let it = en_integer(int);
                if frac.is_empty() {
                    it
                } else {
                    let ds: Vec<&str> = frac.bytes().map(|b| EN_SMALL[usize::from(b - b'0')]).collect();
                    format!("{it} Point {}", ds.join(" "))
                }
            }
        });
    };
    let (mut int, mut sub) = (int.to_string(), "0".to_string());
    if !frac.is_empty() {
        let s = u.sub.ok_or(Error::FractionNotSupported)?;
        let d = s.ratio.to_string().len() - 1;
        let mut sd = format!("{frac:0<d$}");
        if frac.len() > d {
            let (i, x) = round_half_up(&int, frac, d)?;
            int = i;
            sd = x;
        }
        let t = sd.trim_start_matches('0');
        sub = if t.is_empty() { "0".into() } else { t.into() };
    }
    let count = |digits: &str, f: &Forms, en: Option<&EnForms>| -> Result<String, Error> {
        match o.lang {
            Lang::Ar => Ok(ar_count(digits, f, o.hundreds)),
            Lang::En => en.map(|e| en_count(digits, e)).ok_or(Error::NoLanguageForms),
        }
    };
    if sub == "0" {
        return count(&int, &forms, u.en.as_ref());
    }
    let s = u.sub.ok_or(Error::FractionNotSupported)?;
    let sub_text = count(&sub, &s.forms, s.en.as_ref())?;
    if int == "0" {
        return Ok(sub_text);
    }
    let joiner = if o.lang == Lang::Ar { WAW } else { " and " };
    Ok(format!("{}{joiner}{sub_text}", count(&int, &forms, u.en.as_ref())?))
}

/// Words for an amount in minor units (for flag texts: "in words the figure reads …").
pub fn money_words(m: model::Money, currency: Option<&str>, lang: Lang) -> Option<String> {
    let unit = currency.and_then(Unit::find).map_or("none", |u| u.id);
    let plain = model::Money::new(m.minor.abs(), m.scale).to_string();
    tafqit(&plain, unit, &Opts { lang, ..Default::default() }).ok()
}
