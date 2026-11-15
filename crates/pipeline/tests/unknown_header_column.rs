//! A money column under a header the app does not know, end to end on synthetic text-layer pages.
//! `role_from_header` says nothing about it, so `profile_role` decides from the column's text.

extern crate check_agreement;
extern crate check_balance;
extern crate check_completeness;
extern crate check_dates;
extern crate check_numbers;
extern crate check_serials;
extern crate check_totals;

use image::{GrayImage, Luma};
use model::{Document, Mode, Role, Severity, Source, SourceKind, TextChar};
use pipeline::{Options, PageData, convert};

const XS: [u32; 4] = [100, 400, 800, 1100];
const Y0: u32 = 100;
const RH: u32 = 50;
/// The header the app does not know, over the third column.
const UNKNOWN: &str = "Instalment";

/// What the third column of a row shows.
#[derive(Clone, Copy)]
enum Shown {
    /// In the text layer, and printed.
    Text(&'static str),
    /// Printed, with nothing in the text layer: a number drawn as a picture.
    Picture,
    Blank,
}
use Shown::{Blank, Picture, Text};

/// A ruled page: Date | Details | `UNKNOWN`.
fn page(third: &[Shown]) -> PageData {
    let rows = third.len() as u32 + 1;
    let mut img = GrayImage::from_pixel(1240, Y0 + rows * RH + 100, Luma([255]));
    for r in 0..=rows {
        for x in XS[0]..=XS[3] {
            for t in 0..2 {
                img.put_pixel(x, Y0 + r * RH + t, Luma([0]));
            }
        }
    }
    for &x in &XS {
        for y in Y0..=Y0 + rows * RH + 1 {
            for t in 0..2 {
                img.put_pixel(x + t, y, Luma([0]));
            }
        }
    }
    let mut chars = Vec::new();
    let mut put = |r: u32, c: usize, s: &str| {
        for (i, ch) in s.chars().enumerate() {
            chars.push(TextChar { ch, bbox: [(XS[c] + 20 + i as u32 * 10) as f32, (Y0 + r * RH + 15) as f32, 9.0, 18.0] });
        }
    };
    put(0, 0, "Date");
    put(0, 1, "Details");
    put(0, 2, UNKNOWN);
    for (i, shown) in third.iter().enumerate() {
        let r = i as u32 + 1;
        // Days above 12: nothing here is a question about the date order.
        put(r, 0, &format!("{}/01/2026", r + 12));
        // The date shows on the page too (Fast reads a layer's dates again).
        for x in XS[0] + 20..XS[0] + 120 {
            for y in Y0 + r * RH + 15..Y0 + r * RH + 33 {
                img.put_pixel(x, y, Luma([0]));
            }
        }
        put(r, 1, "stationery");
        match shown {
            Text(s) => {
                put(r, 2, s);
                // Printed too.
                for x in XS[2] + 20..XS[2] + 20 + 10 * s.chars().count() as u32 {
                    for y in Y0 + r * RH + 15..Y0 + r * RH + 33 {
                        img.put_pixel(x, y, Luma([0]));
                    }
                }
            }
            Picture => {
                for d in 0..5 {
                    for x in 0..8 {
                        for y in 0..20 {
                            img.put_pixel(XS[2] + 30 + d * 16 + x, Y0 + r * RH + 15 + y, Luma([0]));
                        }
                    }
                }
            }
            Blank => {}
        }
    }
    PageData { i: 0, dpi: 150, image: img, chars }
}

fn go(third: &[Shown]) -> Document {
    let source = Source { sha256: "0".repeat(64), kind: SourceKind::Text, pages: 1, locked: false, name: None };
    let d = convert(&[page(third)], &Options { mode: Mode::Fast, source }).0;
    assert_eq!(d.tables.len(), 1, "{d:#?}");
    assert_eq!(d.tables[0].columns.len(), 3, "{:#?}", d.tables[0].columns);
    d
}

fn role(d: &Document) -> Role {
    d.tables[0].columns[2].role
}

fn raws(d: &Document) -> Vec<String> {
    d.tables[0].rows.iter().map(|r| r.cells[2].raw.clone()).collect()
}

/// Open flags, but `pipe_second_missing`: this binary links no number reader, so Fast says it
/// could not read the layer's dates again (`dates_are_read_again_or_said_not_to_be`).
fn open(d: &Document) -> Vec<&str> {
    d.flags.iter().filter(|f| f.is_open() && f.reason != "pipe_second_missing").map(|f| f.reason.as_str()).collect()
}

/// No total or balance reconciles a date: Fast reads a text layer's dates again, and with no number
/// reader it says so instead of trusting the layer silently.
#[test]
fn dates_are_read_again_or_said_not_to_be() {
    let d = go(&["1,250.00", "75.50", "300.00", "1,000.00", "20.25", "9.99"].map(Text));
    let missing: Vec<&model::Flag> = d.flags.iter().filter(|f| f.is_open() && f.reason == "pipe_second_missing").collect();
    assert_eq!(missing.len(), 1, "{:#?}", d.flags);
    assert_eq!(missing[0].severity, Severity::Warn);
    assert!(d.flags.iter().all(|f| f.reason != "pipe_text_unseen"), "the dates show on the page");
}

/// The reported gap, where it is real: numbers drawn as pictures leave the column with no text, so
/// it reads as an empty `Other` column, and a whole column of money was gone with no open flag.
#[test]
fn a_column_of_numbers_drawn_as_pictures_is_not_lost_silently() {
    let d = go(&[Picture; 6]);
    assert_eq!(role(&d), Role::Other, "the app still does not know what this column is");
    assert_eq!(raws(&d), vec![""; 6], "nothing is invented");
    assert_eq!(open(&d), ["num_column_unread"], "one for the column, none per cell");
    let f = d.flags.iter().find(|f| f.reason == "num_column_unread").unwrap();
    assert_eq!(f.severity, Severity::Warn);
    assert_eq!(f.cell.as_deref(), Some("t0"), "on the table, like the other column flags");
    assert_eq!(f.args.get("col"), Some(&d.tables[0].columns[2].key));
    assert_eq!(f.args.get("column").map(String::as_str), Some(UNKNOWN));
    assert_eq!((f.args["ink"].as_str(), f.args["total"].as_str()), ("6", "6"));
    assert_ne!(d.summary.state, model::State::Consistent);
}

/// The other silent route: a currency the amount parser does not take makes the column text, and
/// no money check looks at text.
#[test]
fn amounts_with_a_currency_word_in_a_text_column_are_not_left_unchecked() {
    let shown = ["1,250.00 JOD", "75.50 JOD", "300.00 JOD", "1,000.00 JOD", "20.25 JOD", "9.99 JOD"].map(Text);
    let d = go(&shown);
    assert_eq!(role(&d), Role::Details, "the role stays: a check never changes it");
    assert_eq!(raws(&d)[0], "1,250.00 JOD", "the value stays");
    assert_eq!(open(&d), ["num_column_unchecked"], "one for the column, none per cell");
    let f = d.flags.iter().find(|f| f.reason == "num_column_unchecked").unwrap();
    assert_eq!(f.severity, Severity::Warn);
    assert_eq!((f.args["shaped"].as_str(), f.args["filled"].as_str()), ("6", "6"));
}

/// An unknown header alone loses nothing: plain amounts are profiled as money and checked as money.
#[test]
fn plain_amounts_under_an_unknown_header_are_checked_as_money() {
    let d = go(&["1,250.00", "75.50", "300.00", "1,000.00", "20.25", "9.99"].map(Text));
    assert_eq!(role(&d), Role::Amount);
    assert!(open(&d).is_empty(), "{:?}", open(&d));
    let d = go(&["1,250.00", "75.50", "35.13.", "1,000.00", "20.25", "9.99"].map(Text));
    assert_eq!(role(&d), Role::Amount);
    assert_eq!(open(&d), ["num_unparsed"]);
}

/// Whole amounts with no separators read as serials: the wrong kind of flag, but never silent.
#[test]
fn whole_amounts_read_as_serials_are_flagged_by_the_serial_check() {
    let d = go(&["25000", "1500", "2500", "75000", "3000", "12000"].map(Text));
    assert_eq!(role(&d), Role::Serial);
    let got = open(&d);
    assert!(!got.is_empty() && got.iter().all(|r| r.starts_with("ser_")), "{got:?}");
}

#[test]
fn columns_that_hold_no_money_get_no_new_flag() {
    let none = |d: &Document| {
        let got = open(d);
        assert!(got.is_empty(), "{got:?}");
    };
    // Nothing printed at all: a ruled column left empty.
    let d = go(&[Blank; 6]);
    assert_eq!(role(&d), Role::Other);
    assert!(d.tables[0].rows.iter().all(|r| r.cells[2].reads.is_empty()));
    none(&d);
    // One mark in an empty column: a stamp or a tick says nothing about the column.
    let d = go(&[Blank, Blank, Picture, Blank, Blank, Blank]);
    assert_eq!(role(&d), Role::Other);
    none(&d);
    // Serial numbers.
    let d = go(&["1", "2", "3", "4", "5", "6"].map(Text));
    assert_eq!(role(&d), Role::Serial);
    none(&d);
    // Reference codes, phone numbers, percentages and quantities with a unit.
    for shown in [
        ["INV-00123", "INV-00124", "INV-00131", "INV-00140", "INV-00152", "INV-00160"],
        ["TRX 44512", "TRX 44890", "TRX 45021", "TRX 45500", "TRX 46012", "TRX 46733"],
        ["AB12/2026", "AC88/2026", "AD03/2026", "AF41/2026", "AG19/2026", "AK77/2026"],
        ["5.00%", "7.50%", "10.00%", "2.25%", "1.00%", "15.00%"],
        ["2.50 kg", "1.75 kg", "10.00 kg", "3.25 kg", "4.00 kg", "6.50 kg"],
    ] {
        let d = go(&shown.map(Text));
        assert_eq!(role(&d), Role::Details, "{shown:?}");
        none(&d);
    }
}
