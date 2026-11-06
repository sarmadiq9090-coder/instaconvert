//! Columns of bare numbers that repeat, and ruled tables with nothing in them, end to end on
//! synthetic text-layer pages. A role must never cost a number its checks.

extern crate check_balance;
extern crate check_completeness;
extern crate check_numbers;
extern crate check_serials;
extern crate check_totals;

use image::{GrayImage, Luma};
use model::{Document, Lang, Mode, Role, Severity, Source, SourceKind, State, TextChar, Value};
use pipeline::{Options, PageData, convert};

const X0: u32 = 100;
const COL: u32 = 300;
const RH: u32 = 50;
/// A cell that shows ink with nothing in the text layer: a number drawn as a picture.
const PICTURE: &str = "<picture>";

fn line(img: &mut GrayImage, x: std::ops::Range<u32>, y: std::ops::Range<u32>) {
    for yy in y {
        for xx in x.clone() {
            img.put_pixel(xx, yy, Luma([0]));
        }
    }
}

/// Ruled grids one under the other, each `(headers, rows)`. No headers means no header row. A line
/// of text above them keeps the page a text-layer page even when the grids hold no text.
fn page(i: u32, grids: &[(&[&str], Vec<Vec<&str>>)]) -> PageData {
    let cols = grids.iter().map(|g| g.1.first().map_or(g.0.len(), Vec::len)).max().unwrap_or(1) as u32;
    let lines: u32 = grids.iter().map(|g| g.1.len() as u32 + u32::from(!g.0.is_empty()) + 3).sum();
    let mut img = GrayImage::from_pixel(X0 * 2 + cols * COL, 200 + lines * RH, Luma([255]));
    let mut chars = Vec::new();
    for (k, ch) in "Synthetic form".chars().enumerate() {
        chars.push(TextChar { ch, bbox: [(X0 + k as u32 * 10) as f32, 40.0, 9.0, 18.0] });
        if ch != ' ' {
            line(&mut img, X0 + k as u32 * 10..X0 + k as u32 * 10 + 7, 40..58);
        }
    }
    let mut y0 = 100;
    for (heads, rows) in grids {
        let n = rows.len() as u32 + u32::from(!heads.is_empty());
        let width = rows.first().map_or(heads.len(), Vec::len) as u32;
        for r in 0..=n {
            line(&mut img, X0..X0 + width * COL + 2, y0 + r * RH..y0 + r * RH + 2);
        }
        for c in 0..=width {
            line(&mut img, X0 + c * COL..X0 + c * COL + 2, y0..y0 + n * RH + 2);
        }
        let mut put = |r: u32, c: u32, s: &str| {
            for (k, ch) in s.chars().enumerate() {
                chars.push(TextChar { ch, bbox: [(X0 + c * COL + 20 + k as u32 * 10) as f32, (y0 + r * RH + 15) as f32, 9.0, 18.0] });
            }
        };
        for (c, h) in heads.iter().enumerate() {
            put(0, c as u32, h);
        }
        let first = u32::from(!heads.is_empty());
        for (r, row) in rows.iter().enumerate() {
            for (c, s) in row.iter().enumerate() {
                if *s == PICTURE {
                    let (x, y) = (X0 + c as u32 * COL + 30, y0 + (r as u32 + first) * RH + 15);
                    line(&mut img, x..x + 80, y..y + 20);
                } else {
                    put(r as u32 + first, c as u32, s);
                }
            }
        }
        y0 += (n + 3) * RH;
    }
    PageData { i, dpi: 150, image: img, chars }
}

fn go(pages: &[PageData]) -> Document {
    let source = Source { sha256: "0".repeat(64), kind: SourceKind::Text, pages: pages.len() as u32, locked: false, name: None };
    convert(pages, &Options { mode: Mode::Fast, source }).0
}

fn one(heads: &[&str], rows: Vec<Vec<&str>>) -> Document {
    go(&[page(0, &[(heads, rows)])])
}

fn open<'a>(d: &'a Document, reason: &str) -> Vec<&'a model::Flag> {
    d.flags.iter().filter(|f| f.is_open() && f.reason == reason).collect()
}

fn reasons(d: &Document) -> Vec<&str> {
    d.flags.iter().filter(|f| f.is_open()).map(|f| f.reason.as_str()).collect()
}

fn roles(d: &Document) -> Vec<Role> {
    d.tables[0].columns.iter().map(|c| c.role).collect()
}

/// Codes that repeat, in the first column, with a details column and these amounts.
fn coded<'a>(amounts: &[&'a str]) -> Vec<Vec<&'a str>> {
    amounts.iter().enumerate().map(|(i, a)| vec![if i % 3 == 0 { "102" } else { "101" }, "stationery", a]).collect()
}

const AMOUNTS: [&str; 8] = ["100.00", "200.00", "300.00", "400.00", "500.00", "600.00", "700.00", "800.00"];

/// In the real number columns everything keeps working when a code column stands before them: a
/// money role on the codes would take over `Table::column(Role::Amount)`, the printed total and the
/// running balance.
#[test]
fn a_repeating_code_column_before_the_amounts_leaves_their_total_alone() {
    let mut rows = coded(&AMOUNTS);
    rows.push(vec!["", "Total", "3,600.00"]);
    let d = one(&["Code", "Details", "Amount"], rows);
    assert_eq!(roles(&d), [Role::Other, Role::Details, Role::Amount]);
    assert_eq!(d.tables[0].printed_total.as_ref().and_then(|p| p.col.as_deref()), Some("amount"));
    assert_eq!(model::table_diff(&d.tables[0]).map(|m| m.is_zero()), Some(true));
    assert_eq!(reasons(&d), ["ser_column_numbers"], "one for the column, none per row");
    assert_ne!(d.summary.state, State::Consistent, "its numbers were checked by nothing");

    // A wrong amount still breaks the total.
    let mut rows = coded(&AMOUNTS);
    rows.push(vec!["", "Total", "3,700.00"]);
    let d = one(&["Code", "Details", "Amount"], rows);
    assert_eq!(open(&d, "tot_mismatch").len(), 1, "{:?}", reasons(&d));
    // And an amount that does not read is still flagged on its cell.
    let mut amounts = AMOUNTS;
    amounts[3] = "35.13.";
    let d = one(&["Code", "Details", "Amount"], coded(&amounts));
    assert_eq!(open(&d, "num_unparsed").iter().map(|f| f.cell.as_deref()).collect::<Vec<_>>(), [Some("t0/r3/amount")]);
}

#[test]
fn a_repeating_code_column_before_the_amounts_leaves_their_running_balance_alone() {
    let rows: Vec<Vec<&str>> = vec![
        vec!["101", "opening", "", "1,000.00"],
        vec!["101", "fee", "100.00", "1,100.00"],
        vec!["102", "fee", "100.00", "1,200.00"],
        vec!["101", "fee", "100.00", "1,300.00"],
        vec!["101", "fee", "100.00", "1,400.00"],
        vec!["102", "fee", "100.00", "1,500.00"],
    ];
    let d = one(&["Code", "Details", "Amount", "Balance"], rows.clone());
    assert_eq!(roles(&d), [Role::Other, Role::Details, Role::Amount, Role::Balance]);
    assert!(open(&d, "bal_row").is_empty(), "{:?}", reasons(&d));
    assert!(open(&d, "ser_dup").is_empty());
    // A broken balance is still found.
    let mut broken = rows;
    broken[3][3] = "1,350.00";
    let d = one(&["Code", "Details", "Amount", "Balance"], broken);
    assert!(!open(&d, "bal_row").is_empty(), "{:?}", reasons(&d));
}

/// Whole amounts with no separators beside no other money are the table's money: they enter the
/// money checks, where they were not before, and every doubt there is a flag on its cell.
#[test]
fn repeating_whole_amounts_with_no_other_money_enter_the_money_checks() {
    let heads = ["Date", "Details", "Instalment"];
    let dated = |vals: &[&'static str]| -> Vec<Vec<&'static str>> {
        const DATES: [&str; 10] =
            ["13/01/2026", "14/01/2026", "15/01/2026", "16/01/2026", "17/01/2026", "18/01/2026", "19/01/2026", "20/01/2026", "21/01/2026", "22/01/2026"];
        vals.iter().zip(DATES).map(|(v, d)| vec![d, "stationery", *v]).collect()
    };
    let d = one(&heads, dated(&["25000", "25000", "1500", "25000", "1500", "25000", "2500", "25000", "1500", "25000"]));
    assert_eq!(roles(&d)[2], Role::Amount);
    assert!(matches!(d.tables[0].rows[0].cells[2].value, Some(Value::Money { .. })));
    assert!(reasons(&d).iter().all(|r| !r.starts_with("ser_")), "{:?}", reasons(&d));
    // The checks of money, on cells the serial check only ever called duplicates.
    let d = one(&heads, dated(&["25000", "25000", "1500", "25000", "1500", "25000", "35.13.", "25000", "1500", "25000"]));
    assert_eq!(roles(&d)[2], Role::Amount);
    assert_eq!(open(&d, "num_unparsed").len(), 1, "{:?}", reasons(&d));
    let d = one(&heads, dated(&["25000", "25000", "1500", "25000", "1500", "25000", "", "25000", "1500", "25000"]));
    assert_eq!(roles(&d)[2], Role::Amount);
    assert_eq!(open(&d, "num_empty").len(), 1, "{:?}", reasons(&d));
}

/// Mostly blank, as codes on some rows are: every blank would be its own money flag.
#[test]
fn a_mostly_blank_repeating_column_is_one_flag_and_not_a_flag_per_blank() {
    let vals = ["101", "", "101", "", "101", "", "102", "", "101", "101"];
    let rows: Vec<Vec<&str>> = vals.iter().map(|v| vec!["13/01/2026", "stationery", *v]).collect();
    let d = one(&["Date", "Details", "Code"], rows);
    assert_eq!(roles(&d)[2], Role::Other, "no money beside it, but too blank to be the table's money");
    assert!(open(&d, "num_empty").is_empty(), "{:?}", reasons(&d));
    assert_eq!(open(&d, "ser_column_numbers").len(), 1, "{:?}", reasons(&d));
}

/// A second money column, whole amounts under a header the app does not know: not in the money
/// checks, as before, but it says so in one open flag. Its text stays as printed.
#[test]
fn repeating_numbers_beside_real_money_stay_visible_in_one_open_flag() {
    let rows: Vec<Vec<&str>> =
        ["05000", "05000", "02500", "05000", "02500", "05000", "05000", "05000"].iter().zip(AMOUNTS).map(|(fee, a)| vec![*fee, "stationery", a]).collect();
    let d = one(&["Fee", "Details", "Amount"], rows);
    assert_eq!(roles(&d), [Role::Other, Role::Details, Role::Amount]);
    assert_eq!(d.tables[0].rows[0].cells[0].raw, "05000");
    assert_eq!(d.tables[0].rows[0].cells[0].value, Some(Value::Text { s: "05000".into() }), "leading zeros stay");
    let f = open(&d, "ser_column_numbers");
    assert_eq!(f.len(), 1, "{:?}", reasons(&d));
    assert_eq!(f[0].severity, Severity::Warn);
    assert_eq!(f[0].cell.as_deref(), Some("t0"));
    assert_eq!(f[0].args.get("column").map(String::as_str), Some("Fee"));
    let args = ["numbers", "distinct", "others"].map(|k| f[0].args[k].as_str());
    assert_eq!(args, ["8", "2", "0"]);
    for lang in [Lang::Ar, Lang::En] {
        let text = model::reason_text(&f[0].reason, &f[0].args, lang);
        assert!(!text.contains('{') && text.contains("Fee"), "{text}");
    }
    assert_ne!(d.summary.state, State::Consistent);
}

/// Money that is written as money never was a serial, however often it repeats.
#[test]
fn repeating_amounts_written_as_money_stay_in_the_money_checks() {
    let rows: Vec<Vec<&str>> =
        ["5,000.00", "5,000.00", "2,500.00", "5,000.00", "2,500.00", "5,000.00"].iter().map(|v| vec![*v, "stationery", "13/01/2026"]).collect();
    let d = one(&["Instalment", "Details", "Date"], rows);
    assert_eq!(roles(&d)[0], Role::Amount, "the header is unknown: the text decides");
    assert!(reasons(&d).iter().all(|r| !r.starts_with("ser_")), "{:?}", reasons(&d));
    let rows: Vec<Vec<&str>> = ["25000", "25000", "1500", "25000", "1500", "25000"].iter().map(|v| vec![*v, "stationery"]).collect();
    let d = one(&["Amount", "Details"], rows);
    assert_eq!(roles(&d)[0], Role::Amount, "the header says money");
}

/// A printed «م» or "No" is the document's own word for the column: the role stays, and the check
/// says it in one flag.
#[test]
fn a_column_the_header_calls_serial_keeps_its_role_and_gets_one_flag() {
    let rows: Vec<Vec<&str>> = ["7", "7", "7", "8", "8", "8", "9", "9"].iter().zip(AMOUNTS).map(|(s, a)| vec![*s, "stationery", a]).collect();
    let d = one(&["No", "Details", "Amount"], rows);
    assert_eq!(roles(&d)[0], Role::Serial);
    assert!(open(&d, "ser_dup").is_empty(), "{:?}", reasons(&d));
    let f = open(&d, "ser_dup_column");
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].severity, Severity::Warn);
    assert_eq!(["dups", "filled", "distinct"].map(|k| f[0].args[k].as_str()), ["5", "8", "3"]);
}

/// The other side of the threshold: a real serial column with a few real duplicates.
#[test]
fn a_real_serial_column_with_a_few_duplicates_keeps_its_flag_on_each_cell() {
    let mut serial: Vec<String> = (1..=20).map(|n| n.to_string()).collect();
    serial[6] = "6".into();
    serial[14] = "14".into();
    let rows: Vec<Vec<&str>> = serial.iter().map(|s| vec![s.as_str(), "stationery", "1,000.00"]).collect();
    let d = one(&["Ref", "Details", "Amount"], rows);
    assert_eq!(roles(&d)[0], Role::Serial, "the header is unknown: the text decides");
    let dups: Vec<_> = open(&d, "ser_dup").iter().map(|f| f.cell.clone().unwrap()).collect();
    assert_eq!(dups, ["t0/r6/serial", "t0/r14/serial"]);
    assert!(open(&d, "ser_dup_column").is_empty());
    assert!(open(&d, "ser_column_numbers").is_empty());
}

/// Numbering that starts again on each page is a serial on every page: only the whole table repeats.
/// The pages stay one table and the column stays a serial, with one flag.
#[test]
fn numbering_that_restarts_on_each_page_is_one_flag_on_a_serial() {
    let rows: Vec<Vec<&str>> = ["1", "2", "3", "4", "5", "6", "7", "8"].iter().zip(AMOUNTS).map(|(s, a)| vec![*s, "stationery", a]).collect();
    let heads: &[&str] = &["Ref", "Details", "Amount"];
    let d = go(&[page(0, &[(heads, rows.clone())]), page(1, &[(heads, rows.clone())]), page(2, &[(heads, rows)])]);
    assert_eq!(d.tables.len(), 1);
    assert_eq!(roles(&d)[0], Role::Serial);
    assert!(open(&d, "ser_dup").is_empty(), "{:?}", reasons(&d));
    let f = open(&d, "ser_dup_column");
    assert_eq!(f.len(), 1);
    assert_eq!(["dups", "filled", "distinct"].map(|k| f[0].args[k].as_str()), ["16", "24", "8"]);
}

/// The decision is made on the whole table, so the pages of a long table agree on it.
#[test]
fn a_code_column_over_several_pages_is_one_table() {
    let rows = coded(&AMOUNTS);
    let heads: &[&str] = &["Code", "Details", "Amount"];
    let d = go(&[page(0, &[(heads, rows.clone())]), page(1, &[(heads, rows)])]);
    assert_eq!(d.tables.len(), 1);
    assert_eq!(roles(&d)[0], Role::Other);
    assert_eq!(open(&d, "ser_column_numbers").len(), 1, "{:?}", reasons(&d));
}

fn blank(rows: usize, cols: usize) -> Vec<Vec<&'static str>> {
    vec![vec![""; cols]; rows]
}

/// A ruled form left empty: no text and no ink in any cell, so nothing to lose. It was a table with
/// no rows: an empty sheet, a «no total» state for the whole document, and "no rows" for a page of
/// text.
#[test]
fn a_ruled_table_with_nothing_in_it_is_dropped() {
    let d = go(&[page(0, &[(&[], blank(6, 3))])]);
    assert!(d.tables.is_empty(), "{:#?}", d.tables);
    assert!(d.blocks.iter().all(|b| b.kind != model::BlockKind::Table));
    assert!(open(&d, "cmp_no_rows").is_empty(), "the page has its text: {:?}", reasons(&d));
    assert_eq!(d.summary.state, State::Document);
    assert!(d.blocks.iter().any(|b| b.text.contains("Synthetic form")), "the text outside it stays");
}

#[test]
fn an_empty_ruled_table_does_not_keep_the_real_one_from_reconciling() {
    let mut rows: Vec<Vec<&str>> = AMOUNTS.iter().map(|a| vec!["stationery", *a]).collect();
    rows.push(vec!["Total", "3,600.00"]);
    let d = go(&[page(0, &[(&["Details", "Amount"], rows), (&[], blank(4, 2))])]);
    assert_eq!(d.tables.len(), 1, "{:#?}", d.tables);
    assert_eq!(d.tables[0].id, "t0");
    assert_eq!(d.summary.state, State::Consistent, "{:?}", reasons(&d));
}

/// Pages with only ruled lines say so as before, and the tables around them join up.
#[test]
fn an_empty_ruled_page_between_two_pages_still_says_it_gave_no_rows() {
    let rows: Vec<Vec<&str>> = AMOUNTS.iter().map(|a| vec!["stationery", *a]).collect();
    let heads: &[&str] = &["Details", "Amount"];
    let d = go(&[page(0, &[(heads, rows.clone())]), page(1, &[(&[], blank(4, 2))]), page(2, &[(heads, rows)])]);
    assert_eq!(d.tables.len(), 1);
    assert_eq!(d.tables[0].rows.len(), 16);
    let empty = open(&d, "cmp_page_empty");
    assert_eq!(empty.iter().map(|f| f.args["page"].as_str()).collect::<Vec<_>>(), ["2"]);
}

/// The evidence of numbers drawn as pictures: ink in the cells keeps the table and its flag.
#[test]
fn a_table_with_ink_and_no_text_is_kept_with_its_flag() {
    let mut rows = blank(6, 3);
    for r in &mut rows {
        r[1] = PICTURE;
    }
    let d = go(&[page(0, &[(&[], rows)])]);
    assert_eq!(d.tables.len(), 1);
    assert_eq!(d.tables[0].rows.len(), 6);
    assert!(d.tables[0].rows.iter().all(|r| r.cells.iter().all(|c| c.raw.is_empty())));
    assert_eq!(open(&d, "num_column_unread").len(), 1, "{:?}", reasons(&d));
    assert_ne!(d.summary.state, State::Consistent);

    // One mark: too little for the column flag, still evidence for the table.
    let mut rows = blank(6, 3);
    rows[2][0] = PICTURE;
    let d = go(&[page(0, &[(&[], rows)])]);
    assert_eq!(d.tables.len(), 1);
}

/// Printed headers over empty ruled rows: the words of the headers belong to the table.
#[test]
fn a_table_with_printed_headers_and_no_rows_is_kept() {
    let d = go(&[page(0, &[(&["Details", "Amount"], blank(4, 2))])]);
    assert_eq!(d.tables.len(), 1);
    assert_eq!(d.tables[0].columns[1].header.as_deref(), Some("Amount"));
}
