//! Synthetic cases for each error class, Western and Arabic-Indic digits.

use super::*;
use model::build::{doc, table};
use model::{Decision, PrintedTotal, State, Value, apply_decision};

/// Values as the pipeline types them (`model::build` reads ASCII only).
fn typed(mut t: Table) -> Table {
    for r in &mut t.rows {
        for c in &mut r.cells {
            let role = t.columns.iter().find(|x| x.key == c.col).map(|x| x.role).unwrap();
            if role.is_money() {
                c.value = parse_amount_in(&c.raw, CurrencyRules { decimals: 6 }, Sides::column(role, true))
                    .ok()
                    .map(|a| Value::Money { minor: a.money.minor_string(), scale: a.money.scale });
            }
        }
    }
    t
}

fn printed(raw: &str, col: &str) -> PrintedTotal {
    let m = parse_amount_in(raw, CurrencyRules { decimals: 6 }, Sides::column(Role::Balance, true)).unwrap().money;
    PrintedTotal { raw: raw.into(), minor: Some(m.minor_string()), scale: m.scale, col: Some(col.into()), crop_ref: None }
}

fn amounts(cur: Option<&str>, vals: &[&str]) -> Table {
    let rows: Vec<[&str; 1]> = vals.iter().map(|v| [*v]).collect();
    let rr: Vec<&[&str]> = rows.iter().map(|r| &r[..]).collect();
    let mut t = table("t0", Shape::NoTotal, &[("amount", Role::Amount)], &rr);
    t.columns[0].cur = cur.map(String::from);
    typed(t)
}

fn with_details(rows: &[[&str; 2]]) -> Table {
    let rr: Vec<&[&str]> = rows.iter().map(|r| &r[..]).collect();
    typed(table("t0", Shape::NoTotal, &[("details", Role::Details), ("amount", Role::Amount)], &rr))
}

/// (reason, cell, suggestion) of every flag.
fn run(t: Table) -> Vec<(String, String, Option<String>)> {
    Separators.run(&doc(vec![t])).into_iter().map(|f| (f.reason, f.cell.unwrap_or_default(), f.suggestion)).collect()
}

fn one(reason: &str, row: &str, col: &str, sugg: &str) -> Vec<(String, String, Option<String>)> {
    vec![(reason.into(), format!("t0/{row}/{col}"), Some(sugg.into()))]
}

#[test]
fn group_mark_for_the_arabic_decimal() {
    // ٣٫١٠٧ read ٣٬١٠٧ among 3-decimal amounts (KWD, IQD fils).
    let t = amounts(None, &["١٢٫٥٠٠", "٧٫٢٥٠", "٣٬١٠٧", "٤٫٠٠٠"]);
    assert_eq!(run(t), one("sep_group_for_decimal", "r2", "amount", "٣٫١٠٧"));
    let t = amounts(Some("KWD"), &["12.500", "7.250", "3,107", "4.000"]);
    assert_eq!(run(t), one("sep_group_for_decimal", "r2", "amount", "3.107"));
    // A 2-decimal column: ",107" cannot be its decimals; the numbers check owns that.
    assert!(run(amounts(None, &["12.50", "7.25", "3,107", "4.00"])).iter().all(|f| f.0 != "sep_group_for_decimal"));
}

#[test]
fn decimal_mark_for_the_group() {
    let t = amounts(None, &["١٢٬٥٠٠", "٧٬٢٥٠", "٣٫١٠٧", "٤٠٬٠٠٠"]);
    assert_eq!(run(t), one("sep_decimal_for_group", "r2", "amount", "٣٬١٠٧"));
    let t = amounts(None, &["12,500", "7,250", "3.107", "40,000"]);
    assert_eq!(run(t), one("sep_decimal_for_group", "r2", "amount", "3,107"));
}

#[test]
fn dot_read_as_zero() {
    // ٨.٤٣ read ٨٠٤٣ among fees of a few dinars; deposits of another kind do not count.
    let rows = [["رسوم", "٧٫٩٠"], ["رسوم", "٨٫١٠"], ["إيداع", "٥٬٠٠٠٫٠٠"], ["رسوم", "٨٠٤٣"], ["رسوم", "٩٫٢٥"], ["إيداع", "٧٬٥٠٠٫٠٠"]];
    assert_eq!(run(with_details(&rows)), one("sep_dot_as_zero", "r3", "amount", "٨٫٤٣"));
    let rows = [["fee", "7.90"], ["fee", "8.10"], ["deposit", "5,000.00"], ["fee", "8043"], ["fee", "9.25"], ["deposit", "7,500.00"]];
    assert_eq!(run(with_details(&rows)), one("sep_dot_as_zero", "r3", "amount", "8.43"));
    // A whole deposit of 2043 among large amounts is not a fee with a lost point.
    let rows = [["deposit", "5,000.00"], ["deposit", "4,100.00"], ["deposit", "2043"], ["deposit", "3,900.00"]];
    assert!(run(with_details(&rows)).is_empty());
}

#[test]
fn lost_decimal_point() {
    let rows = [["رسوم", "٧٫٩٠"], ["رسوم", "٨٫١٠"], ["رسوم", "٨٤٣"], ["رسوم", "٩٫٢٥"], ["إيداع", "٥٬٠٠٠٫٠٠"]];
    let f = Separators.run(&doc(vec![with_details(&rows)]));
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!((f[0].reason.as_str(), f[0].suggestion.as_deref()), ("sep_missing_decimal", Some("٨٫٤٣")));
    assert_eq!(f[0].args["factor"], "100");
    let rows = [["fee", "7.90"], ["fee", "8.10"], ["fee", "843"], ["fee", "9.25"]];
    assert_eq!(run(with_details(&rows)), one("sep_missing_decimal", "r2", "amount", "8.43"));
}

#[test]
fn consistent_columns_are_silent() {
    assert!(run(amounts(None, &["١٢٫٥٠٠", "٧٫٢٥٠", "٣٫١٠٧", "٤٫٠٠٠"])).is_empty());
    assert!(run(amounts(None, &["1,250.00", "80.40", "3,107.00", "45.00"])).is_empty());
    assert!(run(amounts(Some("IQD"), &["589,000", "125,000", "74,500", "1,000"])).is_empty());
}

/// ISO 4217 gives IQD 3 minor digits, but Iraqi amounts are whole dinars: one "12.500" among
/// whole grouped thousands does not make the column a fils column (the numbers check owns the
/// '.'), and the grouped amounts are not decimals misread as group marks.
#[test]
fn iqd_is_whole_dinars_in_practice() {
    let t = amounts(Some("IQD"), &["3,107", "12.500", "589,000", "125,000"]);
    assert!(run(t).is_empty(), "{:?}", run(amounts(Some("IQD"), &["3,107", "12.500", "589,000", "125,000"])));
    // A currency that uses its fils still reads the lone '.' as a group mark misread.
    let t = amounts(Some("KWD"), &["12.500", "7.250", "3,107", "4.000"]);
    assert_eq!(run(t), one("sep_group_for_decimal", "r2", "amount", "3.107"));
    // IQD fils printed in full on most rows: the column's own evidence still counts, and the
    // numbers check agrees (no «'.' groups thousands» on 12.500, 7.250, 4.000).
    let t = amounts(Some("IQD"), &["12.500", "7.250", "3,107", "4.000"]);
    // (checks/numbers: `iqd_fils_in_use_by_the_column_are_not_thousands`.)
    assert_eq!(run(t), one("sep_group_for_decimal", "r2", "amount", "3.107"));
}

fn totals_table(vals: &[&str], total: &str) -> Table {
    let mut t = amounts(None, vals);
    t.shape = Shape::TotalsOnly;
    t.printed_total = Some(printed(total, "amount"));
    t
}

#[test]
fn total_off_by_a_shift_names_the_cell() {
    // ٣٫١٠٧ read ٣١٠٧ (point lost, ×1000): the total says which cell.
    let t = totals_table(&["١٢٫٥٠٠", "٧٫٢٥٠", "٣١٠٧", "٤٫٠٠٠"], "٢٦٫٨٥٧");
    let mut d = doc(vec![t]);
    assert_eq!(d.summary.state, State::Mismatch);
    let mut f = Separators.run(&d);
    let k: Vec<_> = f.iter().map(|f| (f.reason.as_str(), f.cell.as_deref(), f.suggestion.as_deref())).collect();
    assert!(k.contains(&("sep_total_cell", Some("t0/r2/amount"), Some("٣٫١٠٧"))), "{k:?}");
    // Nothing changes until the user accepts; then the table reconciles.
    let i = f.iter().position(|f| f.reason == "sep_total_cell").unwrap();
    f[i].id = "s0".into();
    d.flags = vec![f[i].clone()];
    apply_decision(&mut d, "s0", Decision::Accept).unwrap();
    assert_eq!(d.summary.diff.as_deref().map(|s| s.trim_start_matches('-').chars().all(|c| c == '0' || c == '.')), Some(true));
    // Western digits, '.' read as '0' (8.43 → 8043).
    let t = totals_table(&["100.00", "8043", "25.50"], "133.93");
    let f = run(t);
    assert!(f.contains(&("sep_total_cell".into(), "t0/r1/amount".into(), Some("8.43".into()))), "{f:?}");
}

#[test]
fn total_ambiguity_gives_candidates() {
    // Two cells could each explain a gap of 90: both are named, neither is chosen.
    let f = run(totals_table(&["100", "100", "5"], "115"));
    let c: Vec<_> = f.iter().filter(|f| f.0 == "sep_total_candidate").map(|f| f.1.as_str()).collect();
    assert_eq!(c, vec!["t0/r0/amount", "t0/r1/amount"]);
}

fn balance_table(rows: &[&[&str]], opening: &str) -> Table {
    let mut t = typed(table("t0", Shape::Balance, &[("dr", Role::Debit), ("cr", Role::Credit), ("bal", Role::Balance)], rows));
    t.opening_balance = Some(printed(opening, "bal"));
    t
}

#[test]
fn running_balance_names_the_shifted_cell() {
    // A debit of ٨٫٤٣ read ٨٠٤٣; the balances are right.
    let t = balance_table(&[&["", "١٬٠٠٠٫٠٠", "١٬٠٠٠٫٠٠"], &["٨٠٤٣", "", "٩٩١٫٥٧"], &["", "٥٠٫٠٠", "١٬٠٤١٫٥٧"]], "0");
    let f = run(t);
    assert!(f.contains(&("sep_balance_cell".into(), "t0/r1/dr".into(), Some("٨٫٤٣".into()))), "{f:?}");
    // A balance of 3,107.50 read 310,750 (point moved): the next row confirms it.
    let t = balance_table(&[&["", "3,000.00", "3,000.00"], &["", "107.50", "310750"], &["7.50", "", "3,100.00"]], "0");
    let f = run(t);
    assert_eq!(f, one("sep_balance_cell", "r1", "bal", "3107.50"));
}

#[test]
fn reasons_have_both_languages() {
    for r in REASONS {
        assert!(!r.ar.is_empty() && !r.en.is_empty(), "{}", r.key);
    }
}

/// The dot of «د.ع» or "Dr." is a word's, not a separator: the column is not skipped as
/// European, and reads as the same column without the words.
#[test]
fn currency_and_side_words_do_not_make_a_column_european() {
    for vals in [
        ["3,107", "12.500", "589,000", "125,000"],
        ["12.500", "7.250", "3,107", "4.000"],
        ["589,000", "125,000", "74,500", "1,000"],
        ["12,500", "7,250", "3.107", "40,000"],
    ] {
        let plain = run(amounts(Some("IQD"), &vals));
        for (pre, post) in [("", " د.ع"), ("د.ع ", ""), ("", " Dr.")] {
            let worded: Vec<String> = vals.iter().map(|v| format!("{pre}{v}{post}")).collect();
            let worded: Vec<&str> = worded.iter().map(String::as_str).collect();
            let got: Vec<_> = run(amounts(Some("IQD"), &worded)).into_iter().map(|(r, c, _)| (r, c)).collect();
            let want: Vec<_> = plain.iter().map(|(r, c, _)| (r.clone(), c.clone())).collect();
            assert_eq!(got, want, "{worded:?}");
        }
    }
}
