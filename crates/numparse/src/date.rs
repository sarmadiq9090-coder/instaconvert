//! Strict dates: Gregorian and Hijri, Western or Arabic-Indic digits.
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

/// `dmy`: true when the column (or document) writes day before month.
pub fn parse_date(raw: &str, dmy: bool) -> Result<ParsedDate, DateError> {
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
