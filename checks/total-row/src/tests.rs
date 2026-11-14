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
