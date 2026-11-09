//! Running balance (balance tables): previous balance + credit − debit = balance,
//! per row. A break is flagged at the balance cell; when the neighbours tell
//! which cell was misread, the repair is offered (never applied).
//!
//! Direction: a single «المبلغ» column (or a debit/credit pair read from the other
//! side's point of view) may add to or subtract from the balance. The rows decide
//! (prev ± amount = balance), else the header (صرف/مدين/سحب/debit/withdrawal = out,
//! قبض/دائن/إيداع/credit/deposit = in). Rows that agree both ways (a cash book with a
//! per-row in/out mark) give ONE table flag, never a flag on every row.
//!
//! Order: a statement printed newest first is checked from the bottom up
//! (`model::newest_first`), so its rows are not all flagged.
//!
//! The row before the first break: when that row's own balance was never checked (the first
//! row with no opening balance, or a row with an unreadable amount), a misread there explains
//! the break as well as a misread amount does. That row is flagged too, and neither repair is
//! offered as a one-click suggestion.

use linkme::distributed_slice;
use model::{CHECKS, Cell, CellRef, Check, Document, Flag, Money, Reason, Role, RowKind, Shape, Table};

pub struct Balance;

#[distributed_slice(CHECKS)]
static BALANCE: &dyn Check = &Balance;

static REASONS: &[Reason] = &[
    Reason {
        key: "bal_row", ar: "الرصيد لا يتّسق: المتوقع {expected} والمقروء {got}", en: "Balance does not add up: expected {expected}, read {got}"
    },
    Reason {
        key: "bal_fix_balance",
        ar: "الصف التالي يتّسق مع {alt}: الرصيد غالبًا قُرئ خطأ",
        en: "The next row agrees with {alt}: the balance was probably misread",
    },
    Reason { key: "bal_fix_amount", ar: "الأرصدة تتّسق إذا كان المبلغ {alt}", en: "The balances agree if the amount is {alt}" },
    Reason {
        key: "bal_direction",
        ar: "لا يتضح هل المبالغ تُضاف إلى الرصيد أم تُطرح منه ({plus} صفًا بالإضافة و{minus} بالطرح)؛ لم نتحقق من الأرصدة صفًا صفًا",
        en: "Unclear whether the amounts add to or subtract from the balance ({plus} rows add, {minus} subtract); the balances were not checked row by row",
    },
    Reason {
        key: "bal_no_opening", ar: "لا يوجد رصيد افتتاحي؛ الصف الأول لم يُتحقق منه", en: "No opening balance; the first row could not be checked"
    },
    Reason {
        key: "bal_prev_row",
        ar: "أول خلل في الرصيد يأتي بعد هذا الصف، ورصيده لم يُتحقق منه: تتّسق الأرصدة إذا كان {alt}",
        en: "The first break in the balance comes right after this row, whose balance could not be checked: the balances agree if it is {alt}",
    },
];

struct RowVals {
    id: String,
    bal: Option<Money>,
    delta: Option<Money>,
    debit: Option<(String, Money)>,
    credit: Option<(String, Money)>,
    amount: Option<(String, Money)>,
    bal_cell: Option<(String, Option<model::CropRef>)>,
}

fn m(c: Option<&Cell>) -> Option<Money> {
    c.and_then(|c| c.effective()).and_then(|v| v.money())
}

fn vals(t: &Table) -> Vec<RowVals> {
    let key = |r: Role| t.column(r).map(|c| c.key.clone());
    let (kb, kd, kc, ka) = (key(Role::Balance), key(Role::Debit), key(Role::Credit), key(Role::Amount));
    t.rows
        .iter()
        .filter(|r| r.kind == RowKind::Data)
        .map(|r| {
            let get = |k: &Option<String>| k.as_deref().and_then(|k| r.cell(k));
            let empty = |c: Option<&Cell>| c.is_none_or(|c| c.raw.trim().is_empty() && c.fix.is_none());
            let side = |k: &Option<String>| -> Result<Option<(String, Money)>, ()> {
                let c = get(k);
                if empty(c) {
                    return Ok(None);
                }
                m(c).map(|v| Some((k.clone().unwrap(), v))).ok_or(())
            };
            let (dr, cr, am) = (side(&kd), side(&kc), side(&ka));
            let delta = if kd.is_some() || kc.is_some() {
                match (&dr, &cr) {
                    (Ok(d), Ok(c)) => {
                        let d = d.as_ref().map_or(Money::default(), |x| x.1);
                        let c = c.as_ref().map_or(Money::default(), |x| x.1);
                        c.checked_sub(d).ok()
                    }
                    _ => None,
                }
            } else {
                am.clone().ok().flatten().map(|x| x.1)
            };
            RowVals {
                id: r.id.clone(),
                bal: m(get(&kb)),
                delta,
                debit: dr.ok().flatten(),
                credit: cr.ok().flatten(),
                amount: am.ok().flatten(),
                bal_cell: kb.as_ref().and_then(|k| r.cell(k)).map(|c| (c.col.clone(), c.crop_ref.clone())),
            }
        })
        .collect()
}

/// How amounts move the balance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    Adds,
    Subtracts,
    /// Rows agree both ways: (rows that add, rows that subtract).
    Unclear(usize, usize),
}

/// Header words that say which way a single amount column moves the balance (folded).
const OUT_WORDS: &[&str] = &[
    "مدين",
    "صرف",
    "مصروف",
    "مصروفات",
    "المصروف",
    "سحب",
    "سحوبات",
    "مدفوع",
    "مدفوعات",
    "دفع",
    "debit",
    "debits",
    "withdrawal",
    "withdrawals",
    "payment",
    "payments",
    "paid",
    "expense",
    "expenses",
];
const IN_WORDS: &[&str] = &[
    "دائن",
    "قبض",
    "مقبوض",
    "مقبوضات",
    "المقبوض",
    "ايداع",
    "ايداعات",
    "وارد",
    "واردات",
    "credit",
    "credits",
    "deposit",
    "deposits",
    "receipt",
    "receipts",
    "received",
    "income",
];

fn header_direction(t: &Table) -> Option<Direction> {
    let h = t.column(Role::Amount)?.header.as_deref()?;
    let folded = check_common::fold(h);
    let words: Vec<&str> = folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.strip_prefix("ال").filter(|r| r.chars().count() >= 3).unwrap_or(w))
        .collect();
    let has = |list: &[&str]| words.iter().any(|w| list.iter().any(|k| k.strip_prefix("ال").unwrap_or(k) == *w));
    match (has(OUT_WORDS), has(IN_WORDS)) {
        (true, false) => Some(Direction::Subtracts),
        (false, true) => Some(Direction::Adds),
        _ => None,
    }
}

/// The rows' votes decide; a header decides only when no row can. Both kinds of vote:
/// unclear (never a guess, never one flag per row).
fn direction(t: &Table, rows: &[RowVals], opening: Option<Money>) -> Direction {
    let (mut plus, mut minus) = (0usize, 0usize);
    for i in 0..rows.len() {
        let prev = if i == 0 { opening } else { rows[i - 1].bal };
        let (Some(prev), Some(d), Some(b)) = (prev, rows[i].delta, rows[i].bal) else { continue };
        if d.minor == 0 {
            continue;
        }
        if add(prev, d).is_some_and(|x| x.same_value(b)) {
            plus += 1;
        } else if prev.checked_sub(d).is_ok_and(|x| x.same_value(b)) {
            minus += 1;
        }
    }
    match (plus, minus) {
        (_, 0) if plus > 0 => Direction::Adds,
        (0, _) if minus > 0 => Direction::Subtracts,
        (0, 0) => header_direction(t).unwrap_or(Direction::Adds),
        (p, m) => Direction::Unclear(p, m),
    }
}

fn add(a: Money, b: Money) -> Option<Money> {
    a.checked_add(b).ok()
}

impl Check for Balance {
    fn id(&self) -> &'static str {
        "balance"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        for t in doc.tables.iter().filter(|t| t.shape == Shape::Balance) {
            let mut rows = vals(t);
            // In time order: the row before is the one printed below in a newest-first statement.
            if model::newest_first(t) {
                rows.reverse();
            }
            let opening = t.opening_balance.as_ref().and_then(|p| Money::from_parts(p.minor.as_deref()?, p.scale).ok());
            if opening.is_none() && !rows.is_empty() {
                out.push(Flag::new("balance", "bal_no_opening").on_table(&t.id).warn());
            }
            let subtracts = match direction(t, &rows, opening) {
                Direction::Adds => false,
                Direction::Subtracts => true,
                Direction::Unclear(plus, minus) => {
                    out.push(Flag::new("balance", "bal_direction").on_table(&t.id).arg("plus", plus).arg("minus", minus));
                    continue;
                }
            };
            if subtracts {
                for r in &mut rows {
                    r.delta = r.delta.map(|d| Money::new(-d.minor, d.scale));
                }
            }
            // Rows whose balance agrees with the row before it.
            let mut checked = vec![false; rows.len()];
            let mut first_break = true;
            for i in 0..rows.len() {
                let prev = if i == 0 { opening } else { rows[i - 1].bal };
                let (Some(prev), Some(delta), Some(got)) = (prev, rows[i].delta, rows[i].bal) else { continue };
                let Some(expected) = add(prev, delta) else { continue };
                if expected.same_value(got) {
                    checked[i] = true;
                    continue;
                }
                // The balance before the first break was never checked itself: it may be the misread.
                let unchecked_prev = std::mem::take(&mut first_break) && i > 0 && !checked[i - 1];
                let Some((bcol, crop)) = rows[i].bal_cell.clone() else { continue };
                let r = CellRef::new(&t.id, &rows[i].id, &bcol);
                out.push(
                    Flag::new("balance", "bal_row")
                        .at(&r)
                        .crop(crop.as_ref())
                        .arg("expected", expected)
                        .arg("got", got)
                        .impact(got.checked_sub(expected).map(|d| d.minor_string()).unwrap_or_default()),
                );
                let next = rows.get(i + 1);
                let next_agrees_with =
                    |b: Money| next.is_some_and(|n| matches!((n.delta, n.bal), (Some(d), Some(nb)) if add(b, d).is_some_and(|x| x.same_value(nb))));
                if next_agrees_with(expected) && !next_agrees_with(got) {
                    // Written like the printed balance (grouping, digits, sign style).
                    // No suggestion when that shape cannot be read back as the value.
                    let printed = doc.cell(&r).map_or("", raw_of);
                    out.push(suggest(
                        Flag::new("balance", "bal_fix_balance").at(&r).crop(crop.as_ref()).arg("alt", numparse::show_like_in(printed, expected, Role::Balance)),
                        numparse::format_like_in(printed, expected, Role::Balance),
                        expected,
                    ));
                } else if next.is_none() || next_agrees_with(got) {
                    if unchecked_prev
                        && let Some((pcol, pcrop)) = rows[i - 1].bal_cell.clone()
                        && let Ok(alt) = got.checked_sub(delta)
                    {
                        let pr = CellRef::new(&t.id, &rows[i - 1].id, &pcol);
                        let printed = doc.cell(&pr).map_or("", raw_of);
                        out.push(
                            Flag::new("balance", "bal_prev_row").at(&pr).crop(pcrop.as_ref()).arg("alt", numparse::show_like_in(printed, alt, Role::Balance)),
                        );
                    }
                    // The balance is right; the amount on this row was misread.
                    let Ok(need) = got.checked_sub(prev) else { continue };
                    // In the column's own direction: a subtracting column needs the opposite.
                    let need = if subtracts { Money::new(-need.minor, need.scale) } else { need };
                    let target = if let Some((k, _)) = &rows[i].amount {
                        Some((k.clone(), need))
                    } else if let (Some((k, _)), None) = (&rows[i].credit, &rows[i].debit) {
                        (need.minor > 0).then(|| (k.clone(), need))
                    } else if let (Some((k, _)), None) = (&rows[i].debit, &rows[i].credit) {
                        (need.minor < 0).then(|| (k.clone(), Money::new(-need.minor, need.scale)))
                    } else {
                        None
                    };
                    if let Some((k, alt)) = target {
                        let cr = CellRef::new(&t.id, &rows[i].id, &k);
                        let crop = doc.cell(&cr).and_then(|c| c.crop_ref.clone());
                        let printed = doc.cell(&cr).map_or("", raw_of);
                        // In the amount's own column: a debit stays "200 Dr", never "200 Cr".
                        let role = t.columns.iter().find(|c| c.key == k).map_or(Role::Amount, |c| c.role);
                        let f = Flag::new("balance", "bal_fix_amount").at(&cr).crop(crop.as_ref()).arg("alt", numparse::show_like_in(printed, alt, role));
                        // Two repairs explain the break: offer neither as a click.
                        out.push(if unchecked_prev { f } else { suggest(f, numparse::format_like_in(printed, alt, role), alt) });
                    }
                }
            }
        }
        out
    }
}

/// The text the user sees in the cell: a fix's raw if fixed, else the original.
fn raw_of(c: &model::Cell) -> &str {
    model::walk::display_text(c)
}

/// Attach a suggestion only when it reads back as the value (`format_like` said so).
fn suggest(f: Flag, shown: Option<String>, v: Money) -> Flag {
    match shown {
        Some(s) => f.suggest(s).arg("suggestion_minor", v.minor).arg("suggestion_scale", v.scale),
        None => f,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::{doc, table, total};

    fn run(rows: &[&[&str]]) -> Vec<(String, Option<String>, Option<String>)> {
        let mut t = table("t0", Shape::Balance, &[("dr", Role::Debit), ("cr", Role::Credit), ("bal", Role::Balance)], rows);
        t.opening_balance = Some(total("0", "bal"));
        Balance.run(&doc(vec![t])).into_iter().map(|f| (f.reason, f.cell, f.suggestion)).collect()
    }

    #[test]
    fn consistent_chain_has_no_flags() {
        assert!(run(&[&["", "1000", "1000"], &["200", "", "800"], &["", "50", "850"]]).is_empty());
    }

    #[test]
    fn misread_balance_is_located() {
        let f = run(&[&["", "1000", "1000"], &["200", "", "300"], &["", "50", "850"]]);
        assert_eq!(f[0].0, "bal_row");
        assert_eq!(f[1], ("bal_fix_balance".into(), Some("t0/r1/bal".into()), Some("800".into())));
    }

    #[test]
    fn misread_amount_is_located() {
        let f = run(&[&["", "1000", "1000"], &["300", "", "800"], &["", "50", "850"]]);
        assert_eq!(f[0].0, "bal_row");
        assert_eq!(f[1], ("bal_fix_amount".into(), Some("t0/r1/dr".into()), Some("200".into())));
    }

    /// Suggestions keep the printed shape; the typed value stays in the args.
    #[test]
    fn suggestions_keep_the_printed_format() {
        let f = run(&[&["", "1,000,000", "1,000,000"], &["200,000", "", "300,000"], &["", "50,000", "850,000"]]);
        assert_eq!(f[1].2.as_deref(), Some("800,000"));
        let f = run(&[&["", "1,000,000", "1,000,000"], &["300,000", "", "800,000"], &["", "50,000", "850,000"]]);
        assert_eq!(f[1].2.as_deref(), Some("200,000"));
        // Arabic-Indic digits with ٬ ٫ (build::cell only parses ASCII, so set the values here).
        let mut t = table(
            "t0",
            Shape::Balance,
            &[("dr", Role::Debit), ("cr", Role::Credit), ("bal", Role::Balance)],
            &[&["", "1000", "1000"], &["200", "", "300"], &["", "50", "850"]],
        );
        t.rows[1].cells[2].raw = "٣٠٠٫٠٠".into();
        t.rows[1].cells[2].value = Some(model::Value::Money { minor: "30000".into(), scale: 2 });
        t.opening_balance = Some(total("0", "bal"));
        let fl = Balance.run(&doc(vec![t]));
        let fix = fl.iter().find(|f| f.reason == "bal_fix_balance").unwrap();
        assert_eq!(fix.suggestion.as_deref(), Some("٨٠٠٫٠٠"));
        assert_eq!((fix.args["suggestion_minor"].as_str(), fix.args["suggestion_scale"].as_str()), ("800", "0"));
    }

    fn cash_book(header: Option<&str>, rows: &[&[&str]], opening: &str) -> Vec<(String, Option<String>, Option<String>)> {
        let mut t = table("t0", Shape::Balance, &[("amt", Role::Amount), ("bal", Role::Balance)], rows);
        t.columns[0].header = header.map(String::from);
        t.opening_balance = Some(total(opening, "bal"));
        Balance.run(&doc(vec![t])).into_iter().map(|f| (f.reason, f.cell, f.suggestion)).collect()
    }

    /// A cash book whose «المبلغ» column subtracts: no flag on every row any more.
    #[test]
    fn subtracting_amount_column() {
        assert!(cash_book(Some("المبلغ"), &[&["100", "900"], &["50", "850"], &["200", "650"]], "1000").is_empty());
        // A misread amount in a subtracting column gets the right-signed repair.
        let f = cash_book(Some("المبلغ"), &[&["100", "900"], &["80", "850"], &["200", "650"]], "1000");
        assert_eq!(f[0].0, "bal_row");
        assert_eq!(f[1], ("bal_fix_amount".into(), Some("t0/r1/amt".into()), Some("50".into())));
    }

    #[test]
    fn header_decides_when_rows_cannot() {
        // One broken row: no row votes, the header says «صرف» (out).
        let f = cash_book(Some("مبلغ الصرف"), &[&["100", "850"]], "1000");
        assert_eq!(f[0].0, "bal_row");
        let e = Balance.run(&{
            let mut t = table("t0", Shape::Balance, &[("amt", Role::Amount), ("bal", Role::Balance)], &[&["100", "850"]]);
            t.columns[0].header = Some("Withdrawals".into());
            t.opening_balance = Some(total("1000", "bal"));
            doc(vec![t])
        });
        assert_eq!(e[0].args["expected"], "900");
        let e = Balance.run(&{
            let mut t = table("t0", Shape::Balance, &[("amt", Role::Amount), ("bal", Role::Balance)], &[&["100", "850"]]);
            t.columns[0].header = Some("الإيداعات".into());
            t.opening_balance = Some(total("1000", "bal"));
            doc(vec![t])
        });
        assert_eq!(e[0].args["expected"], "1100");
    }

    #[test]
    fn mixed_directions_are_one_table_flag() {
        let f = cash_book(None, &[&["100", "1100"], &["50", "1050"], &["30", "1080"], &["20", "1060"]], "1000");
        assert_eq!(f, vec![("bal_direction".into(), Some("t0".into()), None)]);
    }

    #[test]
    fn newest_first_statement_is_checked_from_the_bottom_up() {
        assert!(run(&[&["", "50", "850"], &["200", "", "800"], &["", "1000", "1000"]]).is_empty());
        // A misread balance: the order still shows in the rows that agree.
        let f = run(&[&["", "10", "860"], &["", "50", "850"], &["200", "", "300"], &["", "1000", "1000"]]);
        assert!(f.contains(&("bal_fix_balance".into(), Some("t0/r2/bal".into()), Some("800".into()))), "{f:?}");
        assert!(f.iter().all(|x| x.1.as_deref() != Some("t0/r3/bal")), "the oldest row agrees with the opening: {f:?}");
    }

    /// No opening balance: the first row is never checked, so when the first break comes
    /// right after it, its balance may be the misread as much as the amount below it.
    #[test]
    fn the_row_before_the_first_break_is_flagged() {
        let t = table(
            "t0",
            Shape::Balance,
            &[("dr", Role::Debit), ("cr", Role::Credit), ("bal", Role::Balance)],
            &[&["", "1000", "1100"], &["200", "", "800"], &["", "50", "850"]],
        );
        let f = Balance.run(&doc(vec![t]));
        let got: Vec<_> = f.iter().map(|f| (f.reason.as_str(), f.cell.as_deref(), f.args.get("alt").map(String::as_str), f.suggestion.as_deref())).collect();
        assert_eq!(
            got,
            vec![
                ("bal_no_opening", Some("t0"), None, None),
                ("bal_row", Some("t0/r1/bal"), None, None),
                ("bal_prev_row", Some("t0/r0/bal"), Some("1000"), None),
                // Two repairs explain the break: neither is a click.
                ("bal_fix_amount", Some("t0/r1/dr"), Some("300"), None),
            ]
        );
        assert_eq!(f[2].severity, model::Severity::Error);
        // Newest first: the row before in time is the one printed below.
        let t = table(
            "t0",
            Shape::Balance,
            &[("dr", Role::Debit), ("cr", Role::Credit), ("bal", Role::Balance)],
            &[&["", "50", "850"], &["200", "", "800"], &["", "1000", "1100"]],
        );
        let f = Balance.run(&doc(vec![t]));
        assert!(f.iter().any(|f| f.reason == "bal_prev_row" && f.cell.as_deref() == Some("t0/r2/bal")), "{f:?}");
        // Only the first break: a later one has a checked row before it.
        let f = run(&[&["", "1000", "1000"], &["200", "", "800"], &["", "50", "900"], &["", "10", "860"]]);
        assert!(f.iter().all(|x| x.0 != "bal_prev_row"), "{f:?}");
    }

    #[test]
    fn debit_credit_from_the_other_side() {
        // Credit lowers the balance here (the reader took the bank's point of view).
        assert!(run(&[&["", "100", "-100"], &["300", "", "200"], &["", "50", "150"]]).is_empty());
    }

    /// Values as the pipeline types them: Dr/Cr by the column's role (`model::build` reads ASCII only).
    fn typed(mut t: Table, opening: &str) -> model::Document {
        for r in &mut t.rows {
            for c in &mut r.cells {
                let role = t.columns.iter().find(|x| x.key == c.col).map(|x| x.role).unwrap();
                c.value = numparse::parse_amount_in(&c.raw, numparse::CurrencyRules { decimals: 2 }, numparse::Sides::column(role, true))
                    .ok()
                    .map(|a| model::Value::Money { minor: a.money.minor_string(), scale: a.money.scale });
            }
        }
        let o = numparse::parse_amount_in(opening, numparse::CurrencyRules { decimals: 2 }, numparse::Sides::column(Role::Balance, false)).unwrap().money;
        let key = t.column(Role::Balance).unwrap().key.clone();
        t.opening_balance = Some(model::PrintedTotal { raw: opening.into(), minor: Some(o.minor_string()), scale: o.scale, col: Some(key), crop_ref: None });
        doc(vec![t])
    }

    fn dcb(rows: &[&[&str]], opening: &str) -> model::Document {
        typed(table("t0", Shape::Balance, &[("dr", Role::Debit), ("cr", Role::Credit), ("bal", Role::Balance)], rows), opening)
    }

    #[test]
    fn dr_cr_markers_use_the_side() {
        // Debit/credit amounts stay positive; balances carry the sign (Dr = overdrawn).
        let d = dcb(
            &[&["", "1,000.00 Cr", "1,000.00 Cr"], &["200.00 Dr", "", "800.00 Cr"], &["900.00 Dr", "", "100.00 Dr"], &["", "٣٠٠٫٠٠ دائن", "٢٠٠٫٠٠ دائن"]],
            "0.00",
        );
        assert!(Balance.run(&d).is_empty(), "{:?}", Balance.run(&d));
        assert_eq!(d.summary.state, model::State::Consistent);
        assert_eq!(d.summary.diff.as_deref(), Some("0.00"));
        // Opening balance with a marker.
        let d = dcb(&[&["200 Dr", "", "300 Dr"]], "100 Dr");
        assert!(Balance.run(&d).is_empty());
        assert_eq!(d.summary.state, model::State::Consistent);
    }

    #[test]
    fn dr_cr_suggestions_keep_the_marker() {
        // A misread debit: the repair is "200 Dr", not "200 Cr" or "-200".
        let f = Balance.run(&dcb(&[&["", "1,000 Cr", "1,000 Cr"], &["300 Dr", "", "800 Cr"], &["", "50 Cr", "850 Cr"]], "0"));
        let fix = f.iter().find(|f| f.reason == "bal_fix_amount").unwrap();
        assert_eq!((fix.cell.as_deref(), fix.suggestion.as_deref()), (Some("t0/r1/dr"), Some("200 Dr")));
        // A misread balance that is overdrawn: "800 Dr".
        let f = Balance.run(&dcb(&[&["1,000 Dr", "", "1,000 Dr"], &["", "200 Cr", "300 Dr"], &["50 Dr", "", "850 Dr"]], "0"));
        let fix = f.iter().find(|f| f.reason == "bal_fix_balance").unwrap();
        assert_eq!((fix.cell.as_deref(), fix.suggestion.as_deref()), (Some("t0/r1/bal"), Some("800 Dr")));
        assert_eq!(fix.args["suggestion_minor"], "-800");
    }

    #[test]
    fn a_signed_amount_column_with_markers_is_not_unclear() {
        // Without markers these rows would go both ways (one bal_direction flag); Dr/Cr settles it.
        let t = table(
            "t0",
            Shape::Balance,
            &[("amt", Role::Amount), ("bal", Role::Balance)],
            &[&["100 Cr", "1,100 Cr"], &["50 Dr", "1,050 Cr"], &["مدين ٢٠", "1,030 Cr"]],
        );
        let d = typed(t, "1,000 Cr");
        assert!(Balance.run(&d).is_empty(), "{:?}", Balance.run(&d));
        assert_eq!(d.summary.state, model::State::Consistent);
    }
}
