//! Hijri dates (Umm al-Qura, via the MIT `hijri_date` crate). A valid Hijri date is
//! never flagged and never converted in place: the original stays as printed. Flags:
//! - a day the month does not have (30 in a 29-day month);
//! - a year outside the table's range (1357–1499 AH): cannot be checked;
//! - a row whose Hijri and Gregorian dates disagree by more than a day;
//! - a Hijri date earlier than the row before it.

use check_common::{days, field, field_flag, field_raw};
use linkme::distributed_slice;
use model::walk::{cells_with, display_text};
use model::{CHECKS, Calendar, Check, Document, Flag, Reason, Role};
use numparse::parse_date;

pub struct Hijri;

#[distributed_slice(CHECKS)]
static HIJRI: &dyn Check = &Hijri;

static REASONS: &[Reason] = &[
    Reason {
        key: "hijri_bad_day",
        ar: "الشهر {month} من سنة {year} هـ عدد أيامه {len}؛ اليوم في «{raw}» غير ممكن",
        en: "Month {month} of {year} AH has {len} days; the day in “{raw}” is not possible",
    },
    Reason {
        key: "hijri_unchecked",
        ar: "تاريخ هجري خارج المدى الذي نتحقق منه (1357–1499 هـ): «{raw}»",
        en: "Hijri date outside the range we can check (1357–1499 AH): “{raw}”",
    },
    Reason {
        key: "hijri_mismatch",
        ar: "التاريخ الهجري «{raw}» يوافق {gregorian} ولا يطابق التاريخ الميلادي في الصف «{other}»",
        en: "The Hijri date “{raw}” is {gregorian}, which does not match the Gregorian date in the row “{other}”",
    },
    Reason {
        key: "hijri_back", ar: "التاريخ الهجري أقدم من الصف السابق ({prev})", en: "The Hijri date is earlier than the previous row ({prev})"
    },
];

/// What we know about a Hijri date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HijriCheck {
    /// Valid; the Gregorian date it falls on.
    Ok {
        y: u32,
        m: u32,
        d: u32,
    },
    BadDay {
        len: u32,
    },
    OutOfRange,
}

/// Month length from the Umm al-Qura table. The crate panics outside its range, so the
/// range is checked first and any panic is still contained.
fn month_len(y: u32, m: u32) -> Option<u32> {
    if !(1357..=1499).contains(&y) || !(1..=12).contains(&m) {
        return None;
    }
    std::panic::catch_unwind(|| hijri_date::HijriDate::from_hijri(y as usize, m as usize, 1).ok().map(|h| h.month_len() as u32)).ok().flatten()
}

pub fn check_hijri(y: u32, m: u32, d: u32) -> HijriCheck {
    let Some(len) = month_len(y, m) else { return HijriCheck::OutOfRange };
    if d == 0 || d > len {
        return HijriCheck::BadDay { len };
    }
    match std::panic::catch_unwind(|| hijri_date::HijriDate::from_hijri(y as usize, m as usize, d as usize).ok()) {
        Ok(Some(h)) => HijriCheck::Ok { y: h.year_gr() as u32, m: h.month_gr() as u32, d: h.day_gr() as u32 },
        _ => HijriCheck::OutOfRange,
    }
}

impl Check for Hijri {
    fn id(&self) -> &'static str {
        "hijri"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        for t in &doc.tables {
            let date_cols: Vec<&str> = t.columns.iter().filter(|c| c.role == Role::Date).map(|c| c.key.as_str()).collect();
            let mut prev: Option<((u32, u32, u32), String)> = None;
            for v in cells_with(std::slice::from_ref(t), &[Role::Date]) {
                let raw = display_text(v.cell);
                let Ok(p) = parse_date(raw, true) else { continue }; // the dates check flags unreadable dates
                if p.cal != Calendar::Hijri {
                    continue;
                }
                let f = |k: &str| Flag::new("hijri", k).at(&v.cref()).crop(v.cell.crop_ref.as_ref()).arg("raw", raw);
                match check_hijri(p.y, p.m, p.d) {
                    HijriCheck::OutOfRange => out.push(f("hijri_unchecked").warn()),
                    HijriCheck::BadDay { len } => out.push(f("hijri_bad_day").arg("year", p.y).arg("month", p.m).arg("len", len)),
                    HijriCheck::Ok { y, m, d } => {
                        let iso = format!("{y:04}-{m:02}-{d:02}");
                        // Another date column on the same row in Gregorian: they must agree (±1 day).
                        for other in date_cols.iter().filter(|k| **k != v.column.key) {
                            let Some(oc) = v.row.cell(other) else { continue };
                            let oraw = display_text(oc);
                            if let Ok(g) = parse_date(oraw, true).or_else(|_| parse_date(oraw, false))
                                && g.cal == Calendar::Gregorian
                                && (days(g.y, g.m, g.d) - days(y, m, d)).abs() > 1
                            {
                                out.push(f("hijri_mismatch").arg("gregorian", &iso).arg("other", oraw));
                            }
                        }
                    }
                }
                let key = (p.y, p.m, p.d);
                if let Some((pk, praw)) = &prev
                    && key < *pk
                {
                    out.push(f("hijri_back").arg("prev", praw).warn());
                }
                prev = Some((key, raw.to_string()));
            }
        }
        for k in ["doc_date", "invoice_date"] {
            let Some(fd) = field(doc, k) else { continue };
            let Ok(p) = parse_date(field_raw(fd), true) else { continue };
            if p.cal != Calendar::Hijri {
                continue;
            }
            match check_hijri(p.y, p.m, p.d) {
                HijriCheck::OutOfRange => out.push(field_flag("hijri", "hijri_unchecked", fd).warn()),
                HijriCheck::BadDay { len } => out.push(field_flag("hijri", "hijri_bad_day", fd).arg("year", p.y).arg("month", p.m).arg("len", len)),
                HijriCheck::Ok { .. } => {}
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::Shape;
    use model::build::{doc, table};

    #[test]
    fn umm_al_qura_month_lengths() {
        // 1 Ramadan 1445 AH = 2024-03-11 (Umm al-Qura).
        assert_eq!(check_hijri(1445, 9, 1), HijriCheck::Ok { y: 2024, m: 3, d: 11 });
        // Ramadan 1445 had 30 days, Shaʿban 1445 had 29.
        assert!(matches!(check_hijri(1445, 9, 30), HijriCheck::Ok { .. }));
        assert_eq!(check_hijri(1445, 8, 30), HijriCheck::BadDay { len: 29 });
        assert_eq!(check_hijri(1300, 1, 1), HijriCheck::OutOfRange);
        assert_eq!(check_hijri(1445, 13, 1), HijriCheck::OutOfRange);
        assert_eq!(check_hijri(1445, 1, 0), HijriCheck::BadDay { len: check_hijri_len(1445, 1) });
    }

    fn check_hijri_len(y: u32, m: u32) -> u32 {
        month_len(y, m).unwrap()
    }

    fn reasons(rows: &[&[&str]]) -> Vec<String> {
        let d = doc(vec![table("t0", Shape::NoTotal, &[("h", Role::Date), ("g", Role::Date)], rows)]);
        Hijri.run(&d).into_iter().map(|f| f.reason).collect()
    }

    #[test]
    fn valid_hijri_is_silent_and_bad_days_are_flagged() {
        assert!(reasons(&[&["1445/09/01", "11/03/2024"], &["1445/09/02", "12/03/2024"]]).is_empty());
        assert_eq!(reasons(&[&["1445/08/30", ""]]), vec!["hijri_bad_day"]);
        assert_eq!(reasons(&[&["1445/09/01", "11/04/2024"]]), vec!["hijri_mismatch"]);
        assert_eq!(reasons(&[&["1445/09/05", ""], &["1445/09/01", ""]]), vec!["hijri_back"]);
        // Arabic-Indic digits.
        assert_eq!(reasons(&[&["٣٠/٠٨/١٤٤٥", ""]]), vec!["hijri_bad_day"]);
    }

    #[test]
    fn letter_date_field() {
        let mut d = doc(vec![]);
        d.fields = vec![model::Field { key: "doc_date".into(), raw: "30/8/1445".into(), ..Default::default() }];
        let f = Hijri.run(&d);
        assert_eq!((f[0].reason.as_str(), f[0].cell.as_deref()), ("hijri_bad_day", Some("field/doc_date")));
    }
}
