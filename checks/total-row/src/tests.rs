//! Synthetic cases (no real data), Western and Arabic-Indic digits.

use super::*;
use model::Value;
use model::build::{doc, table, total};
use numparse::{CurrencyRules, parse_amount};

const COLS: &[(&str, Role)] = &[("serial", Role::Serial), ("date", Role::Date), ("details", Role::Details), ("amount", Role::Amount)];

/// Money typed as the pipeline types it: the reader's value even when the text has an issue
/// (`model::build` reads ASCII only).
fn typed(mut t: Table) -> Table {
    for r in &mut t.rows {
        for c in &mut r.cells {
            if c.col == "amount" || c.col == "debit" {
                c.value =
                    parse_amount(&c.raw, CurrencyRules { decimals: 6 }).ok().map(|a| Value::Money { minor: a.money.minor_string(), scale: a.money.scale });
            }
        }
    }
    t
}

fn ledger(rows: &[[&str; 4]]) -> Table {
    let rr: Vec<&[&str]> = rows.iter().map(|r| &r[..]).collect();
    typed(table("t0", Shape::NoTotal, COLS, &rr))
}

fn run(t: Table) -> Vec<(String, String)> {
    let d = doc(vec![t]);
    let before = d.clone();
    let f = TotalRow.run(&d);
    assert_eq!(d, before, "a check never changes the document");
    f.into_iter().map(|f| (f.reason, f.cell.unwrap_or_default())).collect()
}

fn one(reason: &str) -> Vec<(String, String)> {
    vec![(reason.into(), "t0".into())]
}

const WESTERN: [[&str; 4]; 4] = [
    ["1", "02/01/2024", "رواتب الموظفين", "1,250,000.00"],
    ["2", "05/01/2024", "مشتريات قرطاسية", "42,500.50"],
    ["3", "09/01/2024", "أجور نقل بضاعة", "18,000.00"],
    ["4", "12/01/2024", "صيانة مولدة المكتب", "75,250.25"],
];

const INDIC: [[&str; 4]; 4] = [
    ["١", "٠٢/٠١/٢٠٢٤", "رواتب الموظفين", "١٬٢٥٠٬٠٠٠٫٠٠"],
    ["٢", "٠٥/٠١/٢٠٢٤", "مشتريات قرطاسية", "٤٢٬٥٠٠٫٥٠"],
    ["٣", "٠٩/٠١/٢٠٢٤", "أجور نقل بضاعة", "١٨٬٠٠٠٫٠٠"],
    ["٤", "١٢/٠١/٢٠٢٤", "صيانة مولدة المكتب", "٧٥٬٢٥٠٫٢٥"],
];

fn with_last(rows: &[[&str; 4]; 4], last: [&str; 4]) -> Table {
    let mut v = rows.to_vec();
    v.push(last);
    ledger(&v)
}

#[test]
fn a_total_row_read_as_data_is_flagged() {
    // «المجموع» read «المج»: kept as a data row, so the table has no printed total.
    assert_eq!(run(with_last(&WESTERN, ["", "", "المج", "1,385,750.75"])), one("trow_sum_as_data"));
    assert_eq!(run(with_last(&INDIC, ["", "", "المج", "١٬٣٨٥٬٧٥٠٫٧٥"])), one("trow_sum_as_data"));
    // Its decimal mark misread as a group mark: the same digits, one separator shift away.
    assert_eq!(run(with_last(&INDIC, ["", "", "المج", "١٬٣٨٥٬٧٥٠٬٧٥"])), one("trow_sum_as_data"));
    assert_eq!(run(with_last(&WESTERN, ["", "", "", "1,385,750,75"])), one("trow_sum_as_data"));
    // A whole label and an English one.
    assert_eq!(run(with_last(&WESTERN, ["", "", "المجموع الكلي", "1,385,750.75"])), one("trow_sum_as_data"));
    let f = TotalRow.run(&doc(vec![with_last(&WESTERN, ["", "", "Tot", "1,385,750.75"])]));
    assert_eq!((f[0].args["label"].as_str(), f[0].args["sum"].as_str(), f[0].args["raw"].as_str()), ("Tot", "1385750.75", "1,385,750.75"));
}

#[test]
fn a_label_with_punctuation_is_a_total_label() {
    for label in ["المج:", "المجموع:", "Tot.", "Total:", "- المجموع -", "/المجموع", "الإجمالي."] {
        assert!(total_like(label), "{label}");
        assert_eq!(run(with_last(&WESTERN, ["", "", label, "1,385,750.75"])), one("trow_sum_as_data"), "{label}");
    }
    // Punctuation alone, or around a short start, is no label.
    for label in [":", "-", "ال:", "./"] {
        assert!(!total_like(label), "{label}");
    }
    // A label with punctuation and a misread amount: by its label.
    assert_eq!(run(with_last(&WESTERN, ["", "", "المج:", "1,885,750.75"])), one("trow_label_as_data"));
}

#[test]
fn a_total_label_outside_the_details_column_is_read() {
    // «المج» in the serial column, details empty: the label is read and named.
    let f = TotalRow.run(&doc(vec![with_last(&WESTERN, ["المج", "", "", "1,385,750.75"])]));
    assert_eq!((f[0].reason.as_str(), f[0].args["label"].as_str()), ("trow_sum_as_data", "المج"));
    // By its label alone, too (the amount misread).
    let f = TotalRow.run(&doc(vec![with_last(&WESTERN, ["المج", "", "", "1,885,750.75"])]));
    assert_eq!((f.len(), f[0].reason.as_str(), f[0].args["label"].as_str()), (1, "trow_label_as_data", "المج"));
    // Spread over the serial and date columns: read together.
    let f = TotalRow.run(&doc(vec![with_last(&WESTERN, ["المجموع", "الكلي", "", "1,885,750.75"])]));
    assert_eq!((f[0].reason.as_str(), f[0].args["label"].as_str()), ("trow_label_as_data", "المجموع الكلي"));
    // A data row's serial and date are part of its label, never a total's.
    assert!(run(with_last(&WESTERN, ["5", "15/01/2024", "المجموعة التجارية", "9,000.00"])).is_empty());
}

#[test]
fn a_total_row_followed_by_words_or_a_net_line_is_flagged() {
    let words = ["", "", "فقط مليون وثلاثمائة وخمسة وثمانون ألفًا وسبعمائة وخمسون دينارًا لا غير", ""];
    let net = ["", "", "الصافي", "1,380,750.75"];
    let total = ["", "", "المج", "1,385,750.75"];
    let rows = |tail: &[[&str; 4]]| {
        let mut v = WESTERN.to_vec();
        v.extend_from_slice(tail);
        ledger(&v)
    };
    // The total, then its amount in words; then a net line; then both.
    assert_eq!(run(rows(&[total, words])), one("trow_sum_as_data"));
    assert_eq!(run(rows(&[total, net])), one("trow_sum_as_data"));
    assert_eq!(run(rows(&[total, net, words])), one("trow_sum_as_data"));
    let f = TotalRow.run(&doc(vec![rows(&[total, words])]));
    assert_eq!((f[0].args["label"].as_str(), f[0].args["raw"].as_str()), ("المج", "1,385,750.75"));
    // Unlabelled, and in Arabic-Indic digits.
    let mut v = INDIC.to_vec();
    v.extend([["", "", "", "١٬٣٨٥٬٧٥٠٫٧٥"], ["", "", "فقط لا غير", ""]]);
    assert_eq!(run(ledger(&v)), one("trow_sum_as_data"));
    // By its label, the amount misread.
    assert_eq!(run(rows(&[["", "", "المجموع", "1,885,750.75"], net])), one("trow_label_as_data"));
    // An ordinary data row after the total-looking one: the rows above it are not passed over.
    let data = ["5", "13/01/2024", "إيجار المخزن", "40,000.00"];
    assert!(run(rows(&[["", "", "تسوية", "1,385,750.75"], data])).is_empty());
    // A words line after ordinary rows is silent.
    assert!(run(rows(&[words])).is_empty());
}

#[test]
fn only_one_separator_away_is_the_sum() {
    let m = |raw: &str| parse_amount(raw, CurrencyRules { decimals: 6 }).unwrap().money;
    let sum = m("1,385,750.75");
    for raw in ["1,385,750.75", "1,385,750,75", "1385750.75", "13,857,507.5", "138,575.075"] {
        assert!(same_digits(m(raw), sum), "{raw}");
    }
    // A group mark read as the decimal mark: three digits after it.
    assert!(same_digits(m("1,385.750"), m("1,385,750.00")));
    assert!(same_digits(m("1,385.750"), m("1,385,750")));
    // Trailing zeros are digits: a thousandth, or other digits, are not the sum.
    for (raw, s) in
        [("1,000.00", "1,000,000.00"), ("1,000", "1,000,000.00"), ("10.00", "1,000.00"), ("1,385,750.7", "1,385,750.75"), ("1,385.75", "1,385,750.00")]
    {
        assert!(!same_digits(m(raw), m(s)), "{raw} vs {s}");
    }
    // A row of 1,000.00 after rows that sum to 1,000,000.00 is an ordinary row.
    let rows = [
        ["1", "01/03/2024", "أ", "250,000.00"],
        ["2", "02/03/2024", "ب", "250,000.00"],
        ["3", "03/03/2024", "ج", "250,000.00"],
        ["4", "04/03/2024", "د", "250,000.00"],
        ["", "", "عمولة", "1,000.00"],
    ];
    assert!(run(ledger(&rows)).is_empty());
}

#[test]
fn a_total_row_whose_amount_is_misread_is_flagged_by_its_label() {
    let f = TotalRow.run(&doc(vec![with_last(&WESTERN, ["", "", "المجمو", "1,885,750.75"])]));
    assert_eq!(f.len(), 1);
    assert_eq!((f[0].reason.as_str(), f[0].severity == model::Severity::Warn), ("trow_label_as_data", true));
    assert_eq!(run(with_last(&INDIC, ["", "", "الإجمالي", "١٬٣٨٠٬٠٠٠٫٠٠"])), one("trow_label_as_data"));
}

#[test]
fn honest_tables_are_silent() {
    // A real last row whose amount happens to be the sum of the rows above it.
    let rows = [["1", "01/02/2024", "أ", "100.00"], ["2", "02/02/2024", "ب", "200.00"], ["3", "03/02/2024", "ج", "300.00"], ["4", "04/02/2024", "د", "600.00"]];
    assert!(run(ledger(&rows)).is_empty());
    // An ordinary last row with no serial or date, and a label that is not a total's.
    assert!(run(with_last(&WESTERN, ["", "", "عمولة مصرفية", "2,500.00"])).is_empty());
    // «المجموعة» (a group) on a row with its serial and date is data.
    assert!(run(with_last(&WESTERN, ["5", "15/01/2024", "المجموعة التجارية", "9,000.00"])).is_empty());
    // «الم» alone starts too many words.
    assert!(run(with_last(&WESTERN, ["", "", "الم", "9,000.00"])).is_empty());
    // A table with its printed total found is the totals check's business.
    let mut t = with_last(&WESTERN, ["", "", "المج", "1,385,750.75"]);
    t.printed_total = Some(total("1,385,750.75", "amount"));
    assert!(run(t).is_empty());
    // Too few rows to say what the rows look like.
    assert!(run(ledger(&[WESTERN[0], WESTERN[1], ["", "", "المج", "1,292,500.50"]])).is_empty());
    // An unreadable amount above (the numbers check flags it): the sum is unknown, so a data
    // row stays quiet and a total's label is all that is left.
    let mut rows = WESTERN;
    rows[1][3] = "42,5OO.50";
    assert!(run(with_last(&rows, ["5", "13/01/2024", "إيجار المخزن", "1,385,750.75"])).is_empty());
    assert_eq!(run(with_last(&rows, ["", "", "المج", "1,385,750.75"])), one("trow_label_as_data"));
}

#[test]
fn a_printed_total_with_other_decimals_is_flagged() {
    let mut t = ledger(&WESTERN);
    t.shape = Shape::TotalsOnly;
    t.printed_total = Some(total("1,385,750.7", "amount"));
    let f = TotalRow.run(&doc(vec![t.clone()]));
    assert_eq!(f.len(), 1);
    assert_eq!(
        (f[0].reason.as_str(), f[0].cell.as_deref(), f[0].args["got"].as_str(), f[0].args["expected"].as_str()),
        ("trow_total_decimals", Some("t0"), "1", "2")
    );
    // Arabic-Indic: a balance table's total debit «٥٬٧٣٦٬٦٠٢٫٣» among 2-decimal amounts.
    let mut t = ledger(&INDIC);
    t.shape = Shape::Balance;
    let m = parse_amount("٥٬٧٣٦٬٦٠٢٫٣", CurrencyRules { decimals: 6 }).unwrap().money;
    t.printed_total =
        Some(model::PrintedTotal {
            raw: "٥٬٧٣٦٬٦٠٢٫٣".into(), minor: Some(m.minor_string()), scale: m.scale, col: Some("amount".into()), crop_ref: None
        });
    assert_eq!(run(t), one("trow_total_decimals"));
    // The column's own count of decimals, or a total printed with none: not this check's question.
    for raw in ["1,385,750.75", "1,385,750"] {
        let mut t = ledger(&WESTERN);
        t.shape = Shape::TotalsOnly;
        t.printed_total = Some(total(raw, "amount"));
        assert!(run(t).is_empty(), "{raw}");
    }
}

// ------------------------------------------------------------------ total-row cells

const BAL_COLS: &[(&str, Role)] = &[("serial", Role::Serial), ("details", Role::Details), ("debit", Role::Debit), ("balance", Role::Balance)];

/// A balance statement as the pipeline leaves it: opening row, two data rows, total row; every
/// money cell typed the way the pipeline types it (the reader's value even when the text has an
/// issue; nothing at all when it does not parse).
fn statement(total_debit: &str, total_balance: &str) -> Table {
    let rows: [[&str; 4]; 4] = [
        ["", "رصيد سابق", "", "٢٦٬٠٠٠٬٠٠٠٫٠٠"],
        ["١", "اشتراك إنترنت", "٨٠٬٨٠٨٫٢٥", "٢٥٬٩١٩٬١٩١٫٧٥"],
        ["٢", "مصاريف ضيافة", "٩٬٠٧٢٫٠٠", "٢٥٬٩١٠٬١١٩٫٧٥"],
        ["", "المجموع", total_debit, total_balance],
    ];
    let rr: Vec<&[&str]> = rows.iter().map(|r| &r[..]).collect();
    let mut t = table("t0", Shape::Balance, BAL_COLS, &rr);
    for r in &mut t.rows {
        for c in r.cells.iter_mut().filter(|c| c.col == "debit" || c.col == "balance") {
            c.value = parse_amount(&c.raw, CurrencyRules { decimals: 6 }).ok().map(|a| Value::Money { minor: a.money.minor_string(), scale: a.money.scale });
        }
    }
    t.rows[0].kind = RowKind::Subtotal;
    t.rows[3].kind = RowKind::Subtotal;
    t
}

fn cells(t: Table) -> Vec<(String, String)> {
    run(t).into_iter().filter(|(r, _)| r.starts_with("trow_cell_")).collect()
}

#[test]
fn a_clean_agreeing_total_row_is_left_alone() {
    assert!(cells(statement("٨٩٬٨٨٠٫٢٥", "٢٥٬٩١٠٬١١٩٫٧٥")).is_empty());
    // A blank cell in a total row says nothing.
    assert!(cells(statement("٨٩٬٨٨٠٫٢٥", "")).is_empty());
}

/// The glyph-memory sim's silent totals: a decimal mark read twice, or as a group mark.
#[test]
fn a_total_cell_that_does_not_read_cleanly_is_flagged_on_the_cell() {
    for (debit, balance, at) in [
        ("٨٩٬٨٨٠٫٢٥", "٢٥٬٩١٠٬١١٩٫٬٧٥", "t0/r3/balance"),
        ("٨٩٬٨٨٠٫٬٢٥", "٢٥٬٩١٠٬١١٩٫٧٥", "t0/r3/debit"),
        ("٨٩٬٨٨٠٫٢٥", "٢٥٬٩١٠٬١١٩٬٧٥", "t0/r3/balance"),
        ("٨٩٬٨٨٠٫٢٥", "٢٥٬٩١٠٬١١٩٬٫٧٥", "t0/r3/balance"),
    ] {
        let t = statement(debit, balance);
        let f = TotalRow.run(&doc(vec![t]));
        let unreadable: Vec<_> = f.iter().filter(|f| f.reason == "trow_cell_unreadable").collect();
        assert_eq!(unreadable.len(), 1, "{debit} {balance}: {f:#?}");
        assert_eq!(unreadable[0].cell.as_deref(), Some(at));
        assert_eq!(unreadable[0].severity, model::Severity::Error);
    }
    // The opening balance row is read the same way.
    let mut t = statement("٨٩٬٨٨٠٫٢٥", "٢٥٬٩١٠٬١١٩٫٧٥");
    t.rows[0].cells[3].raw = "٢٦٬٠٠٠٬٠٠٠٫٬٠٠".into();
    t.rows[0].cells[3].value = None;
    assert_eq!(cells(t), vec![("trow_cell_unreadable".to_string(), "t0/r0/balance".to_string())]);
}

/// Mismatch errors on the cells of a document, from this check and from the subtotals check.
fn mismatches(t: Table) -> Vec<(String, String)> {
    let d = doc(vec![t]);
    let mut f = TotalRow.run(&d);
    f.extend(check_subtotals::Subtotals.run(&d));
    f.into_iter().filter(|f| f.reason.ends_with("_mismatch")).map(|f| (f.reason, f.cell.unwrap_or_default())).collect()
}

#[test]
fn a_total_cell_that_does_not_agree_with_its_column_is_flagged_on_the_cell() {
    // The balance column's total not the closing balance: this check's, and no other's.
    let balance = || statement("٨٩٬٨٨٠٫٢٥", "٢٥٬٩١٠٬١٩١٫٧٥");
    assert_eq!(cells(balance()), vec![("trow_cell_mismatch".to_string(), "t0/r3/balance".to_string())]);
    assert_eq!(mismatches(balance()), vec![("trow_cell_mismatch".to_string(), "t0/r3/balance".to_string())]);
    // The debit total one digit off: the subtotals check's `sub_total_mismatch`, one error only.
    let debit = || statement("٨٩٬٨٨٠٫٨٥", "٢٥٬٩١٠٬١١٩٫٧٥");
    assert!(cells(debit()).is_empty());
    assert_eq!(mismatches(debit()), vec![("sub_total_mismatch".to_string(), "t0/r3/debit".to_string())]);
}

/// A photo's opening balance «1,000.000» among whole amounts: a group mark read as the decimal mark.
#[test]
fn a_total_row_cell_with_other_decimals_is_flagged_on_the_cell() {
    let rows: [[&str; 4]; 5] = [
        ["", "رصيد سابق", "", "1,000.000"],
        ["1", "a", "250,000", "750,000"],
        ["2", "b", "83,000", "667,000"],
        ["3", "c", "17,000", "650,000"],
        ["", "المجموع", "350,000", "650,000"],
    ];
    let rr: Vec<&[&str]> = rows.iter().map(|r| &r[..]).collect();
    let mut t = table("t0", Shape::Balance, BAL_COLS, &rr);
    for r in &mut t.rows {
        for c in r.cells.iter_mut().filter(|c| c.col == "debit" || c.col == "balance") {
            c.value = parse_amount(&c.raw, CurrencyRules { decimals: 6 }).ok().map(|a| Value::Money { minor: a.money.minor_string(), scale: a.money.scale });
        }
    }
    t.rows[0].kind = RowKind::Subtotal;
    t.rows[4].kind = RowKind::Subtotal;
    let f = TotalRow.run(&doc(vec![t]));
    let d: Vec<_> = f.iter().filter(|f| f.reason == "trow_total_decimals").collect();
    assert_eq!(d.len(), 1, "{f:#?}");
    assert_eq!((d[0].cell.as_deref(), d[0].args["got"].as_str(), d[0].args["expected"].as_str()), (Some("t0/r0/balance"), "3", "0"));
}

#[test]
fn a_page_total_agrees_with_its_page() {
    // Rows 1-2, page total, rows 4-5, total of the page below it: both agree. A tax column: no
    // other check adds it up.
    let cols: &[(&str, Role)] = &[("serial", Role::Serial), ("date", Role::Date), ("details", Role::Details), ("tax", Role::Tax)];
    let rows: [[&str; 4]; 6] =
        [["1", "", "a", "100"], ["2", "", "b", "200"], ["", "", "Page total", "300"], ["3", "", "c", "50"], ["4", "", "d", "25"], ["", "", "Page total", "75"]];
    let rr: Vec<&[&str]> = rows.iter().map(|r| &r[..]).collect();
    let mut t = table("t0", Shape::TotalsOnly, cols, &rr);
    let money = |raw: &str| Some(Value::Money { minor: raw.into(), scale: 0 });
    for r in &mut t.rows {
        r.cells[3].value = money(&r.cells[3].raw);
    }
    t.rows[2].kind = RowKind::Subtotal;
    t.rows[5].kind = RowKind::Subtotal;
    assert!(mismatches(t.clone()).is_empty());
    // The grand total of the whole table agrees too; anything else does not.
    t.rows[5].cells[3].raw = "375".into();
    t.rows[5].cells[3].value = money("375");
    assert!(mismatches(t.clone()).is_empty());
    t.rows[5].cells[3].raw = "385".into();
    t.rows[5].cells[3].value = money("385");
    assert_eq!(mismatches(t), vec![("trow_cell_mismatch".to_string(), "t0/r5/tax".to_string())]);
}

/// The same page totals in an amount column are the subtotals check's: one error, not two.
#[test]
fn an_amount_total_that_does_not_add_up_is_one_error() {
    let rows: [[&str; 4]; 6] = [
        ["1", "", "a", "100"],
        ["2", "", "b", "200"],
        ["", "", "Page total", "300"],
        ["3", "", "c", "50"],
        ["4", "", "d", "25"],
        ["", "", "Page total", "385"],
    ];
    let rr: Vec<&[&str]> = rows.iter().map(|r| &r[..]).collect();
    let mut t = typed(table("t0", Shape::TotalsOnly, COLS, &rr));
    t.rows[2].kind = RowKind::Subtotal;
    t.rows[5].kind = RowKind::Subtotal;
    assert_eq!(mismatches(t), vec![("sub_total_mismatch".to_string(), "t0/r5/amount".to_string())]);
}

/// A balance statement whose money cells are typed by the column's own reading (its Dr/Cr
/// letters, its currency).
fn marked_statement(rows: &[[&str; 4]], cur: Option<&str>) -> Table {
    let rr: Vec<&[&str]> = rows.iter().map(|r| &r[..]).collect();
    let mut t = table("t0", Shape::Balance, BAL_COLS, &rr);
    for c in &mut t.columns {
        c.cur = cur.map(String::from);
    }
    let marks: Vec<_> = t.columns.iter().map(|c| (c.key.clone(), c.role, column_marks(&t, c))).collect();
    let rules = CurrencyRules::for_code(cur);
    for r in &mut t.rows {
        for c in &mut r.cells {
            let Some((_, role, m)) = marks.iter().find(|(k, role, _)| *k == c.col && role.is_money()) else { continue };
            let sides = m.sides(*role, &c.raw);
            c.value = parse_amount_in(&c.raw, rules, sides).ok().map(|a| Value::Money { minor: a.money.minor_string(), scale: a.money.scale });
        }
    }
    t.rows[0].kind = RowKind::Subtotal;
    let last = t.rows.len() - 1;
    t.rows[last].kind = RowKind::Subtotal;
    t
}

/// What the numbers check settles in a data cell is no question in a total either: the Arabic
/// minus (its direction mark is part of the locale's symbol), a Dr/Cr letter the column
/// confirms, a European form in a euro column.
#[test]
fn a_total_cell_reads_by_the_numbers_checks_rules() {
    let negative = marked_statement(
        &[
            ["", "رصيد سابق", "", "٥٠٬٠٠٠٫٠٠"],
            ["١", "اشتراك إنترنت", "٢٠٬٠٠٠٫٠٠", "٣٠٬٠٠٠٫٠٠"],
            ["٢", "مصاريف ضيافة", "٥٠٬٠٠٠٫٠٠", "\u{061C}-٢٠٬٠٠٠٫٠٠"],
            ["٣", "إيجار", "١٠٬٠٠٠٫٠٠", "\u{061C}-٣٠٬٠٠٠٫٠٠"],
            ["", "المجموع", "٨٠٬٠٠٠٫٠٠", "\u{061C}-٣٠٬٠٠٠٫٠٠"],
        ],
        None,
    );
    assert!(TotalRow.run(&doc(vec![negative])).is_empty());
    let letters = marked_statement(
        &[
            ["", "Opening", "", "1,250,000 C"],
            ["1", "a", "100,000", "1,150,000 C"],
            ["2", "b", "100,000", "1,050,000 C"],
            ["3", "c", "50,000", "1,000,000 C"],
            ["", "Total", "250,000", "1,000,000 C"],
        ],
        None,
    );
    assert!(TotalRow.run(&doc(vec![letters])).is_empty());
    let euro = marked_statement(
        &[
            ["", "Saldo", "", "1.250.000,00"],
            ["1", "a", "100.000,00", "1.150.000,00"],
            ["2", "b", "100.000,00", "1.050.000,00"],
            ["3", "c", "50.000,00", "1.000.000,00"],
            ["", "Summe", "250.000,00", "1.000.000,00"],
        ],
        Some("EUR"),
    );
    let f = TotalRow.run(&doc(vec![euro]));
    assert!(f.is_empty(), "{f:#?}");
    // A stray letter the column does not confirm is still a question.
    let stray = marked_statement(
        &[
            ["", "Opening", "", "1,250,000"],
            ["1", "a", "100,000", "1,150,000"],
            ["2", "b", "100,000", "1,050,000"],
            ["3", "c", "50,000", "1,000,000"],
            ["", "Total", "250,000", "1,000,000 C"],
        ],
        None,
    );
    assert_eq!(cells(stray), vec![("trow_cell_unreadable".to_string(), "t0/r4/balance".to_string())]);
}

#[test]
fn a_total_the_user_fixed_is_theirs() {
    let mut d = doc(vec![statement("٨٩٬٨٨٠٫٢٥", "٢٥٬٩١٠٬١١٩٫٬٧٥")]);
    let cref = model::CellRef::new("t0", "r3", "balance");
    model::user_edit(&mut d, &cref.to_string(), "٢٥٬٩١٠٬١١٩٫٧٥".into(), Value::Money { minor: "2591011975".into(), scale: 2 }).unwrap();
    assert!(TotalRow.run(&d).iter().all(|f| !f.reason.starts_with("trow_cell_")), "{:#?}", TotalRow.run(&d));
}

/// Re-check converted documents with this check (no models needed): reads every `*.doc.json`
/// under `TROW_REPLAY_IN` and writes this check's flags next to them under `TROW_REPLAY_OUT`
/// as `<name>.trow.json`. Used to measure the glyph-memory corpus before and after.
#[test]
#[ignore = "measurement on a local corpus"]
fn replay_converted_documents() {
    let (Ok(input), Ok(out)) = (std::env::var("TROW_REPLAY_IN"), std::env::var("TROW_REPLAY_OUT")) else { return };
    std::fs::create_dir_all(&out).unwrap();
    for e in std::fs::read_dir(&input).unwrap().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(stem) = name.strip_suffix(".doc.json") else { continue };
        let d = Document::from_json(&std::fs::read_to_string(e.path()).unwrap()).unwrap();
        let flags = TotalRow.run(&d);
        std::fs::write(std::path::Path::new(&out).join(format!("{stem}.trow.json")), serde_json::to_string(&flags).unwrap()).unwrap();
    }
}
