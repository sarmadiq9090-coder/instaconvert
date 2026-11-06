//! Dates. Day/month order is settled by the column's unambiguous dates (13/01 can only be
//! d/m), else by the document's other date columns. Unsettled or contradicting: the
//! table is flagged and every date that reads both ways is flagged with both readings.
//! Never guessed. Dates with a month name ("Nov 15, 2026") need no order.
//! Years are never repaired (3-digit years are flagged, not "fixed").

use linkme::distributed_slice;
use model::walk::cells_with;
use model::{CHECKS, Calendar, Check, Document, Flag, Reason, Role};
use numparse::{DateError, DateIssue, parse_date};

pub struct Dates;

#[distributed_slice(CHECKS)]
static DATES: &dyn Check = &Dates;

static REASONS: &[Reason] = &[
    Reason { key: "date_unparsed", ar: "تعذّرت قراءة التاريخ «{raw}»", en: "Could not read the date “{raw}”" },
    Reason {
        key: "date_three_digit_year",
        ar: "السنة من ثلاثة أرقام «{raw}»: رقم مفقود، لم نخمّنه",
        en: "Three-digit year in “{raw}”: a digit is missing; we did not guess it",
    },
    Reason { key: "date_out_of_range", ar: "يوم أو شهر غير ممكن في «{raw}»", en: "Impossible day or month in “{raw}”" },
    Reason { key: "date_two_digit_year", ar: "السنة من رقمين؛ افترضنا {year}", en: "Two-digit year; we assumed {year}" },
    Reason { key: "date_excel_serial", ar: "رقم تسلسلي من إكسل حُوِّل إلى {iso}", en: "Excel serial number converted to {iso}" },
    Reason {
        key: "date_mixed_scripts", ar: "أرقام هندية وعربية مختلطة في التاريخ", en: "Western and Arabic-Indic digits mixed in the date"
    },
    Reason {
        key: "date_order_unknown",
        ar: "لا يتضح في هذا العمود هل اليوم قبل الشهر أم بعده",
        en: "This column never shows whether the day comes before the month",
    },
    Reason {
        key: "date_order_conflict",
        ar: "في هذا العمود تواريخ لا تُقرأ إلا يومًا/شهرًا وأخرى لا تُقرأ إلا شهرًا/يومًا",
        en: "This column has dates that only read as day/month and others that only read as month/day",
    },
    Reason {
        key: "date_ambiguous", ar: "«{raw}» قد يكون {dmy} أو {mdy}؛ لم نخمّن", en: "“{raw}” could be {dmy} or {mdy}; we did not guess"
    },
    Reason { key: "date_back", ar: "التاريخ أقدم من الصف السابق ({prev})", en: "Date is earlier than the previous row ({prev})" },
    Reason {
        key: "date_outlier", ar: "التاريخ بعيد عن بقية الكشف: هل السنة صحيحة؟", en: "Date is far from the rest of the statement: is the year right?"
    },
];

fn raw_of(c: &model::Cell) -> &str {
    c.fix.as_ref().map_or(c.raw.as_str(), |f| f.raw.as_str())
}

/// (only d/m, only m/d): dates that read one way only.
fn order_votes<'a>(raws: impl Iterator<Item = &'a str>) -> (usize, usize) {
    raws.fold((0, 0), |(a, b), raw| match (parse_date(raw, true), parse_date(raw, false)) {
        (Ok(_), Err(_)) => (a + 1, b),
        (Err(_), Ok(_)) => (a, b + 1),
        _ => (a, b),
    })
}

/// `Some(true)` = d/m, `Some(false)` = m/d, `None` = no evidence or both kinds.
fn settle(only_dmy: usize, only_mdy: usize) -> Option<bool> {
    match (only_dmy, only_mdy) {
        (a, 0) if a > 0 => Some(true),
        (0, b) if b > 0 => Some(false),
        _ => None,
    }
}

fn is_ambiguous(raw: &str) -> bool {
    parse_date(raw, true).is_ok_and(|p| p.issues.contains(&DateIssue::DayMonthAmbiguous))
}

fn days(y: u32, m: u32, d: u32) -> i64 {
    // Days from civil (Hinnant); good enough for distances.
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe
}

impl Check for Dates {
    fn id(&self) -> &'static str {
        "dates"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        for t in &doc.tables {
            let cells: Vec<_> = cells_with(std::slice::from_ref(t), &[Role::Date]).filter(|v| !raw_of(v.cell).trim().is_empty()).collect();
            if cells.is_empty() {
                continue;
            }
            let (only_dmy, only_mdy) = order_votes(cells.iter().map(|v| raw_of(v.cell)));
            let column = settle(only_dmy, only_mdy);
            // Nothing in the column: the document's other date columns may settle it.
            let settled = match (column, only_dmy + only_mdy) {
                (Some(o), _) => Some(o),
                (None, 0) => {
                    let all = doc.tables.iter().flat_map(|x| cells_with(std::slice::from_ref(x), &[Role::Date]).map(|v| raw_of(v.cell)).collect::<Vec<_>>());
                    let (a, b) = order_votes(all.into_iter());
                    settle(a, b)
                }
                (None, _) => None,
            };
            let ambiguous: Vec<_> = cells.iter().filter(|v| is_ambiguous(raw_of(v.cell))).collect();
            if settled.is_none() {
                if only_dmy > 0 && only_mdy > 0 {
                    out.push(Flag::new("dates", "date_order_conflict").on_table(&t.id).arg("dmy", only_dmy).arg("mdy", only_mdy));
                } else if !ambiguous.is_empty() {
                    out.push(Flag::new("dates", "date_order_unknown").on_table(&t.id));
                }
                for v in &ambiguous {
                    let raw = raw_of(v.cell);
                    let (Ok(a), Ok(b)) = (parse_date(raw, true), parse_date(raw, false)) else { continue };
                    out.push(
                        Flag::new("dates", "date_ambiguous")
                            .at(&v.cref())
                            .crop(v.cell.crop_ref.as_ref())
                            .arg("raw", raw)
                            .arg("dmy", a.iso())
                            .arg("mdy", b.iso()),
                    );
                }
            }
            // Order for the rest of the checks; unsettled dates were flagged above.
            let dmy = settled.unwrap_or(only_mdy <= only_dmy);
            let mut prev: Option<(i64, String)> = None;
            let mut parsed = Vec::new();
            for v in &cells {
                let raw = raw_of(v.cell);
                let f = |k: &str| Flag::new("dates", k).at(&v.cref()).crop(v.cell.crop_ref.as_ref()).arg("raw", raw);
                match parse_date(raw, dmy) {
                    Err(DateError::ThreeDigitYear) => out.push(f("date_three_digit_year")),
                    Err(DateError::OutOfRange) => out.push(f("date_out_of_range")),
                    Err(_) => out.push(f("date_unparsed")),
                    Ok(p) => {
                        for i in &p.issues {
                            match i {
                                DateIssue::TwoDigitYear => out.push(f("date_two_digit_year").arg("year", p.y)),
                                DateIssue::ExcelSerial => out.push(f("date_excel_serial").arg("iso", p.iso()).warn()),
                                DateIssue::MixedScripts => out.push(f("date_mixed_scripts")),
                                DateIssue::BidiMarks | DateIssue::DayMonthAmbiguous => {}
                            }
                        }
                        if p.cal == Calendar::Gregorian {
                            let n = days(p.y, p.m, p.d);
                            if let Some((pn, ps)) = &prev
                                && n < *pn
                            {
                                out.push(f("date_back").arg("prev", ps).warn());
                            }
                            prev = Some((n, p.iso()));
                            parsed.push((v.cref(), n, v.cell.crop_ref.clone(), raw.to_string(), p.y));
                        }
                    }
                }
            }
            if parsed.len() >= 3 {
                let mut ns: Vec<(i64, u32)> = parsed.iter().map(|p| (p.1, p.4)).collect();
                ns.sort_unstable();
                let (median, median_year) = ns[ns.len() / 2];
                // A different year far from the rest: a misread year digit, not a long statement.
                for (r, n, crop, raw, y) in &parsed {
                    if *y != median_year && (n - median).abs() > 200 {
                        out.push(Flag::new("dates", "date_outlier").at(r).crop(crop.as_ref()).arg("raw", raw));
                    }
                }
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

    fn reasons(rows: &[&[&str]]) -> Vec<String> {
        let d = doc(vec![table("t0", Shape::NoTotal, &[("d", Role::Date)], rows)]);
        Dates.run(&d).into_iter().map(|f| f.reason).collect()
    }

    #[test]
    fn column_decides_order() {
        assert!(reasons(&[&["03/01/2026"], &["15/01/2026"], &["20/01/2026"]]).is_empty());
        assert_eq!(reasons(&[&["03/01/2026"], &["04/01/2026"]]), vec!["date_order_unknown", "date_ambiguous", "date_ambiguous"]);
        // English m/d settled by one date that only reads m/d.
        assert!(reasons(&[&["03/01/2026"], &["03/15/2026"], &["03/20/2026"]]).is_empty());
        // Month names need no order.
        assert!(reasons(&[&["Nov 3, 2026"], &["Nov 4, 2026"], &["٥ تشرين الثاني ٢٠٢٦"]]).is_empty());
    }

    #[test]
    fn ambiguous_dates_carry_both_readings() {
        let d = doc(vec![table("t0", Shape::NoTotal, &[("d", Role::Date)], &[&["03/04/2026"]])]);
        let f = Dates.run(&d);
        let a = f.iter().find(|f| f.reason == "date_ambiguous").unwrap();
        assert_eq!((a.args["dmy"].as_str(), a.args["mdy"].as_str()), ("2026-04-03", "2026-03-04"));
    }

    #[test]
    fn contradicting_column_is_flagged_not_outvoted() {
        let r = reasons(&[&["13/01/2026"], &["14/01/2026"], &["01/15/2026"], &["02/03/2026"]]);
        assert!(r.contains(&"date_order_conflict".to_string()) && r.contains(&"date_ambiguous".to_string()), "{r:?}");
    }

    #[test]
    fn another_date_column_settles_it() {
        let mut d = doc(vec![table("t0", Shape::NoTotal, &[("d", Role::Date)], &[&["03/04/2026"]])]);
        d.tables.push(table("t1", Shape::NoTotal, &[("d", Role::Date)], &[&["25/04/2026"]]));
        assert!(Dates.run(&d).iter().all(|f| !f.reason.starts_with("date_order") && f.reason != "date_ambiguous"));
    }

    #[test]
    fn never_repairs_years() {
        assert_eq!(reasons(&[&["03/01/024"], &["15/01/2026"], &["16/01/2026"]]), vec!["date_three_digit_year"]);
        assert_eq!(reasons(&[&["13/01/2026"], &["15/01/2025"], &["16/01/2026"], &["17/01/2026"]]), vec!["date_back", "date_outlier"]);
    }
}
