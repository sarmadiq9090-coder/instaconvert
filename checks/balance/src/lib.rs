//! Running balance (balance tables): previous balance + credit − debit = balance,
//! per row. A break is flagged at the balance cell; when the neighbours tell
//! which cell was misread, the repair is offered (never applied).
//!
//! Direction: a single «المبلغ» column (or a debit/credit pair read from the other
//! side's point of view) may add to or subtract from the balance. The rows decide
//! (prev ± amount = balance), else the header (صرف/مدين/سحب/debit/withdrawal = out,
//! قبض/دائن/إيداع/credit/deposit = in). Rows that agree both ways (a cash book with a
//! per-row in/out mark) give ONE table flag, never a flag on every row.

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
        key: "bal_amount_blank",
        ar: "تغيّر الرصيد من {prev} إلى {got}، ولم يُقرأ مبلغ في هذا الصف؛ قارنه بالأصل",
        en: "The balance moved from {prev} to {got}, but no amount was read on this row; compare it with the original",
    },
    Reason {
        key: "bal_amount_column_blank",
        ar: "تغيّر الرصيد في {rows} صفًا، ولم يُقرأ شيء في عمود «{column}»؛ قارن العمود بالأصل",
        en: "The balance moved on {rows} rows, but nothing was read in column “{column}”; compare the column with the original",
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
    /// A blank amount with no ink, in a table with one amount column (debit and credit count as
    /// zero in `delta`, so a lost one breaks the chain): only the balance can say it was lost.
    /// A blank a reader was given is the number check's.
    blank_amount: Option<(String, Option<model::CropRef>)>,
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
            let no_reader = |c: &&Cell| c.reads.iter().all(|x| x.reader.starts_with("online-"));
            let blank_amount =
                get(&ka).filter(|c| kd.is_none() && kc.is_none() && empty(Some(*c))).filter(no_reader).map(|c| (c.col.clone(), c.crop_ref.clone()));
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
                blank_amount,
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
            out.extend(blank_amounts(t, &rows, opening));
            for i in 0..rows.len() {
                let prev = if i == 0 { opening } else { rows[i - 1].bal };
                let (Some(prev), Some(delta), Some(got)) = (prev, rows[i].delta, rows[i].bal) else { continue };
                let Some(expected) = add(prev, delta) else { continue };
                if expected.same_value(got) {
                    continue;
                }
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
                        Flag::new("balance", "bal_fix_balance").at(&r).crop(crop.as_ref()).arg("alt", numparse::show_like(printed, expected)),
                        numparse::format_like(printed, expected),
                        expected,
                    ));
                } else if next.is_none() || next_agrees_with(got) {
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
                        out.push(suggest(
                            Flag::new("balance", "bal_fix_amount").at(&cr).crop(crop.as_ref()).arg("alt", numparse::show_like(printed, alt)),
                            numparse::format_like(printed, alt),
                            alt,
                        ));
                    }
                }
            }
        }
        out
    }
}

/// Rows whose balance moved with no amount read. A blank amount where the balance stayed is a line
/// with no money, and stays silent. A whole column of them is one flag.
fn blank_amounts(t: &Table, rows: &[RowVals], opening: Option<Money>) -> Vec<Flag> {
    let mut moved: Vec<Flag> = Vec::new();
    for i in 0..rows.len() {
        let prev = if i == 0 { opening } else { rows[i - 1].bal };
        let (Some((col, crop)), Some(prev), Some(got)) = (&rows[i].blank_amount, prev, rows[i].bal) else { continue };
        if !prev.same_value(got) {
            moved.push(
                Flag::new("balance", "bal_amount_blank")
                    .at(&CellRef::new(&t.id, &rows[i].id, col))
                    .crop(crop.as_ref())
                    .arg("prev", prev)
                    .arg("got", got)
                    .impact(got.checked_sub(prev).map(|d| d.minor_string()).unwrap_or_default()),
            );
        }
    }
    let Some(col) = t.column(Role::Amount) else { return moved };
    let no_text = t.rows.iter().filter(|r| r.kind == RowKind::Data).filter_map(|r| r.cell(&col.key)).all(|c| c.raw.trim().is_empty() && c.fix.is_none());
    if moved.len() >= 2 && no_text {
        let column = model::walk::header(col, model::Lang::Ar);
        return vec![Flag::new("balance", "bal_amount_column_blank").on_table(&t.id).arg("col", &col.key).arg("column", column).arg("rows", moved.len())];
    }
    moved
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

    fn flags(rows: &[&[&str]], opening: Option<&str>) -> Vec<(String, Option<String>)> {
        let mut t = table("t0", Shape::Balance, &[("amt", Role::Amount), ("bal", Role::Balance)], rows);
        t.opening_balance = opening.map(|o| total(o, "bal"));
        Balance.run(&doc(vec![t])).into_iter().filter(|f| f.reason != "bal_no_opening").map(|f| (f.reason, f.cell)).collect()
    }

    #[test]
    fn a_blank_amount_is_flagged_only_where_the_balance_moved() {
        let moved = vec![("bal_amount_blank".to_string(), Some("t0/r1/amt".to_string()))];
        assert_eq!(flags(&[&["100", "1100"], &["", "1300"], &["50", "1350"]], Some("1000")), moved);
        assert_eq!(flags(&[&["100", "1100"], &["", "1100"], &["50", "1150"]], Some("1000")), vec![], "a line with no money: nothing moved");
        // The first row has its own opening balance to compare with, or none to say anything.
        assert_eq!(flags(&[&["", "1100"], &["50", "1150"]], Some("1000")), vec![("bal_amount_blank".to_string(), Some("t0/r0/amt".to_string()))]);
        assert_eq!(flags(&[&["", "1100"], &["50", "1150"]], None), vec![], "no opening: bal_no_opening says so");
        // The balance before it was not read: the number check flags that one.
        assert_eq!(flags(&[&["100", ""], &["", "1300"], &["50", "1350"]], Some("1000")), vec![]);
    }

    #[test]
    fn a_blank_amount_with_a_read_or_a_decision_is_not_a_second_flag() {
        let mut t = table("t0", Shape::Balance, &[("amt", Role::Amount), ("bal", Role::Balance)], &[&["100", "1100"], &["", "1300"], &["50", "1350"]]);
        t.opening_balance = Some(total("1000", "bal"));
        let read = |reader: &str| model::Read { reader: reader.into(), raw: String::new(), p_min: 0.0, alts: vec![] };
        let run = |t: &Table| Balance.run(&doc(vec![t.clone()])).into_iter().map(|f| f.reason).collect::<Vec<_>>();
        t.rows[1].cells[0].reads = vec![read("online-azure")];
        assert_eq!(run(&t), vec!["bal_amount_blank"], "an online reader is no evidence for the number check");
        t.rows[1].cells[0].reads = vec![read("ppocr-a"), read("ppocr-b")];
        assert_eq!(run(&t), Vec::<String>::new(), "the number check flags a cell a reader found nothing in");
        t.rows[1].cells[0].reads = vec![];
        let value = model::Value::Money { minor: "200".into(), scale: 0 };
        t.rows[1].cells[0].fix = Some(model::Fix { original: String::new(), value, raw: "200".into(), reason: "typed".into(), by: model::FixBy::User });
        assert_eq!(run(&t), Vec::<String>::new(), "decided, and the chain now holds");
    }

    #[test]
    fn a_whole_amount_column_lost_is_one_flag() {
        let rows: &[&[&str]] = &[&["", "1100"], &["", "1300"], &["", "1350"]];
        assert_eq!(flags(rows, Some("1000")), vec![("bal_amount_column_blank".to_string(), Some("t0".to_string()))]);
        // Nothing moved anywhere: nothing was lost.
        assert_eq!(flags(&[&["", "1000"], &["", "1000"]], Some("1000")), vec![]);
    }

    #[test]
    fn a_debit_and_credit_chain_still_answers_with_its_own_flag() {
        let f = run(&[&["", "1000", "1000"], &["", "", "800"], &["", "50", "850"]]);
        assert_eq!(f[0].0, "bal_row", "both sides blank count as zero, so the chain breaks");
        assert!(f.iter().all(|x| x.0 != "bal_amount_blank"));
    }

    #[test]
    fn the_new_reasons_read_in_both_languages() {
        let mut t = table("t0", Shape::Balance, &[("amt", Role::Amount), ("bal", Role::Balance)], &[&["", "1100"], &["", "1300"]]);
        t.opening_balance = Some(total("1000", "bal"));
        let f = Balance.run(&doc(vec![t]));
        assert_eq!(f[0].reason, "bal_amount_column_blank");
        for lang in [model::Lang::Ar, model::Lang::En] {
            assert!(!model::reason_text(&f[0].reason, &f[0].args, lang).contains('{'), "{:?}", f[0].args);
        }
    }

    #[test]
    fn debit_credit_from_the_other_side() {
        // Credit lowers the balance here (the reader took the bank's point of view).
        assert!(run(&[&["", "100", "-100"], &["300", "", "200"], &["", "50", "150"]]).is_empty());
    }
}
