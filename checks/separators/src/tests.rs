//! Synthetic cases for each error class, Western and Arabic-Indic digits.

// Linked for its registration: a hard pair both readers agree on must still be flagged.
extern crate check_agreement;

use super::*;
use hard_pair::SepHardPair;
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

/// (reason, cell, suggestion) of every flag of `separators` and `sep_hard_pair`.
fn run_both(t: Table) -> Vec<(String, String, Option<String>)> {
    let d = doc(vec![t]);
    Separators.run(&d).into_iter().chain(SepHardPair.run(&d)).map(|f| (f.reason, f.cell.unwrap_or_default(), f.suggestion)).collect()
}

fn one(reason: &str, row: &str, col: &str, sugg: &str) -> Vec<(String, String, Option<String>)> {
    vec![(reason.into(), format!("t0/{row}/{col}"), Some(sugg.into()))]
}

#[test]
fn group_mark_for_the_arabic_decimal() {
    // ٣٫١٠٧ read ٣٬١٠٧ among 3-decimal amounts (KWD, IQD fils).
    // Its evidence is other hard pairs only, which the same font can swap: the flag asks.
    let t = amounts(None, &["١٢٫٥٠٠", "٧٫٢٥٠", "٣٬١٠٧", "٤٫٠٠٠"]);
    assert_eq!(run(t), one("sep_group_for_decimal_ask", "r2", "amount", "٣٫١٠٧"));
    let t = amounts(Some("KWD"), &["12.500", "7.250", "3,107", "4.000"]);
    assert_eq!(run(t), one("sep_group_for_decimal", "r2", "amount", "3.107"));
    // A 2-decimal column: ",107" cannot be its decimals; the numbers check owns that.
    assert!(run(amounts(None, &["12.50", "7.25", "3,107", "4.00"])).iter().all(|f| f.0 != "sep_group_for_decimal"));
}

#[test]
fn decimal_mark_for_the_group() {
    let t = amounts(None, &["١٢٬٥٠٠", "٧٬٢٥٠", "٣٫١٠٧", "٤٠٬٠٠٠"]);
    assert_eq!(run(t), one("sep_decimal_for_group_ask", "r2", "amount", "٣٬١٠٧"));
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

// ---- sep_hard_pair (D-063) ----

/// (cell, suggestion, evidence) of every `sep_hard_pair` flag; each is an open warning.
fn hard_pairs(t: Table) -> Vec<(String, String, String)> {
    let flags = SepHardPair.run(&doc(vec![t]));
    flags
        .iter()
        .inspect(|f| assert!(f.reason == "sep_hard_pair" && f.check == "sep_hard_pair", "{f:?}"))
        .inspect(|f| assert!(f.severity == model::Severity::Warn && f.is_open(), "{f:?}"))
        .map(|f| (f.cell.clone().unwrap_or_default(), f.suggestion.clone().unwrap_or_default(), f.args["evidence"].clone()))
        .collect()
}

fn hp(row: &str, col: &str, sugg: &str) -> (String, String, String) {
    (format!("t0/{row}/{col}"), sugg.into(), "none".into())
}

fn rd(reader: &str, raw: &str, p: f32, alts: &[&str]) -> model::Read {
    model::Read { reader: reader.into(), raw: raw.into(), p_min: p, alts: alts.iter().map(|s| (*s).into()).collect() }
}

#[test]
fn hard_pair_fires_when_nothing_settles_the_mark() {
    // KWD: 1,234 dinars and 1.234 dinars are both money; nothing else in the column.
    let t = amounts(Some("KWD"), &["١٬٢٣٤", "", "٥٠٠"]);
    assert_eq!(hard_pairs(t.clone()), vec![hp("r0", "amount", "١٫٢٣٤")]);
    let t2 = amounts(Some("KWD"), &["١٫٢٣٤"]);
    assert_eq!(hard_pairs(t2), vec![hp("r0", "amount", "١٬٢٣٤")]);
    // A suggestion only: the value as read stays until the user accepts.
    let f = SepHardPair.run(&doc(vec![t.clone()]));
    let s = &f[0];
    assert_eq!((s.args["suggestion_minor"].as_str(), s.args["suggestion_scale"].as_str()), ("1234", "3"));
    assert_eq!(t.rows[0].cells[0].value, Some(Value::Money { minor: "1234".into(), scale: 0 }));
    // Once the user has decided, the cell is theirs.
    let mut d = doc(vec![t]);
    let mut s = s.clone();
    s.id = "s0".into();
    d.flags = vec![s];
    apply_decision(&mut d, "s0", Decision::Accept).unwrap();
    assert!(SepHardPair.run(&d).is_empty());
}

#[test]
fn hard_pair_quiet_when_the_column_settles_it() {
    // A fils column (3 decimals, from amounts that read one way only): «٫» is the decimal mark.
    let t = amounts(Some("KWD"), &["١٢٬٥٠٠٫٢٥٠", "٢٣٤٥٫٧٥٠", "١٫٢٣٤", "٧٬٨٠٠٫٠٠٠"]);
    assert!(run_both(t).is_empty());
    // Whole dinars, short amounts written without a mark (a swap cannot make one, and with at
    // most 3 digits a dropped decimal mark cannot either): «٬» groups thousands.
    let t = amounts(Some("IQD"), &["٥٠٠", "٧٥٠", "١٢٬٥٠٠", "٢٠٠"]);
    assert!(hard_pairs(t).is_empty());
    // Long unseparated integers are no evidence (B3): «١٢٥٠٠٠٠» may be «١٢٥٠٫٠٠٠» with its mark lost.
    let t = amounts(Some("IQD"), &["١٢٥٠٠٠٠", "٣٥٠٠٠٠٠", "١٢٬٥٠٠", "٢٠٠"]);
    assert_eq!(hard_pairs(t).len(), 1);
    // Grouped millions are hard pairs too («١٬٢٥٠٬٠٠٠» read for «١٬٢٥٠٫٠٠٠»): with no total or
    // balance, every cell of such a column asks (the price of no silent swap).
    let t = amounts(Some("IQD"), &["١٬٢٥٠٬٠٠٠", "٣٬٥٠٠٬٠٠٠", "١٢٬٥٠٠", "٢٠٠"]);
    assert_eq!(hard_pairs(t).len(), 3);
    // Two decimals: three cannot be its fraction.
    let t = amounts(None, &["١٬٢٣٤٫٥٠", "٧٫٢٥", "٢٬٥٠٠", "٤٠٫٠٠"]);
    assert!(hard_pairs(t).is_empty());
    // The column settles it the other way: `column_forms` names the cell, and only once.
    let t = amounts(Some("KWD"), &["١٢٬٥٠٠٫٢٥٠", "٢٣٤٥٫٧٥٠", "١٬٢٣٤", "٧٬٨٠٠٫٠٠٠"]);
    assert_eq!(run_both(t), one("sep_group_for_decimal", "r2", "amount", "١٫٢٣٤"));
    // Hard pairs are no evidence for each other (the swap is the font's, so they are wrong
    // together): a column of them alone settles nothing, agreeing or not.
    assert_eq!(hard_pairs(amounts(Some("IQD"), &["١٢٬٥٠٠", "٧٬٢٥٠", "٣٬١٠٧"])).len(), 3);
    assert_eq!(hard_pairs(amounts(Some("IQD"), &["١٢٬٥٠٠", "٧٬٢٥٠", "٣٫١٠٧"])).len(), 3);
    assert_eq!(hard_pairs(amounts(Some("IQD"), &["١٢٬٥٠٠", "٣٫١٠٧"])).len(), 2);
    // Sub-dinar fils («٠٫٥٠٠») read one way only, so they are independent evidence.
    assert!(hard_pairs(amounts(Some("KWD"), &["٠٫٢٥٠", "٠٫٧٥٠"])).is_empty());
    assert!(hard_pairs(amounts(Some("KWD"), &["٠٫٢٥٠", "١٫٢٣٤", "٠٫٧٥٠"])).is_empty());
}

#[test]
fn hard_pair_quiet_when_the_total_or_balance_settles_it() {
    let t = totals_table(&["١٬٢٣٤", "٥٠٠٫٥٠"], "١٬٧٣٤٫٥٠");
    assert!(hard_pairs(t).is_empty());
    // A printed total that is a hard pair itself is no anchor: the same swap can hit it.
    assert_eq!(hard_pairs(totals_table(&["١٬٢٣٤", "٥٠٠"], "١٬٧٣٤")).len(), 1);
    // The total adds up only the other way: the totals part names the cell, once.
    let t = totals_table(&["١٫٢٣٤", "٥٠٠٫٥٠"], "١٬٧٣٤٫٥٠");
    let f = run_both(t);
    assert_eq!(f.iter().filter(|f| f.1 == "t0/r0/amount").count(), 1, "{f:?}");
    assert!(f.iter().all(|f| f.0 != "sep_hard_pair"), "{f:?}");
    // A total that does not add up either way settles nothing.
    assert_eq!(hard_pairs(totals_table(&["١٬٢٣٤", "٥٠٠٫٥٠"], "٩٬٩٩٩٫٠٠")), vec![hp("r0", "amount", "١٫٢٣٤")]);

    // A debit of ١٬٢٣٤ that the running balance steps through.
    let rows: &[&[&str]] = &[&["١٬٢٣٤", "", "٨٬٧٦٦٫٠٠"], &["", "٥٠٠٫٠٠", "٩٬٢٦٦٫٠٠"]];
    assert!(hard_pairs(balance_table(rows, "١٠٬٠٠٠٫٠٠")).is_empty());
    // The same balance with a debit read ١٫٢٣٤: the balance part names it, once.
    let rows: &[&[&str]] = &[&["١٫٢٣٤", "", "٨٬٧٦٦٫٠٠"], &["", "٥٠٠٫٠٠", "٩٬٢٦٦٫٠٠"]];
    let f = run_both(balance_table(rows, "١٠٬٠٠٠٫٠٠"));
    assert!(f.iter().any(|f| f.1 == "t0/r0/dr" && f.0.starts_with("sep_balance")), "{f:?}");
    assert!(f.iter().all(|f| f.0 != "sep_hard_pair"), "{f:?}");
    // A balance that is broken there for another reason settles nothing.
    let rows: &[&[&str]] = &[&["١٬٢٣٤", "", "٨٬٠٠٠٫٠٠"], &["", "٥٠٠٫٠٠", "٨٬٥٠٠٫٠٠"]];
    assert!(hard_pairs(balance_table(rows, "١٠٬٠٠٠٫٠٠")).contains(&hp("r0", "dr", "١٫٢٣٤")));
    // Balances that are hard pairs themselves are no anchor: fils swapped alike everywhere
    // (truth ١٠٫٠٠٠ − ١٫٢٣٤ = ٨٫٧٦٦) still step through.
    let f = hard_pairs(balance_table(&[&["١٬٢٣٤", "", "٨٬٧٦٦"]], "١٠٬٠٠٠"));
    assert!(f.contains(&hp("r0", "dr", "١٫٢٣٤")) && f.contains(&hp("r0", "bal", "٨٫٧٦٦")), "{f:?}");
}

#[test]
fn hard_pair_is_a_last_mark_before_three_arabic_indic_digits() {
    // 4 digits before «٫», a lone «٠» before it, 2 decimals, no mark: each reads one way only.
    for v in ["١٢٣٤٫٥٦٧", "٠٫٥٠٠", "١٫٢٣", "١٬٢٣٤٫٥٠", "١٢٣٤"] {
        assert!(hard_pairs(amounts(Some("KWD"), &[v])).is_empty(), "{v}");
    }
    // The last mark of a longer amount, and «٠٬٥٠٠» (malformed as read), read two ways.
    for (v, other) in [("١٬٢٣٤٫٥٠٠", "١٬٢٣٤٬٥٠٠"), ("١٬٢٥٠٬٠٠٠", "١٬٢٥٠٫٠٠٠"), ("٠٬٥٠٠", "٠٫٥٠٠")] {
        assert_eq!(hard_pairs(amounts(Some("KWD"), &[v])), vec![hp("r0", "amount", other)], "{v}");
    }
    // Western digits: the numbers check's question ("1,234" by the column's convention).
    for v in ["1,234", "1.234"] {
        assert!(hard_pairs(amounts(Some("KWD"), &[v])).is_empty(), "{v}");
    }
    // Read from a text layer: two code points cannot be swapped.
    let mut t = amounts(Some("KWD"), &["١٬٢٣٤"]);
    t.rows[0].cells[0].reads = vec![rd("text-layer", "١٬٢٣٤", 1.0, &[])];
    assert!(hard_pairs(t).is_empty());
}

/// Both readers see «٬» for a printed «٫», alike and sure: `agreement` is silent, so this flag
/// is what stands between the swap and the output.
#[test]
fn hard_pair_both_readers_swapped_alike_is_flagged() {
    let mut t = amounts(Some("KWD"), &["١٬٢٣٤", "٥٠٠"]);
    for r in &mut t.rows {
        let raw = r.cells[0].raw.clone();
        r.cells[0].reads = vec![rd("indic-crnn@v1", &raw, 0.999, &[]), rd("indic-knn@v1", &raw, 0.99, &[])];
    }
    let d = doc(vec![t.clone()]);
    let all: Vec<Flag> = model::CHECKS.iter().flat_map(|c| c.run(&d)).filter(|f| f.cell.as_deref() == Some("t0/r0/amount")).collect();
    assert!(model::CHECKS.iter().any(|c| c.id() == "agreement"), "the agreement check is linked");
    assert!(all.iter().all(|f| f.check != "agreement"), "{all:?}");
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!((all[0].reason.as_str(), all[0].suggestion.as_deref(), all[0].args["evidence"].as_str()), ("sep_hard_pair", Some("١٫٢٣٤"), "none"));
    assert!(all[0].is_open());

    // IndicA's own CTC alternatives, or its low confidence, are recorded as evidence.
    t.rows[0].cells[0].reads[0] = rd("indic-crnn@v1", "١٬٢٣٤", 0.999, &["١٬٢٣٨", "١٫٢٣٤"]);
    assert_eq!(hard_pairs(t.clone())[0].2, "ctc_alt");
    t.rows[0].cells[0].reads[0] = rd("indic-crnn@v1", "١٬٢٣٤", hard_pair::SEP_CONF_MIN - 0.2, &[]);
    assert_eq!(hard_pairs(t.clone())[0].2, "low_conf");
    t.rows[0].cells[0].reads[1] = rd("indic-knn@v1", "١٬٢٣٤", 0.99, &["١٫٢٣٤"]);
    assert_eq!(hard_pairs(t)[0].2, "other_reader");
}

/// Regression: «١٬٢٣٤» and «١٫٢٣٤» in an IQD, USD and KWD column.
#[test]
fn hard_pair_indic_regression_by_currency() {
    let cases = [
        // IQD: whole dinars in practice, but fils exist: the currency alone settles nothing.
        ("IQD", "١٬٢٣٤", Some("١٫٢٣٤")),
        ("IQD", "١٫٢٣٤", Some("١٬٢٣٤")),
        // USD: 3 decimals are not its money, so «٬» it is; a «٫» read is the question.
        ("USD", "١٬٢٣٤", None),
        ("USD", "١٫٢٣٤", Some("١٬٢٣٤")),
        // KWD: fils in use, both are money.
        ("KWD", "١٬٢٣٤", Some("١٫٢٣٤")),
        ("KWD", "١٫٢٣٤", Some("١٬٢٣٤")),
    ];
    for (cur, raw, want) in cases {
        let got = hard_pairs(amounts(Some(cur), &[raw]));
        assert_eq!(got, want.map(|s| hp("r0", "amount", s)).into_iter().collect::<Vec<_>>(), "{cur} {raw}");
    }
    // With each column's own evidence: settled (quiet), or named once, by `column_forms` or here.
    let iqd = ["٥٠٠", "٧٥٠", "٢٥٠"];
    let usd = ["١٢٬٥٠٠٫٥٠", "٧٫٢٥", "٤٠٫٠٠"];
    let kwd = ["١٢٬٥٠٠٫٢٥٠", "٢٣٤٥٫٧٥٠", "٧٬٨٠٠٫٠٠٠"];
    for (cur, col) in [("IQD", iqd), ("USD", usd), ("KWD", kwd)] {
        for raw in ["١٬٢٣٤", "١٫٢٣٤"] {
            let vals = [col[0], col[1], raw, col[2]];
            let f = run_both(amounts(Some(cur), &vals));
            let on: Vec<_> = f.iter().filter(|f| f.1 == "t0/r2/amount").collect();
            let fits = matches!((cur, raw), ("KWD", "١٫٢٣٤") | ("IQD" | "USD", "١٬٢٣٤"));
            assert_eq!(on.len(), usize::from(!fits), "{cur} {raw}: {f:?}");
        }
    }
}

/// The INDIC_APP_V5 harness: one cell in a one-cell document, with only the column's currency,
/// the cell's `raw` and its `reads` (no parsed value). Nothing else settles the mark there.
#[test]
fn hard_pair_fires_in_a_one_cell_document() {
    assert!(model::CHECKS.iter().any(|c| c.id() == hard_pair::ID), "registered as its own check");
    for (cur, raw, want) in [
        (Some("KWD"), "١٬٢٣٤", Some("١٫٢٣٤")),
        (Some("KWD"), "١٫٢٣٤", Some("١٬٢٣٤")),
        (Some("IQD"), "١٬٢٣٤", Some("١٫٢٣٤")),
        (Some("IQD"), "١٫٢٣٤", Some("١٬٢٣٤")),
        (None, "١٬٢٣٤", Some("١٫٢٣٤")),
        (None, "١٫٢٣٤", Some("١٬٢٣٤")),
        (Some("USD"), "١٫٢٣٤", Some("١٬٢٣٤")),
        // The currency's own rule: 3 decimals are not US dollars.
        (Some("USD"), "١٬٢٣٤", None),
    ] {
        let mut t = table("t0", Shape::NoTotal, &[("amount", Role::Amount)], &[&[raw]]);
        t.columns[0].cur = cur.map(String::from);
        let c = &mut t.rows[0].cells[0];
        c.value = None;
        c.reads = vec![rd("indic-crnn@v1", raw, 0.999, &[]), rd("indic-knn@v1", raw, 0.99, &[])];
        let d = doc(vec![t.clone()]);
        let f = SepHardPair.run(&d);
        assert_eq!(f.iter().map(|f| f.suggestion.as_deref()).collect::<Vec<_>>(), want.map(Some).into_iter().collect::<Vec<_>>(), "{cur:?} {raw}");
        assert!(f.iter().all(|f| f.cell.as_deref() == Some("t0/r0/amount") && f.severity == model::Severity::Warn));
        // Raw and value as they were.
        assert_eq!((d.tables[0].rows[0].cells[0].raw.as_str(), &d.tables[0].rows[0].cells[0].value), (raw, &None));
    }
}

/// Both readers agree on every cell at p = 0.999, as a font-driven swap reads.
fn agreed(mut t: Table) -> Table {
    for r in &mut t.rows {
        for c in &mut r.cells {
            let raw = c.raw.clone();
            c.reads = vec![rd("indic-crnn@v1", &raw, 0.999, &[]), rd("indic-knn@v1", &raw, 0.999, &[])];
        }
    }
    t
}

/// Every wrong cell (row, printed truth) has an open flag from the linked checks, and where a
/// flag there suggests a value, one of them suggests the truth.
fn every_wrong_cell_flagged(t: Table, col: &str, wrong: &[(&str, &str)]) {
    let d = doc(vec![agreed(t)]);
    let all: Vec<Flag> = model::CHECKS.iter().flat_map(|c| c.run(&d)).collect();
    for (row, truth) in wrong {
        let cell = format!("t0/{row}/{col}");
        let on: Vec<&Flag> = all.iter().filter(|f| f.cell.as_deref() == Some(cell.as_str()) && f.is_open()).collect();
        assert!(!on.is_empty(), "{cell} (truth {truth}) is silent: {all:?}");
        let s: Vec<&str> = on.iter().filter_map(|f| f.suggestion.as_deref()).collect();
        assert!(s.is_empty() || s.contains(truth), "{cell}: suggestions {s:?}, truth {truth}");
    }
}

/// The council's cases (B1): a swap shared by most of a column, or by the total, is not
/// settled by the swapped cells themselves.
#[test]
fn hard_pair_swapped_alike_across_the_column_is_flagged() {
    // Round 2 (B2): the last mark of amounts with two separators swaps alike.
    // H: KWD fils «١٢٫٥٠٠, ٧٫٢٥٠, ١٬٢٣٤٫٥٠٠», every «٫» read «٬».
    let t = amounts(Some("KWD"), &["١٢٬٥٠٠", "٧٬٢٥٠", "١٬٢٣٤٬٥٠٠"]);
    every_wrong_cell_flagged(t, "amount", &[("r0", "١٢٫٥٠٠"), ("r1", "٧٫٢٥٠"), ("r2", "١٬٢٣٤٫٥٠٠")]);
    // H2: the same with five rows.
    let t = amounts(Some("KWD"), &["١٢٬٥٠٠", "٧٬٢٥٠", "١٬٢٣٤٬٥٠٠", "٣٬١٠٧", "٢٬٠٠٠٬٢٥٠"]);
    let truth = [("r0", "١٢٫٥٠٠"), ("r1", "٧٫٢٥٠"), ("r2", "١٬٢٣٤٫٥٠٠"), ("r3", "٣٫١٠٧"), ("r4", "٢٬٠٠٠٫٢٥٠")];
    every_wrong_cell_flagged(t, "amount", &truth);
    // J: whole IQD «١٢٬٥٠٠, ٧٬٢٥٠, ١٬٢٥٠٬٠٠٠», the pairs read «٫» and the last mark of the
    // two-separator amount swapped.
    let t = amounts(Some("IQD"), &["١٢٫٥٠٠", "٧٫٢٥٠", "١٬٢٥٠٫٠٠٠"]);
    every_wrong_cell_flagged(t, "amount", &[("r0", "١٢٬٥٠٠"), ("r1", "٧٬٢٥٠"), ("r2", "١٬٢٥٠٬٠٠٠")]);
    // I: right pairs, one wrong two-separator amount.
    let t = amounts(Some("IQD"), &["١٢٬٥٠٠", "٧٬٢٥٠", "١٬٢٥٠٫٠٠٠"]);
    every_wrong_cell_flagged(t, "amount", &[("r2", "١٬٢٥٠٬٠٠٠")]);

    // A: fils «١٢٫٥٠٠, ٧٫٢٥٠, ٣٫١٠٧», all read «٬».
    let t = amounts(None, &["١٢٬٥٠٠", "٧٬٢٥٠", "٣٬١٠٧"]);
    every_wrong_cell_flagged(t, "amount", &[("r0", "١٢٫٥٠٠"), ("r1", "٧٫٢٥٠"), ("r2", "٣٫١٠٧")]);
    // B: whole «١٢٬٥٠٠, ٧٬٢٥٠, ٣٬١٠٧, ٤٠٬٠٠٠», all read «٫».
    let t = amounts(None, &["١٢٫٥٠٠", "٧٫٢٥٠", "٣٫١٠٧", "٤٠٫٠٠٠"]);
    every_wrong_cell_flagged(t, "amount", &[("r0", "١٢٬٥٠٠"), ("r1", "٧٬٢٥٠"), ("r2", "٣٬١٠٧"), ("r3", "٤٠٬٠٠٠")]);
    // C: a fils column, 3 of 5 swapped.
    let t = amounts(None, &["١٢٬٥٠٠", "٧٬٢٥٠", "٣٬١٠٧", "٤٫٠٠٠", "٩٫٧٥٠"]);
    every_wrong_cell_flagged(t, "amount", &[("r0", "١٢٫٥٠٠"), ("r1", "٧٫٢٥٠"), ("r2", "٣٫١٠٧")]);
    // The same in a KWD column: `column_forms` names the three, with the truth.
    let t = amounts(Some("KWD"), &["١٢٬٥٠٠", "٧٬٢٥٠", "٣٬١٠٧", "٤٫٠٠٠", "٩٫٧٥٠"]);
    every_wrong_cell_flagged(t, "amount", &[("r0", "١٢٫٥٠٠"), ("r1", "٧٫٢٥٠"), ("r2", "٣٫١٠٧")]);
    // D: a whole column, 3 of 5 swapped to «٫».
    let t = amounts(None, &["١٢٫٥٠٠", "٧٫٢٥٠", "٣٫١٠٧", "٤٠٬٠٠٠", "٩٬٧٥٠"]);
    every_wrong_cell_flagged(t, "amount", &[("r0", "١٢٬٥٠٠"), ("r1", "٧٬٢٥٠"), ("r2", "٣٬١٠٧")]);
    // E: fils items «١٢٫٥٠٠, ٧٫٥٠٠» and total «٢٠٫٠٠٠», all swapped: the total adds up.
    let t = totals_table(&["١٢٬٥٠٠", "٧٬٥٠٠"], "٢٠٬٠٠٠");
    every_wrong_cell_flagged(t, "amount", &[("r0", "١٢٫٥٠٠"), ("r1", "٧٫٥٠٠")]);
    // L (round 3, B3): fils «١٢٫٥٠٠, ٧٫٢٥٠, ٣٫١٠٧, ٤٫٠٠٠»; two read «٬», two lose the mark
    // alike («٣١٠٧», «٤٠٠٠»). Integers of 4+ digits are no whole-amount evidence, so the two
    // swapped pairs stay flagged. (The two dropped-mark cells are a known follow-up.)
    let t = amounts(None, &["١٢٬٥٠٠", "٧٬٢٥٠", "٣١٠٧", "٤٠٠٠"]);
    every_wrong_cell_flagged(t, "amount", &[("r0", "١٢٫٥٠٠"), ("r1", "٧٫٢٥٠")]);
}

/// M (round 3): short unseparated integers still settle a whole-dinar column.
#[test]
fn hard_pair_short_integers_settle_a_whole_column() {
    let t = amounts(Some("IQD"), &["١٢٬٥٠٠", "٧٬٢٥٠", "٥٠٠", "٧٥٠"]);
    assert!(hard_pairs(t).is_empty());
}

/// The text-layer skip follows the value's source, `reads[0]`, not the other reads.
#[test]
fn hard_pair_text_layer_skip_follows_the_value_source() {
    let mut t = amounts(Some("KWD"), &["١٬٢٣٤"]);
    // A text-layer value with an OCR second read appended: still the text layer's value.
    t.rows[0].cells[0].reads = vec![rd("text-layer", "١٬٢٣٤", 1.0, &[]), rd("indic-crnn@v1", "١٬٢٣٤", 0.999, &[])];
    assert!(hard_pairs(t.clone()).is_empty());
    // Ink with no text in the layer is read by OCR.
    t.rows[0].cells[0].reads = vec![rd("text-layer-ink", "", 1.0, &[]), rd("indic-crnn@v1", "١٬٢٣٤", 0.999, &[])];
    assert_eq!(hard_pairs(t.clone()).len(), 1);
    // An OCR value with a text-layer read after it is OCR's.
    t.rows[0].cells[0].reads = vec![rd("indic-crnn@v1", "١٬٢٣٤", 0.999, &[]), rd("text-layer", "١٬٢٣٤", 1.0, &[])];
    assert_eq!(hard_pairs(t).len(), 1);
}

/// INDIC_APP_V5 escape app5-0001033: printed «٥٥٨٬٥٤٩» (558,549 IQD), both readers «٫», IndicA
/// with a leading «٠». The cell's text is IndicA's (`reads[0]`), and its value ignores the zero
/// (558.549); the swap of the text as read («٠٥٥٨٬٥٤٩») is bad grouping, so the cell was taken
/// for one that reads one way only. The swap is tested on the digits the value is made of, and
/// on every read.
#[test]
fn hard_pair_with_a_leading_zero_the_value_ignores() {
    let cell = |t: &mut Table, r: usize, a: &str, b: &str| {
        let c = &mut t.rows[r].cells[0];
        c.raw = a.into();
        c.value = parse_amount_in(a, CurrencyRules { decimals: 6 }, Sides::column(Role::Amount, true))
            .ok()
            .map(|x| Value::Money { minor: x.money.minor_string(), scale: x.money.scale });
        c.reads = vec![rd("indic-crnn@v1", a, 0.999, &[]), rd("indic-knn@v1", b, 0.999, &[])];
    };
    // One-cell document, as the harness scores it (cur None).
    let mut t = table("t0", Shape::NoTotal, &[("amount", Role::Amount)], &[&["x"]]);
    cell(&mut t, 0, "٠٥٥٨٫٥٤٩", "٥٥٨٫٥٤٩");
    assert_eq!(t.rows[0].cells[0].value, Some(Value::Money { minor: "558549".into(), scale: 3 }));
    let d = doc(vec![t]);
    let all: Vec<Flag> = model::CHECKS.iter().flat_map(|c| c.run(&d)).collect();
    let f: Vec<&Flag> = all.iter().filter(|f| f.reason == "sep_hard_pair").collect();
    assert_eq!(f.len(), 1, "{all:?}");
    assert_eq!((f[0].suggestion.as_deref(), f[0].cell.as_deref()), (Some("٥٥٨٬٥٤٩"), Some("t0/r0/amount")));
    assert!(f[0].is_open());
    // Only one read with the zero: the other read is the hard pair.
    let mut t = table("t0", Shape::NoTotal, &[("amount", Role::Amount)], &[&["x"]]);
    cell(&mut t, 0, "٠٥٥٨٫٥٤٩", "٠٥٥٨٫٥٤٩");
    t.rows[0].cells[0].reads[1] = rd("indic-knn@v1", "٥٥٨٫٥٤٩", 0.999, &[]);
    assert_eq!(hard_pairs(t).len(), 1);
    // In a column: whole dinars, two of them read «٫», one with the zero; every wrong cell flagged.
    let mut t = table("t0", Shape::NoTotal, &[("amount", Role::Amount)], &[&["x"], &["x"], &["x"], &["x"]]);
    cell(&mut t, 0, "٠٥٥٨٫٥٤٩", "٥٥٨٫٥٤٩");
    cell(&mut t, 1, "١٢٫٥٠٠", "١٢٫٥٠٠");
    cell(&mut t, 2, "٥٠٠", "٥٠٠");
    cell(&mut t, 3, "٧٥٠", "٧٥٠");
    let d = doc(vec![t]);
    let all: Vec<Flag> = model::CHECKS.iter().flat_map(|c| c.run(&d)).collect();
    for (cell, truth) in [("t0/r0/amount", "٥٥٨٬٥٤٩"), ("t0/r1/amount", "١٢٬٥٠٠")] {
        let on: Vec<&Flag> = all.iter().filter(|f| f.cell.as_deref() == Some(cell) && f.is_open()).collect();
        assert!(!on.is_empty(), "{cell} silent: {all:?}");
        assert!(on.iter().any(|f| f.suggestion.as_deref() == Some(truth)), "{cell}: {on:?}");
    }
    // A leading zero is no hard pair by itself: «٠٫٥٠٠» and «٠٠٫٥٠٠» still read one way only.
    for v in ["٠٫٥٠٠", "٠٠٫٥٠٠"] {
        assert!(hard_pairs(amounts(Some("KWD"), &[v])).is_empty(), "{v}");
    }
}
