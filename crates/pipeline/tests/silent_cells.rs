//! A cell that comes back blank must have an open flag when there is evidence that something was
//! there: ink, a reader that was given the cell and returned nothing, a balance that moved, or a
//! printed money header with nothing under it. A blank with no such evidence stays silent: a blank
//! in a sparse column is normal, and flagging it buried reviewers. End to end on synthetic pages,
//! with fake readers so each case is exact and needs no models.

extern crate check_agreement;
extern crate check_balance;
extern crate check_completeness;
extern crate check_dates;
extern crate check_numbers;
extern crate check_serials;
extern crate check_totals;

use std::sync::Mutex;

use image::{GrayImage, Luma};
use linkme::distributed_slice;
use model::{Document, ENGINES, Engine, Hints, Mode, PageInput, Placement, Read, ReadSink, Severity, Slot, Source, SourceKind, State, TextChar};
use pipeline::{Options, PageData, convert};

const X0: u32 = 100;
const COL: u32 = 260;
const Y0: u32 = 100;
const RH: u32 = 60;

/// What a cell of the page shows.
#[derive(Clone, Copy, PartialEq)]
enum Shown {
    /// Printed, and in the text layer or read by the readers.
    T(&'static str),
    /// Printed in black, with no text in the layer: the readers return nothing for it.
    Ink,
    /// Printed so faintly that the page's ink test finds nothing.
    Faint,
    Blank,
}
use Shown::{Blank, Faint, Ink, T};

/// The cells the fake readers answer from: rows of text, the header first.
static PAGE: Mutex<Vec<Vec<String>>> = Mutex::new(Vec::new());
/// The cases share the fake readers: one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

struct Fake {
    id: &'static str,
    slot: Slot,
}

impl Engine for Fake {
    fn id(&self) -> &'static str {
        self.id
    }
    fn placement(&self) -> Placement {
        Placement::Worker
    }
    fn slot(&self) -> Slot {
        self.slot
    }
    fn available(&self) -> bool {
        true
    }
    fn read(&self, page: &PageInput<'_>, _: &Hints, out: &mut dyn ReadSink) -> Result<(), String> {
        let rows = PAGE.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for j in page.cells {
            let r = (j.bbox[1] + j.bbox[3] / 2).saturating_sub(Y0) / RH;
            let c = (j.bbox[0] + j.bbox[2] / 2).saturating_sub(X0) / COL;
            let text = rows.get(r as usize).and_then(|x| x.get(c as usize)).cloned().unwrap_or_default();
            // Indic readers on Western glyphs: noise, so the page is Western.
            let raw = match self.slot {
                Slot::IndicA if !text.is_empty() => "٥".to_string(),
                Slot::IndicB if !text.is_empty() => "٨".to_string(),
                _ => text,
            };
            out.push(j.idx, Read { reader: self.id.into(), raw, p_min: 0.99, alts: vec![] });
        }
        Ok(())
    }
}

#[distributed_slice(ENGINES)]
static TX: &dyn Engine = &Fake { id: "fake-text", slot: Slot::Text };
#[distributed_slice(ENGINES)]
static NA: &dyn Engine = &Fake { id: "fake-num-a", slot: Slot::NumA };
#[distributed_slice(ENGINES)]
static NB: &dyn Engine = &Fake { id: "fake-num-b", slot: Slot::NumB };
#[distributed_slice(ENGINES)]
static IA: &dyn Engine = &Fake { id: "fake-indic-a", slot: Slot::IndicA };
#[distributed_slice(ENGINES)]
static IB: &dyn Engine = &Fake { id: "fake-indic-b", slot: Slot::IndicB };

fn rect(img: &mut GrayImage, x0: u32, y0: u32, w: u32, h: u32, level: u8) {
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            img.put_pixel(x, y, Luma([level]));
        }
    }
}

/// A ruled page. The text layer has every `T` when `layer`, and nothing on a scan.
fn page(headers: &[&'static str], rows: &[Vec<Shown>], layer: bool) -> PageData {
    let (cols, lines) = (headers.len() as u32, rows.len() as u32 + 1);
    let mut img = GrayImage::from_pixel(X0 * 2 + cols * COL + 5, Y0 * 2 + lines * RH + 5, Luma([255]));
    for r in 0..=lines {
        rect(&mut img, X0, Y0 + r * RH, cols * COL + 5, 5, 0);
    }
    for c in 0..=cols {
        rect(&mut img, X0 + c * COL, Y0, 5, lines * RH + 5, 0);
    }
    let mut chars = Vec::new();
    let mut truth: Vec<Vec<String>> = vec![headers.iter().map(|h| h.to_string()).collect()];
    let all = std::iter::once(headers.iter().map(|h| T(*h)).collect::<Vec<_>>()).chain(rows.iter().cloned());
    for (r, row) in all.enumerate() {
        let y = Y0 + r as u32 * RH;
        for (c, shown) in row.iter().enumerate() {
            let x = X0 + c as u32 * COL;
            match shown {
                T(s) => {
                    rect(&mut img, x + 40, y + 20, 120, 22, 0);
                    if layer {
                        for (i, ch) in s.chars().enumerate() {
                            chars.push(TextChar { ch, bbox: [(x + 20 + i as u32 * 12) as f32, (y + 20) as f32, 10.0, 18.0] });
                        }
                    }
                }
                Ink => rect(&mut img, x + 40, y + 20, 120, 22, 0),
                Faint => rect(&mut img, x + 40, y + 20, 120, 22, 225),
                Blank => {}
            }
        }
        if r > 0 {
            truth.push(row.iter().map(|s| if let T(t) = s { t.to_string() } else { String::new() }).collect());
        }
    }
    *PAGE.lock().unwrap_or_else(|e| e.into_inner()) = truth;
    PageData { i: 0, dpi: 300, image: img, chars }
}

fn convert_page(p: PageData, kind: SourceKind) -> Document {
    let source = Source { sha256: "0".repeat(64), kind, pages: 1, locked: false, name: None };
    let d = convert(&[p], &Options { mode: Mode::Fast, source }).0;
    assert_eq!(d.tables.len(), 1, "{d:#?}");
    d
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

fn layer(headers: &[&'static str], rows: &[Vec<Shown>]) -> Document {
    convert_page(page(headers, rows, true), SourceKind::Text)
}

fn scan(headers: &[&'static str], rows: &[Vec<Shown>]) -> Document {
    convert_page(page(headers, rows, false), SourceKind::Scan)
}

fn open(d: &Document) -> Vec<(String, String)> {
    let mut v: Vec<_> = d.flags.iter().filter(|f| f.is_open()).map(|f| (f.reason.clone(), f.cell.clone().unwrap_or_default())).collect();
    v.sort();
    v
}

fn only(reason: &str, cell: &str) -> Vec<(String, String)> {
    vec![(reason.to_string(), cell.to_string())]
}

fn flag<'a>(d: &'a Document, reason: &str) -> &'a model::Flag {
    d.flags.iter().find(|f| f.reason == reason).unwrap_or_else(|| panic!("{reason}: {:?}", open(d)))
}

const STATEMENT: [&str; 4] = ["Date", "Details", "Amount", "Balance"];

/// A statement that reconciles: an opening balance, and amounts that add up to every balance.
fn statement(edit: impl Fn(usize, &mut Vec<Shown>)) -> Vec<Vec<Shown>> {
    let lines =
        [("13/01/2026", "rent", "100.00", "1,100.00"), ("14/01/2026", "salary", "200.00", "1,300.00"), ("15/01/2026", "stationery", "50.00", "1,350.00")];
    let mut rows = vec![vec![Blank, T("Opening balance"), Blank, T("1,000.00")]];
    for (i, (a, b, c, e)) in lines.iter().enumerate() {
        let mut row = vec![T(a), T(b), T(c), T(e)];
        edit(i, &mut row);
        rows.push(row);
    }
    rows
}

#[test]
fn a_statement_with_nothing_lost_reads_as_consistent() {
    let _g = lock();
    for d in [layer(&STATEMENT, &statement(|_, _| {})), scan(&STATEMENT, &statement(|_, _| {}))] {
        assert_eq!(open(&d), vec![], "the page the other cases change");
        assert_eq!(d.summary.state, State::Consistent);
    }
}

// ------------------------------------------------------------------ 1: pictured date or details

#[test]
fn a_date_drawn_as_a_picture_on_a_text_layer_page_is_flagged() {
    let _g = lock();
    let d = layer(
        &STATEMENT,
        &statement(|i, r| {
            if i == 1 {
                r[0] = Ink;
            }
        }),
    );
    assert_eq!(open(&d), only("num_cell_unread", "t0/r2/date"));
    assert_eq!(flag(&d, "num_cell_unread").severity, Severity::Error, "a date is a number");
    assert_ne!(d.summary.state, State::Consistent);
    assert_eq!(d.tables[0].rows[2].cells[0].raw, "", "nothing is invented");
}

#[test]
fn details_drawn_as_a_picture_on_a_text_layer_page_are_flagged() {
    let _g = lock();
    let d = layer(
        &STATEMENT,
        &statement(|i, r| {
            if i == 1 {
                r[1] = Ink;
            }
        }),
    );
    assert_eq!(open(&d), only("num_cell_unread", "t0/r2/details"));
    assert_eq!(flag(&d, "num_cell_unread").severity, Severity::Warn, "text cannot change a number");
    assert_ne!(d.summary.state, State::Consistent);
}

#[test]
fn a_whole_column_drawn_as_pictures_is_one_flag() {
    let _g = lock();
    let d = layer(&STATEMENT, &statement(|_, r| r[0] = Ink));
    assert_eq!(open(&d), only("num_column_ink", "t0"));
    let f = flag(&d, "num_column_ink");
    assert_eq!((f.args["col"].as_str(), f.args["column"].as_str(), f.args["ink"].as_str()), ("date", "Date", "3"));

    let d = layer(&STATEMENT, &statement(|_, r| r[1] = Ink));
    assert_eq!(open(&d), only("num_column_ink", "t0"), "the opening row is not a data row, and the app knows this column's type");
}

#[test]
fn a_date_the_readers_return_nothing_for_on_a_scan_is_flagged() {
    let _g = lock();
    let d = scan(
        &STATEMENT,
        &statement(|i, r| {
            if i == 1 {
                r[0] = Ink;
            }
        }),
    );
    assert_eq!(open(&d), only("num_cell_unread", "t0/r2/date"));
}

#[test]
fn a_blank_date_or_details_cell_with_no_ink_stays_silent() {
    let _g = lock();
    let rows = statement(|i, r| {
        if i == 1 {
            r[0] = Blank;
            r[1] = Blank;
        }
    });
    for d in [layer(&STATEMENT, &rows), scan(&STATEMENT, &rows)] {
        assert_eq!(open(&d), vec![]);
        assert!(d.tables[0].rows[2].cells[0].reads.is_empty());
    }
}

// ------------------------------------------------------------------ 2: Amount in a Balance table

#[test]
fn an_amount_the_readers_return_nothing_for_on_a_scan_is_flagged() {
    let _g = lock();
    let d = scan(
        &STATEMENT,
        &statement(|i, r| {
            if i == 1 {
                r[2] = Ink;
            }
        }),
    );
    assert_eq!(open(&d), only("num_empty", "t0/r2/amount"));
    assert_ne!(d.summary.state, State::Consistent);
}

#[test]
fn a_lost_amount_with_no_ink_is_caught_by_the_balance_moving() {
    let _g = lock();
    let rows = statement(|i, r| {
        if i == 1 {
            r[2] = Blank;
        }
    });
    let faint = statement(|i, r| {
        if i == 1 {
            r[2] = Faint;
        }
    });
    for d in [scan(&STATEMENT, &rows), layer(&STATEMENT, &rows), scan(&STATEMENT, &faint), layer(&STATEMENT, &faint)] {
        assert!(d.tables[0].rows[2].cells[2].reads.is_empty(), "the ink test finds nothing");
        assert_eq!(open(&d), only("bal_amount_blank", "t0/r2/amount"));
        let f = flag(&d, "bal_amount_blank");
        assert_eq!((f.args["prev"].as_str(), f.args["got"].as_str()), ("1100.00", "1300.00"));
        assert_ne!(d.summary.state, State::Consistent);
    }
}

#[test]
fn a_blank_amount_where_the_balance_did_not_move_stays_silent() {
    let _g = lock();
    let rows = statement(|i, r| match i {
        1 => {
            r[2] = Blank;
            r[3] = T("1,100.00");
        }
        2 => r[3] = T("1,150.00"),
        _ => {}
    });
    for d in [scan(&STATEMENT, &rows), layer(&STATEMENT, &rows)] {
        assert_eq!(open(&d), vec![]);
    }
}

#[test]
fn a_whole_amount_column_lost_in_a_balance_table_is_one_flag() {
    let _g = lock();
    let rows = statement(|_, r| r[2] = Faint);
    for d in [scan(&STATEMENT, &rows), layer(&STATEMENT, &rows)] {
        assert_eq!(open(&d), only("bal_amount_column_blank", "t0"));
        assert_eq!(flag(&d, "bal_amount_column_blank").args["rows"], "3");
    }
    let d = layer(&STATEMENT, &statement(|_, r| r[2] = Ink));
    assert_eq!(open(&d), only("num_column_ink", "t0"), "ink says it first, and only once");
}

// ------------------------------------------------------------------ 3: Debit and Credit

const LEDGER: [&str; 4] = ["Date", "Details", "Debit", "Credit"];

/// No running balance: each line has its number on one side, the other side truly blank.
fn ledger(edit: impl Fn(usize, &mut Vec<Shown>)) -> Vec<Vec<Shown>> {
    let lines = [
        ("13/01/2026", "rent", T("100.00"), Blank),
        ("14/01/2026", "salary", Blank, T("200.00")),
        ("15/01/2026", "stationery", T("50.00"), Blank),
        ("16/01/2026", "refund", Blank, T("25.00")),
        ("17/01/2026", "transfer", T("75.00"), Blank),
    ];
    let mut rows = Vec::new();
    for (i, (a, b, dr, cr)) in lines.iter().enumerate() {
        let mut row = vec![T(a), T(b), *dr, *cr];
        edit(i, &mut row);
        rows.push(row);
    }
    rows
}

#[test]
fn a_sparse_debit_and_credit_ledger_gets_no_flag() {
    let _g = lock();
    for d in [layer(&LEDGER, &ledger(|_, _| {})), scan(&LEDGER, &ledger(|_, _| {}))] {
        assert_eq!(open(&d), vec![], "a blank on one side is normal");
    }
}

#[test]
fn a_debit_the_readers_return_nothing_for_is_flagged() {
    let _g = lock();
    let d = scan(
        &LEDGER,
        &ledger(|i, r| {
            if i == 2 {
                r[2] = Ink;
            }
        }),
    );
    assert_eq!(open(&d), only("num_empty", "t0/r2/debit"));
    assert_ne!(d.summary.state, State::Consistent);
}

#[test]
fn a_dated_row_with_no_money_on_either_side_is_flagged() {
    let _g = lock();
    let rows = ledger(|i, r| {
        if i == 2 {
            r[2] = Faint;
        }
    });
    for d in [scan(&LEDGER, &rows), layer(&LEDGER, &rows)] {
        assert!(d.tables[0].rows[2].cells[2].reads.is_empty(), "the ink test finds nothing");
        assert_eq!(open(&d), only("num_row_no_amount", "t0/r2/debit"));
        assert_eq!(flag(&d, "num_row_no_amount").severity, Severity::Warn);
    }
}

/// A description running over a second ruled line has no date and no money of its own.
#[test]
fn a_continuation_line_with_no_date_stays_silent() {
    let _g = lock();
    let mut rows = ledger(|_, _| {});
    rows.insert(2, vec![Blank, T("second line"), Blank, Blank]);
    for d in [scan(&LEDGER, &rows), layer(&LEDGER, &rows)] {
        assert_eq!(open(&d), vec![]);
    }
}

#[test]
fn a_whole_side_blank_under_its_printed_header_is_one_flag() {
    let _g = lock();
    let rows: Vec<Vec<Shown>> = ledger(|i, r| {
        r[3] = Blank;
        if i % 2 == 1 {
            r[2] = T("10.00");
        }
    });
    for d in [scan(&LEDGER, &rows), layer(&LEDGER, &rows)] {
        assert_eq!(open(&d), only("num_column_blank", "t0"));
        let f = flag(&d, "num_column_blank");
        assert_eq!((f.args["col"].as_str(), f.args["column"].as_str(), f.args["total"].as_str()), ("credit", "Credit", "5"));
    }
}

#[test]
fn a_whole_side_drawn_as_pictures_is_one_flag() {
    let _g = lock();
    let rows: Vec<Vec<Shown>> = ledger(|_, r| {
        r[2] = T("10.00");
        r[3] = Ink;
    });
    for d in [scan(&LEDGER, &rows), layer(&LEDGER, &rows)] {
        assert_eq!(open(&d), only("num_column_ink", "t0"));
        assert_eq!(flag(&d, "num_column_ink").args["col"], "credit");
    }
}

/// With a running balance a lost debit breaks the chain already; a blank one is left alone.
#[test]
fn a_running_balance_keeps_debit_and_credit_quiet() {
    let _g = lock();
    let headers = ["Date", "Details", "Debit", "Credit", "Balance"];
    let opening = vec![Blank, T("Opening balance"), Blank, Blank, T("1,000.00")];
    let line = |date, dr, cr, bal| vec![T(date), T("rent"), dr, cr, T(bal)];
    let fine = vec![
        opening.clone(),
        line("13/01/2026", T("100.00"), Blank, "900.00"),
        line("14/01/2026", Blank, T("200.00"), "1,100.00"),
        line("15/01/2026", T("50.00"), Blank, "1,050.00"),
    ];
    assert_eq!(open(&scan(&headers, &fine)), vec![]);
    let lost = vec![
        opening,
        line("13/01/2026", T("100.00"), Blank, "900.00"),
        line("14/01/2026", Blank, Faint, "1,100.00"),
        line("15/01/2026", T("50.00"), Blank, "1,050.00"),
    ];
    assert_eq!(open(&scan(&headers, &lost)), only("bal_row", "t0/r2/balance"));
}
