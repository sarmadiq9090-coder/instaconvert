//! Running balance (balance tables): previous balance + credit − debit = balance,
//! per row. A break is flagged at the balance cell; when the neighbours tell
//! which cell was misread, the repair is offered (never applied).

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
        key: "bal_no_opening", ar: "لا يوجد رصيد افتتاحي؛ الصف الأول لم يُتحقق منه", en: "No opening balance; the first row could not be checked"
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
            let rows = vals(t);
            let opening = t.opening_balance.as_ref().and_then(|p| Money::from_parts(p.minor.as_deref()?, p.scale).ok());
            if opening.is_none() && !rows.is_empty() {
                out.push(Flag::new("balance", "bal_no_opening").on_table(&t.id).warn());
            }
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
}
