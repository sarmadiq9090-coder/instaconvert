//! Strict dates: Gregorian and Hijri, Western or Arabic-Indic digits, numeric or with a
//! month name ("Nov 15, 2026", "15-Nov-26", «١٥ تشرين الثاني ٢٠٢٦», «٣ رمضان ١٤٤٥ هـ»).
//! Never "repairs" a year (the bake-off VLM turned 024 into 2024 silently).

use model::Calendar;

use crate::script::{digit_value, is_bidi_mark};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedDate {
    pub y: u32,
    pub m: u32,
    pub d: u32,
    pub cal: Calendar,
    pub issues: Vec<DateIssue>,
}

impl ParsedDate {
    pub fn iso(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.y, self.m, self.d)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateIssue {
    /// Both day and month ≤ 12: order taken from the column (`d/m` by default).
    DayMonthAmbiguous,
    /// Two-digit year: century assumed (20xx / 14xx).
    TwoDigitYear,
    MixedScripts,
    BidiMarks,
    /// An Excel serial number (e.g. 45678) instead of a date.
    ExcelSerial,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DateError {
    Empty,
    NotADate,
    /// A 3-digit year ("024"): a digit was lost. Never guessed.
    ThreeDigitYear,
    /// Day or month out of range (31/02, 13th month…).
    OutOfRange,
}

/// `dmy`: true when the column (or document) writes day before month. Dates with a
/// month name never depend on it.
pub fn parse_date(raw: &str, dmy: bool) -> Result<ParsedDate, DateError> {
    if raw.chars().any(|c| c.is_alphabetic()) {
        return parse_named(raw);
    }
    let mut issues = Vec::new();
    let mut parts: Vec<String> = vec![String::new()];
    let mut script = None;
    for c in raw.trim().chars() {
        if is_bidi_mark(c) {
            if !issues.contains(&DateIssue::BidiMarks) {
                issues.push(DateIssue::BidiMarks);
            }
            continue;
        }
        if let Some((d, s)) = digit_value(c) {
            if script.is_some_and(|x| x != s) && !issues.contains(&DateIssue::MixedScripts) {
                issues.push(DateIssue::MixedScripts);
            }
            script = Some(s);
            parts.last_mut().unwrap().push(char::from(b'0' + d));
        } else if matches!(c, '/' | '-' | '.' | '\\' | '\u{060D}') {
            if parts.last().unwrap().is_empty() {
                return Err(DateError::NotADate);
            }
            parts.push(String::new());
        } else if c == ' ' {
            continue;
        } else {
            return Err(DateError::NotADate);
        }
    }
    if parts.len() == 1 && parts[0].is_empty() {
        return Err(DateError::Empty);
    }
    if parts.len() == 1 {
        // Excel serial: 5 digits in a sane range (1990..2100).
        let n: u32 = parts[0].parse().map_err(|_| DateError::NotADate)?;
        if (32874..=73415).contains(&n) && parts[0].len() == 5 {
            let (y, m, d) = excel_serial_to_ymd(n);
            issues.push(DateIssue::ExcelSerial);
            return Ok(ParsedDate { y, m, d, cal: Calendar::Gregorian, issues });
        }
        return Err(DateError::NotADate);
    }
    if parts.len() != 3 || parts.iter().any(|p| p.is_empty() || p.len() > 4) {
        return Err(DateError::NotADate);
    }
    let lens: Vec<usize> = parts.iter().map(|p| p.len()).collect();
    let nums: Vec<u32> = parts.iter().map(|p| p.parse().unwrap_or(0)).collect();
    let (y_raw, a, b, ylen) = if lens[0] >= 3 {
        (nums[0], nums[1], nums[2], lens[0]) // y/m/d
    } else {
        (nums[2], nums[0], nums[1], lens[2]) // d/m/y or m/d/y
    };
    if lens[0] >= 3 && lens[2] >= 3 {
        return Err(DateError::NotADate);
    }
    if ylen == 3 {
        return Err(DateError::ThreeDigitYear);
    }
    let (m, d) = if lens[0] >= 3 {
        (a, b)
    } else if dmy {
        (b, a)
    } else {
        (a, b)
    };
    if lens[0] < 3 && a <= 12 && b <= 12 && a != b {
        issues.push(DateIssue::DayMonthAmbiguous);
    }
    let mut y = y_raw;
    let mut cal = if (1300..=1600).contains(&y) { Calendar::Hijri } else { Calendar::Gregorian };
    if ylen <= 2 {
        issues.push(DateIssue::TwoDigitYear);
        y += 2000;
        cal = Calendar::Gregorian;
    }
    if cal == Calendar::Gregorian && !(1900..=2100).contains(&y) {
        return Err(DateError::OutOfRange);
    }
    let max_day = match cal {
        Calendar::Gregorian => days_in_month(y, m),
        Calendar::Hijri => {
            if (1..=12).contains(&m) {
                30
            } else {
                0
            }
        }
    };
    if !(1..=12).contains(&m) || d == 0 || d > max_day {
        return Err(DateError::OutOfRange);
    }
    Ok(ParsedDate { y, m, d, cal, issues })
}

/// Month names, folded (see [`fold`]): (words, month, Hijri?). Longer names first so
/// «ربيع الاول» is not read as «ربيع».
const MONTHS: &[(&str, u32, bool)] = &[
    // Levantine / Iraqi (Gregorian)
    ("كانون الثاني", 1, false),
    ("كانون ثاني", 1, false),
    ("شباط", 2, false),
    ("اذار", 3, false),
    ("نيسان", 4, false),
    ("ايار", 5, false),
    ("حزيران", 6, false),
    ("تموز", 7, false),
    ("اب", 8, false),
    ("ايلول", 9, false),
    ("تشرين الاول", 10, false),
    ("تشرين اول", 10, false),
    ("تشرين الثاني", 11, false),
    ("تشرين ثاني", 11, false),
    ("كانون الاول", 12, false),
    ("كانون اول", 12, false),
    // Egyptian / Gulf (Gregorian)
    ("يناير", 1, false),
    ("فبراير", 2, false),
    ("مارس", 3, false),
    ("ابريل", 4, false),
    ("مايو", 5, false),
    ("يونيو", 6, false),
    ("يونيه", 6, false),
    ("يوليو", 7, false),
    ("يوليه", 7, false),
    ("اغسطس", 8, false),
    ("سبتمبر", 9, false),
    ("اكتوبر", 10, false),
    ("نوفمبر", 11, false),
    ("ديسمبر", 12, false),
    // Hijri
    ("المحرم", 1, true),
    ("محرم", 1, true),
    ("صفر", 2, true),
    ("ربيع الاول", 3, true),
    ("ربيع الاخر", 4, true),
    ("ربيع الثاني", 4, true),
    ("جمادي الاولي", 5, true),
    ("جمادي الاول", 5, true),
    ("جمادي الاخره", 6, true),
    ("جمادي الثانيه", 6, true),
    ("جمادي الاخر", 6, true),
    ("رجب", 7, true),
    ("شعبان", 8, true),
    ("رمضان", 9, true),
    ("شوال", 10, true),
    ("ذو القعده", 11, true),
    ("ذي القعده", 11, true),
    ("ذو الحجه", 12, true),
    ("ذي الحجه", 12, true),
    // English
    ("january", 1, false),
    ("jan", 1, false),
    ("february", 2, false),
    ("feb", 2, false),
    ("march", 3, false),
    ("mar", 3, false),
    ("april", 4, false),
    ("apr", 4, false),
    ("may", 5, false),
    ("june", 6, false),
    ("jun", 6, false),
    ("july", 7, false),
    ("jul", 7, false),
    ("august", 8, false),
    ("aug", 8, false),
    ("september", 9, false),
    ("sept", 9, false),
    ("sep", 9, false),
    ("october", 10, false),
    ("oct", 10, false),
    ("november", 11, false),
    ("nov", 11, false),
    ("december", 12, false),
    ("dec", 12, false),
];

/// Words allowed around a named date: era marks and "of" ("15th of November").
const DATE_FILLERS: &[&str] = &["ه", "هـ", "م", "ad", "ah", "of", "the", "سنه", "عام", "لسنه", "لعام"];

/// Arabic folded for comparing month names (hamza forms, alef maqsura, taa marbuta,
/// marks, tatweel), Latin lowercased.
fn fold(s: &str) -> String {
    s.chars()
        .filter_map(|c| match c {
            'أ' | 'إ' | 'آ' | 'ٱ' => Some('ا'),
            'ى' => Some('ي'),
            'ة' => Some('ه'),
            '\u{064B}'..='\u{065F}' | '\u{0670}' | 'ـ' => None,
            c => Some(c.to_lowercase().next().unwrap_or(c)),
        })
        .collect()
}

/// A date with a month name. Exactly one month name and two numbers (day, year); the
/// year is the number with 3+ digits, else the second one ("15-Nov-26", "Nov 15, 26").
/// Any other word, a second month name or a third number: not a date.
fn parse_named(raw: &str) -> Result<ParsedDate, DateError> {
    let mut issues = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut nums: Vec<(String, usize)> = Vec::new(); // (digits, word position)
    let mut script = None;
    let cleaned: String = raw
        .chars()
        .filter(|c| {
            let bidi = is_bidi_mark(*c);
            if bidi && !issues.contains(&DateIssue::BidiMarks) {
                issues.push(DateIssue::BidiMarks);
            }
            !bidi
        })
        .map(|c| if matches!(c, '/' | '-' | ',' | '.' | '،' | '\\' | '\u{060D}') { ' ' } else { c })
        .collect();
    for tok in cleaned.split_whitespace() {
        let mut digits = String::new();
        let mut rest = String::new();
        for c in tok.chars() {
            match digit_value(c) {
                Some((d, s)) if rest.is_empty() => {
                    if script.is_some_and(|x| x != s) && !issues.contains(&DateIssue::MixedScripts) {
                        issues.push(DateIssue::MixedScripts);
                    }
                    script = Some(s);
                    digits.push(char::from(b'0' + d));
                }
                Some(_) => return Err(DateError::NotADate),
                None => rest.push(c),
            }
        }
        let rest = fold(&rest);
        if !digits.is_empty() {
            // Ordinals "15th", "1st", "2nd", "3rd"; an era mark glued on ("2026م").
            if !matches!(rest.as_str(), "" | "st" | "nd" | "rd" | "th" | "م" | "ه") {
                return Err(DateError::NotADate);
            }
            nums.push((digits, words.len()));
        } else {
            words.push(rest);
        }
    }
    // Find the month name (one or two words), the rest must be fillers.
    let mut month: Option<(u32, bool)> = None;
    let mut i = 0;
    while i < words.len() {
        let two = words.get(i + 1).map(|n| format!("{} {n}", words[i]));
        if let Some((_, m, h)) = two.as_deref().and_then(|t| MONTHS.iter().find(|(k, _, _)| *k == t)) {
            if month.replace((*m, *h)).is_some() {
                return Err(DateError::NotADate);
            }
            i += 2;
        } else if let Some((_, m, h)) = MONTHS.iter().find(|(k, _, _)| *k == words[i]) {
            if month.replace((*m, *h)).is_some() {
                return Err(DateError::NotADate);
            }
            i += 1;
        } else if DATE_FILLERS.contains(&words[i].as_str()) {
            i += 1;
        } else {
            return Err(DateError::NotADate);
        }
    }
    let Some((m, hijri)) = month else { return Err(DateError::NotADate) };
    let [(a, _), (b, _)] = nums.as_slice() else { return Err(DateError::NotADate) };
    let (day, year) = match (a.len(), b.len()) {
        (1..=2, 3..=4) => (a, b),
        (3..=4, 1..=2) => (b, a),
        (1..=2, 1..=2) => (a, b),
        _ => return Err(DateError::NotADate),
    };
    if year.len() == 3 {
        return Err(DateError::ThreeDigitYear);
    }
    let d: u32 = day.parse().map_err(|_| DateError::NotADate)?;
    let mut y: u32 = year.parse().map_err(|_| DateError::NotADate)?;
    let cal = if hijri { Calendar::Hijri } else { Calendar::Gregorian };
    if year.len() <= 2 {
        issues.push(DateIssue::TwoDigitYear);
        y += if hijri { 1400 } else { 2000 };
    }
    let ok_year = if hijri { (1300..=1600).contains(&y) } else { (1900..=2100).contains(&y) };
    let max_day = if hijri { 30 } else { days_in_month(y, m) };
    if !ok_year || d == 0 || d > max_day {
        return Err(DateError::OutOfRange);
    }
    Ok(ParsedDate { y, m, d, cal, issues })
}

fn days_in_month(y: u32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (y.is_multiple_of(4) && !y.is_multiple_of(100)) || y.is_multiple_of(400) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Excel 1900 date system: serial = days since 1899-12-30 (valid for serials ≥ 61).
fn excel_serial_to_ymd(n: u32) -> (u32, u32, u32) {
    // Howard Hinnant's civil_from_days, on days since 1970-01-01.
    let z = i64::from(n) - 25_569 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y as u32, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ymd(raw: &str) -> Option<(u32, u32, u32, Calendar)> {
        parse_date(raw, true).ok().map(|p| (p.y, p.m, p.d, p.cal))
    }

    #[test]
    fn month_names() {
        let g = Calendar::Gregorian;
        for raw in [
            "Nov 15, 2026",
            "15 Nov 2026",
            "15-Nov-2026",
            "November 15 2026",
            "15th of November, 2026",
            "١٥ تشرين الثاني ٢٠٢٦",
            "15 تشرين الثاني 2026م",
            "١٥ نوفمبر ٢٠٢٦",
        ] {
            assert_eq!(ymd(raw), Some((2026, 11, 15, g)), "{raw}");
        }
        assert_eq!(ymd("1 آب 2026"), Some((2026, 8, 1, g)));
        assert_eq!(ymd("3 أيار 2026"), Some((2026, 5, 3, g)));
        assert_eq!(ymd("١ كانون الثاني ٢٠٢٦"), Some((2026, 1, 1, g)));
        assert_eq!(ymd("٣ رمضان ١٤٤٥ هـ"), Some((1445, 9, 3, Calendar::Hijri)));
        assert_eq!(ymd("10 ربيع الأول 1446"), Some((1446, 3, 10, Calendar::Hijri)));
        let p = parse_date("15-Nov-26", true).unwrap();
        assert_eq!((p.y, p.issues.clone()), (2026, vec![DateIssue::TwoDigitYear]));
        // A month name never depends on the column's d/m order.
        assert_eq!(parse_date("Nov 3, 2026", false).unwrap().d, parse_date("Nov 3, 2026", true).unwrap().d);
    }

    #[test]
    fn bad_named_dates() {
        assert_eq!(parse_date("31 Feb 2026", true), Err(DateError::OutOfRange));
        assert_eq!(parse_date("15 Nov 026", true), Err(DateError::ThreeDigitYear));
        for raw in ["Nov 2026", "15 Nov Dec 2026", "15 Novembr 2026", "15 Nov 2026 x", "Nov 15 16 2026"] {
            assert!(parse_date(raw, true).is_err(), "{raw}");
        }
    }
}
