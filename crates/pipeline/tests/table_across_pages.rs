//! One table over several pages with no header the app knows, end to end on synthetic text-layer
//! pages: grid from pixels, text from the layer, every check that looks at totals linked in.
//!
//! The per-page profile gives the same column different roles on different pages. Those pages must
//! become one table with one role per column, so that the printed total is held against all of its
//! rows. And tables that only look alike must stay apart: a wrong merge is worse than none.

extern crate check_agreement;
extern crate check_balance;
extern crate check_columns;
extern crate check_completeness;
extern crate check_dates;
extern crate check_numbers;
extern crate check_serials;
extern crate check_subtotals;
extern crate check_totals;

use image::{GrayImage, Luma};
use model::{Document, Mode, Role, RowKind, Severity, Source, SourceKind, State, TextChar};
use pipeline::{Options, PageData, Stream, convert};

const Y0: u32 = 100;
const RH: u32 = 50;
const SERIAL: usize = 0;
const A: usize = 2;
const B: usize = 3;
const C: usize = 4;
/// Column edges, left to right. A table with no header reads right to left, so the first logical
/// column (the serial) is the rightmost.
const XS: [u32; 6] = [100, 300, 500, 700, 1000, 1100];

type Rows = Vec<Vec<String>>;

fn row(cells: &[&str]) -> Vec<String> {
    cells.iter().map(|s| s.to_string()).collect()
}

/// A ruled text-layer page. `rows` are in logical order; `rtl` is how the page lays them out.
fn sheet_dir(i: u32, xs: &[u32], rows: &Rows, rtl: bool) -> PageData {
    let n = xs.len() - 1;
    let right = *xs.last().unwrap();
    let count = rows.len() as u32;
    let mut img = GrayImage::from_pixel(right + 140, Y0 + count * RH + 100, Luma([255]));
    for r in 0..=count {
        for x in xs[0]..=right {
            for t in 0..2 {
                img.put_pixel(x, Y0 + r * RH + t, Luma([0]));
            }
        }
    }
    for &x in xs {
        for y in Y0..=Y0 + count * RH + 1 {
            for t in 0..2 {
                img.put_pixel(x + t, y, Luma([0]));
            }
        }
    }
    let mut chars = Vec::new();
    for (r, cells) in rows.iter().enumerate() {
        assert_eq!(cells.len(), n, "a fixture row with the wrong number of cells");
        for (c, text) in cells.iter().enumerate() {
            let visual = if rtl { n - 1 - c } else { c };
            for (k, ch) in text.chars().enumerate() {
                chars.push(TextChar { ch, bbox: [(xs[visual] + 8 + k as u32 * 7) as f32, (Y0 + r as u32 * RH + 15) as f32, 6.0, 18.0] });
            }
        }
    }
    PageData { i, dpi: 150, image: img, chars }
}

fn sheet(i: u32, xs: &[u32], rows: &Rows) -> PageData {
    sheet_dir(i, xs, rows, true)
}

fn opts(pages: usize) -> Options {
    Options {
        mode: Mode::Fast,
        source: Source { sha256: "0".repeat(64), kind: SourceKind::Text, pages: pages as u32, locked: false, name: Some("t.pdf".into()) },
    }
}

fn go(pages: &[PageData]) -> Document {
    convert(pages, &opts(pages.len())).0
}

fn reasons(d: &Document) -> Vec<&str> {
    d.flags.iter().filter(|f| f.is_open()).map(|f| f.reason.as_str()).collect()
}

fn count(d: &Document, reason: &str) -> usize {
    d.flags.iter().filter(|f| f.is_open() && f.reason == reason).count()
}

fn roles(d: &Document) -> Vec<Role> {
    d.tables[0].columns.iter().map(|c| c.role).collect()
}

/// Whole units and hundredths, as a statement prints them: "1,234.50".
fn show(cents: i64) -> String {
    let (whole, frac) = (cents / 100, cents % 100);
    let digits = whole.to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    format!("{out}.{frac:02}")
}

/// Three pages, four rows each, then the only total, on the last page, summing all of them:
/// serial | details | a | b | c. On page 1 column b holds whole numbers below 100,000, so that
/// page profiles it as a serial and the others as an amount.
fn ledger_pages() -> Vec<Rows> {
    let (mut a_sum, mut b_sum, mut c_sum) = (0i64, 0i64, 0i64);
    let mut pages: Vec<Rows> = Vec::new();
    let mut serial = 0;
    for p in 0..3 {
        let mut rows = Rows::new();
        for r in 0..4i64 {
            serial += 1;
            let a = 10_000 + 2_550 * serial + 25 * r;
            let b = if p == 0 { (1_500 + 1_000 * r) * 100 } else { 3_000 + 75 * serial };
            let c = 70_000 - 1_125 * serial;
            (a_sum, b_sum, c_sum) = (a_sum + a, b_sum + b, c_sum + c);
            let shown_b = if p == 0 { (b / 100).to_string() } else { show(b) };
            rows.push(vec![serial.to_string(), format!("Synthetic rent {serial}"), show(a), shown_b, show(c)]);
        }
        pages.push(rows);
    }
    pages[2].push(row(&["", "Total", &show(a_sum), &show(b_sum), &show(c_sum)]));
    pages
}

fn ledger() -> Vec<PageData> {
    ledger_pages().iter().enumerate().map(|(i, r)| sheet(i as u32, &XS, r)).collect()
}

#[test]
fn the_fixture_gives_one_column_different_roles_on_different_pages() {
    for (i, want) in [(0, Role::Serial), (1, Role::Amount), (2, Role::Amount)] {
        let d = go(&[sheet(0, &XS, &ledger_pages()[i])]);
        assert_eq!(roles(&d)[B], want, "page {} alone", i + 1);
    }
}

/// The report itself: a printed total held against the last page only raised `sub_mismatch`.
#[test]
fn a_total_after_a_table_over_three_pages_reconciles_with_all_of_its_rows() {
    let d = go(&ledger());
    assert_eq!(d.tables.len(), 1, "{:?}", reasons(&d));
    let t = &d.tables[0];
    assert_eq!(roles(&d), [Role::Serial, Role::Details, Role::Amount, Role::Amount, Role::Amount]);
    assert_eq!(t.rows.iter().filter(|r| r.kind == RowKind::Data).count(), 12);
    assert_eq!(t.rows.last().unwrap().kind, RowKind::Subtotal);
    assert_eq!(t.shape, model::Shape::TotalsOnly);
    assert_eq!(count(&d, "sub_mismatch"), 0, "{:#?}", d.flags);
    assert_eq!(d.summary.state, State::Consistent, "{:?}", reasons(&d));
    // The cells of the page that called it a serial are money now, not text or a whole number.
    assert!(matches!(t.rows[0].cells[B].value, Some(model::Value::Money { .. })), "{:?}", t.rows[0].cells[B]);
}

/// A fix that only hid the flag would fail here: one wrong digit anywhere still shows.
#[test]
fn a_wrong_number_in_the_merged_table_is_still_a_mismatch() {
    // (page, row, column): the first money column, another, and the page with the other role.
    for (p, r, c, wrong) in [(1, 2, A, "999.00"), (1, 2, B, "999.00"), (0, 1, B, "9999"), (2, 3, C, "1.00"), (2, 4, B, "9.00")] {
        let mut pages = ledger_pages();
        pages[p][r][c] = wrong.to_string();
        let d = go(&pages.iter().enumerate().map(|(i, r)| sheet(i as u32, &XS, r)).collect::<Vec<_>>());
        assert_eq!(d.tables.len(), 1);
        assert!(count(&d, "sub_mismatch") >= 1, "page {p} row {r} column {c}: {:?}", reasons(&d));
        assert_ne!(d.summary.state, State::Consistent, "page {p} row {r} column {c}");
        // The state follows the column of the printed total; the others have their open error.
        if c == A {
            assert_eq!(d.summary.state, State::Mismatch, "page {p} row {r}");
            assert_eq!(count(&d, "tot_mismatch"), 1);
        }
    }
}

/// The evidence of the report: per column, the roles of the ten pages, and one total.
const PATTERN: [&str; 16] = [
    "ssssssssss",
    "dddddddddd",
    "aaaaaaaaaa",
    "asssssssss",
    "dddddddddd",
    "aaaaaaaaaa",
    "dddddddddd",
    "daaaaaaaaa",
    "aaaaaaaaaa",
    "daaaaaaoaa",
    "doaooooaoa",
    "aaaaaaaaaa",
    "aaaaaaaaaa",
    "aaaaoaooaa",
    "dooooooooa",
    "aaaaaaaaaa",
];

const WORDS: [&str; 6] = ["Synthetic", "Field", "Note", "Rent", "Item", "Part"];

/// Ten pages of twelve rows whose columns profile as `PATTERN` says. A `d` on page 1 of a money column
/// is what a printed heading the app does not know does to a mostly blank column: one word and one
/// number, so not more than half of it parses.
fn pattern_pages(wrong: Option<(usize, usize, &str)>) -> Vec<Rows> {
    // Twelve rows, so that one word in a column of whole numbers still profiles it as a serial.
    const ROWS: usize = 12;
    let mut sums = [0i64; 16];
    let mut pages: Vec<Rows> = Vec::new();
    let mut serial = 0;
    for p in 0..10 {
        let mut rows = Rows::new();
        if p == 0 {
            rows.push((0..16).map(|c| format!("{}{c}", WORDS[c % WORDS.len()])).collect());
        }
        for r in 0..ROWS {
            serial += 1;
            let mut cells = vec![String::new(); 16];
            for (c, roles) in PATTERN.iter().enumerate() {
                let role = roles.as_bytes()[p] as char;
                let whole_page_money = c != 3 && (role == 'a' || (p == 0 && matches!(c, 7 | 9 | 10 | 14) && r == 0));
                // Column 14 has its only number before the total on page 1.
                let skip_money = c == 14 && p != 0;
                cells[c] = match role {
                    's' if c == 0 => serial.to_string(),
                    's' => (1_000 + 37 * serial).to_string(),
                    'd' if !matches!(c, 7 | 9 | 10 | 14) => format!("{} {r}", WORDS[(c + r) % WORDS.len()]),
                    // Enough decimals for one page to call it money, too few for all pages to.
                    'a' if c == 3 && r < 4 => format!("{}.50", 200_000 + r),
                    'a' if c == 3 => (1_000 + 37 * serial).to_string(),
                    _ if whole_page_money && !skip_money => {
                        let v = 10_000 + 125 * (c as i64 + 1) + 310 * serial as i64;
                        sums[c] += v;
                        show(v)
                    }
                    _ => String::new(),
                };
            }
            rows.push(cells);
        }
        pages.push(rows);
    }
    // Printed in every money column, none in the serial-like column 3.
    let mut total = vec![String::new(); 16];
    total[1] = "Total".into();
    for c in [2, 5, 7, 8, 9, 10, 11, 12, 13, 14, 15] {
        total[c] = show(sums[c]);
    }
    pages[9].push(total);
    if let Some((row, col, text)) = wrong {
        pages[4][row][col] = text.to_string();
    }
    pages
}

fn wide_edges() -> Vec<u32> {
    (0..=16).map(|c| 60 + c * 110).collect()
}

fn pattern_doc(wrong: Option<(usize, usize, &str)>) -> Document {
    let xs = wide_edges();
    go(&pattern_pages(wrong).iter().enumerate().map(|(i, r)| sheet(i as u32, &xs, r)).collect::<Vec<_>>())
}

#[test]
fn the_reported_shape_is_one_table_and_every_money_column_reconciles() {
    let d = pattern_doc(None);
    assert_eq!(d.tables.len(), 1, "{:?}", reasons(&d));
    let t = &d.tables[0];
    assert_eq!(t.columns.len(), 16);
    let money: Vec<usize> = (0..16).filter(|&c| t.columns[c].role.is_money()).collect();
    assert_eq!(money, [2, 5, 7, 8, 9, 10, 11, 12, 13, 14, 15], "{:?}", roles(&d));
    assert_eq!(count(&d, "sub_mismatch"), 0, "{:?}", reasons(&d));
    // The printed heading is a header now, not a row of text in money columns.
    assert_eq!(t.columns[7].header.as_deref(), Some("Field7"));
    assert_eq!(count(&d, "num_unparsed"), 0, "{:?}", reasons(&d));
    assert!(t.rows.iter().all(|r| r.cells[0].raw != "Synthetic0"));
    // Page 1's number in the column it called text is in the sum now.
    let first = t.rows.iter().find(|r| r.page == 0).unwrap();
    assert!(matches!(first.cells[14].value, Some(model::Value::Money { .. })), "{:?}", first.cells[14]);
}

#[test]
fn the_reported_shape_with_a_wrong_number_is_a_mismatch_in_that_column_only() {
    let d = pattern_doc(Some((2, 8, "999,999.99")));
    assert_eq!(d.tables.len(), 1);
    let f: Vec<_> = d.flags.iter().filter(|f| f.reason == "sub_mismatch").collect();
    assert_eq!(f.len(), 1, "{:?}", reasons(&d));
    assert_eq!(f[0].cell_ref().unwrap().col, d.tables[0].columns[8].key);
    assert_eq!(f[0].severity, Severity::Error);
    assert_ne!(d.summary.state, State::Consistent);
    // In the column of the printed total the state itself says so.
    let wrong_first = pattern_doc(Some((2, 2, "999,999.99")));
    assert_eq!(wrong_first.flags.iter().filter(|f| f.reason == "sub_mismatch").count(), 1);
    assert_eq!(wrong_first.summary.state, State::Mismatch);
}

/// Column 3 is a serial on nine pages and money on one. It stays a serial, by the count of its
/// cells, and the page that said otherwise is said out loud.
#[test]
fn a_column_money_on_one_page_and_something_else_overall_keeps_a_flag() {
    let d = pattern_doc(None);
    assert_eq!(roles(&d)[3], Role::Serial);
    let f: Vec<_> = d.flags.iter().filter(|f| f.reason == "pipe_column_mixed").collect();
    assert_eq!(f.len(), 1, "{:?}", reasons(&d));
    assert_eq!(f[0].severity, Severity::Warn);
    assert!(f[0].is_open());
    assert_eq!(f[0].args.get("col"), Some(&d.tables[0].columns[3].key));
    assert_eq!(f[0].args.get("pages").map(String::as_str), Some("1"));
    assert_eq!(f[0].crop_ref.as_ref().map(|c| c.page), Some(0));
    for lang in [model::Lang::Ar, model::Lang::En] {
        let text = model::reason_text(&f[0].reason, &f[0].args, lang);
        assert!(!text.contains('{'), "{text}");
    }
    assert_ne!(d.summary.state, State::Consistent);
}

fn six(serial: &mut u32, cell: impl Fn(usize) -> String) -> Rows {
    (0..6)
        .map(|r| {
            *serial += 1;
            vec![serial.to_string(), format!("Rent {r}"), show(10_000 + 100 * *serial as i64), cell(r), show(20_000 + 100 * *serial as i64)]
        })
        .collect()
}

/// Text on most of one page in a column of amounts: money overall, and each cell that is not a
/// number is an error of its own. Its total cannot be checked, which is never green.
#[test]
fn a_column_that_becomes_money_keeps_a_flag_on_each_cell_that_is_not_a_number() {
    let mut s = 0;
    let p1 = six(&mut s, |r| if r < 2 { show(5_000) } else { "see note".into() });
    let p2 = six(&mut s, |_| show(5_000));
    let mut p3 = six(&mut s, |_| show(5_000));
    p3.push(row(&["", "Total", "1.00", "1.00", "1.00"]));
    let d = go(&[sheet(0, &XS, &p1), sheet(1, &XS, &p2), sheet(2, &XS, &p3)]);
    assert_eq!(d.tables.len(), 1);
    assert_eq!(roles(&d)[B], Role::Amount);
    assert_eq!(count(&d, "num_unparsed"), 4, "{:?}", reasons(&d));
    let mut cells: Vec<_> = d.flags.iter().filter(|f| f.reason == "num_unparsed").map(|f| f.crop_ref.as_ref().unwrap().page).collect();
    cells.dedup();
    assert_eq!(cells, [0], "the flags point at the page with the words");
    assert_ne!(d.summary.state, State::Consistent);
}

/// The other way round: words overall, numbers on one page. Those numbers leave every money check,
/// and too few of them are shaped like money for the numbers check to speak up.
#[test]
fn a_column_that_stops_being_money_keeps_a_flag() {
    let mut s = 0;
    let p1 = six(&mut s, |_| show(5_000));
    let p2 = six(&mut s, |r| format!("note {r}"));
    let p3 = six(&mut s, |r| format!("note {r}"));
    let d = go(&[sheet(0, &XS, &p1), sheet(1, &XS, &p2), sheet(2, &XS, &p3)]);
    assert_eq!(d.tables.len(), 1);
    assert_eq!(roles(&d)[B], Role::Details);
    assert_eq!(count(&d, "pipe_column_mixed"), 1, "{:?}", reasons(&d));
    assert_ne!(d.summary.state, State::Consistent);
}

/// Ink with no text in a column a page called text: on its own page no reader was asked, so nothing
/// marks it. Once the column is money it would look like a plain blank.
#[test]
fn a_number_drawn_as_a_picture_on_a_text_page_is_not_lost_when_the_column_becomes_money() {
    let mut s = 0;
    // Page 1 calls column b text: more words than numbers.
    let p1 = six(&mut s, |r| {
        if r == 0 {
            "see note".into()
        } else if r < 3 {
            show(5_000)
        } else {
            "see note".into()
        }
    });
    let p2 = six(&mut s, |_| show(5_000));
    let p3 = six(&mut s, |_| show(5_000));
    let mut first = sheet(0, &XS, &p1);
    // Row 3 of page 1, column b: no text in the layer there, a picture of a number on the page.
    let visual = XS.len() - 2 - B;
    first.chars.retain(|c| !((c.bbox[1] as u32) == Y0 + 3 * RH + 15 && (c.bbox[0] as u32) >= XS[visual] && (c.bbox[0] as u32) < XS[visual + 1]));
    for x in XS[visual] + 30..XS[visual] + 90 {
        for y in Y0 + 3 * RH + 15..Y0 + 3 * RH + 35 {
            first.image.put_pixel(x, y, Luma([0]));
        }
    }
    let d = go(&[first, sheet(1, &XS, &p2), sheet(2, &XS, &p3)]);
    assert_eq!(d.tables.len(), 1);
    assert_eq!(roles(&d)[B], Role::Amount);
    let t = &d.tables[0];
    assert_eq!(t.rows[3].cells[B].raw, "");
    assert_eq!(t.rows[3].cells[B].reads.first().map(|r| r.reader.as_str()), Some("text-layer-ink"));
    let at = model::CellRef::new(&t.id, &t.rows[3].id, &t.columns[B].key);
    assert!(d.flags.iter().any(|f| f.reason == "num_empty" && f.cell_ref().as_ref() == Some(&at)), "{:?}", reasons(&d));
}

/// Pictures of numbers filling a column on one page, words on the others. Alone, that page would say
/// `num_column_unread`; in a column with text the numbers check no longer looks at its ink.
#[test]
fn a_page_of_pictures_in_a_column_of_words_keeps_a_flag() {
    let mut s = 0;
    let p1 = six(&mut s, |r| format!("note {r}"));
    let p2 = six(&mut s, |_| String::new());
    let p3 = six(&mut s, |r| format!("note {r}"));
    let mut second = sheet(1, &XS, &p2);
    let visual = XS.len() - 2 - B;
    for r in 0..6 {
        for x in XS[visual] + 30..XS[visual] + 90 {
            for y in Y0 + r * RH + 15..Y0 + r * RH + 35 {
                second.image.put_pixel(x, y, Luma([0]));
            }
        }
    }
    let d = go(&[sheet(0, &XS, &p1), second, sheet(2, &XS, &p3)]);
    assert_eq!(d.tables.len(), 1, "{:?}", reasons(&d));
    assert_eq!(roles(&d)[B], Role::Details);
    let f: Vec<_> = d.flags.iter().filter(|f| f.reason == "pipe_column_mixed").collect();
    assert_eq!(f.len(), 1, "{:?}", reasons(&d));
    assert_eq!(f[0].args.get("pages").map(String::as_str), Some("2"));
    assert_ne!(d.summary.state, State::Consistent);
}

/// A column with no text on some pages is money with blanks there: the sum skips them, and the
/// numbers check says the cells are empty as it does on any other page.
#[test]
fn a_page_with_a_blank_column_does_not_stop_the_column_reconciling() {
    let mut pages = ledger_pages();
    let mut sum = 0i64;
    for rows in &mut pages[..2] {
        for r in rows.iter_mut() {
            r[C] = String::new();
        }
    }
    for r in &pages[2][..4] {
        sum += r[C].replace([',', '.'], "").parse::<i64>().unwrap();
    }
    pages[2][4][C] = show(sum);
    let d = go(&pages.iter().enumerate().map(|(i, r)| sheet(i as u32, &XS, r)).collect::<Vec<_>>());
    assert_eq!(d.tables.len(), 1, "{:?}", reasons(&d));
    assert_eq!(roles(&d)[C], Role::Amount);
    assert_eq!(count(&d, "sub_mismatch"), 0, "{:?}", reasons(&d));

    pages[2][1][C] = "1.00".into();
    let d = go(&pages.iter().enumerate().map(|(i, r)| sheet(i as u32, &XS, r)).collect::<Vec<_>>());
    assert_eq!(count(&d, "sub_mismatch"), 1, "the column is still checked: {:?}", reasons(&d));
}

#[test]
fn every_flag_and_crop_keeps_its_own_page_after_a_merge() {
    let mut pages = ledger_pages();
    pages[1][2][A] = "35.13.".into();
    let built: Vec<PageData> = pages.iter().enumerate().map(|(i, r)| sheet(i as u32, &XS, r)).collect();
    let (d, images) = convert(&built, &opts(3));
    assert_eq!(images.len(), 3, "every page image stays");
    let t = &d.tables[0];
    assert_eq!(d.tables.len(), 1);
    let on: Vec<u32> = t.rows.iter().map(|r| r.page).collect();
    assert_eq!(on, [0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 2]);
    let ids: std::collections::BTreeSet<&str> = t.rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids.len(), t.rows.len(), "row ids stay unique");
    for r in &t.rows {
        for (c, col) in r.cells.iter().zip(&t.columns) {
            assert_eq!(c.col, col.key);
            let k = c.crop_ref.as_ref().expect("every cell has a crop");
            assert_eq!(k.page, r.page);
            let at = &images[k.page as usize];
            assert!(k.bbox[0] + k.bbox[2] <= at.width() && k.bbox[1] + k.bbox[3] <= at.height(), "{k:?}");
        }
    }
    // On the page's own row: the flag's cell and its crop say the same place.
    let f = d.flags.iter().find(|f| f.reason == "num_unparsed").expect("the bad cell is flagged");
    let at = f.cell_ref().expect("on a cell");
    assert_eq!(at, model::CellRef::new("t0", "r6", &t.columns[A].key));
    let k = f.crop_ref.as_ref().unwrap();
    assert_eq!(k.page, 1);
    assert_eq!(d.cell(&at).unwrap().crop_ref.as_ref(), Some(k));
    assert!(k.bbox[1] >= Y0 + 2 * RH && k.bbox[1] < Y0 + 3 * RH, "the third row of that page: {k:?}");
    // The table has its place on every page, and the printed total on the last.
    let blocks: Vec<(u32, Option<&str>)> = d.blocks.iter().filter(|b| b.kind == model::BlockKind::Table).map(|b| (b.page, b.table.as_deref())).collect();
    assert_eq!(blocks, [(0, Some("t0")), (1, Some("t0")), (2, Some("t0"))]);
    let printed = t.printed_total.as_ref().unwrap();
    assert_eq!((printed.crop_ref.as_ref().unwrap().page, printed.col.as_deref()), (2, Some(t.columns[A].key.as_str())));
    let last = t.rows.last().unwrap();
    assert_eq!(printed.raw, last.cells[A].raw);
    assert_eq!(printed.crop_ref, last.cells[A].crop_ref);
}

/// In a merged table the printed total is read from the column the table ended up with, not from
/// whatever was the first money column on its own page.
#[test]
fn the_printed_total_comes_from_the_first_money_column_of_the_whole_table() {
    let cents = |s: &str| -> i64 { if s.contains('.') { s.replace([',', '.'], "").parse().unwrap() } else { s.parse::<i64>().unwrap() * 100 } };
    let mut s = 0;
    let mut page = |rows: usize, a: &dyn Fn(usize) -> String| -> Rows {
        (0..rows)
            .map(|r| {
                s += 1;
                vec![s.to_string(), format!("Rent {r}"), a(r), show(10_000 + 100 * s as i64), show(20_000 + 100 * s as i64)]
            })
            .collect()
    };
    let p1 = page(4, &|r| show(1_050 + r as i64));
    let p2 = page(4, &|r| show(2_050 + r as i64));
    // Whole small numbers in column a: that page alone calls it a serial, so its first money is b.
    let mut p3 = page(10, &|r| (1_000 + r).to_string());
    let sum = |c: usize, p3: &Rows| -> i64 { [&p1, &p2, p3].iter().flat_map(|r| r.iter()).map(|r| cents(&r[c])).sum() };
    let total = row(&["", "Total", &show(sum(A, &p3)), &show(sum(B, &p3)), &show(sum(C, &p3))]);
    let want = total[A].clone();
    p3.push(total);
    assert_eq!(roles(&go(&[sheet(0, &XS, &p3)]))[A], Role::Serial, "the fixture: on its own page");
    let d = go(&[sheet(0, &XS, &p1), sheet(1, &XS, &p2), sheet(2, &XS, &p3)]);
    assert_eq!(d.tables.len(), 1, "{:?}", reasons(&d));
    let t = &d.tables[0];
    assert_eq!(roles(&d)[A], Role::Amount);
    let printed = t.printed_total.as_ref().unwrap();
    assert_eq!(printed.raw, want, "the total of column a, not of b, the first money on its page");
    assert_eq!(printed.col.as_deref(), Some(t.columns[A].key.as_str()));
    assert_eq!(count(&d, "sub_mismatch") + count(&d, "tot_mismatch"), 0, "{:?}", reasons(&d));
}

/// A small shift of the rulings is the same grid: the renderer rounds, the line finder rounds.
#[test]
fn rulings_a_few_pixels_apart_are_the_same_grid() {
    let pages = ledger_pages();
    let moved = |d: i32| -> Vec<u32> { XS.iter().enumerate().map(|(k, x)| (*x as i32 + if k % 2 == 0 { d } else { -d }) as u32).collect() };
    let d = go(&[sheet(0, &XS, &pages[0]), sheet(1, &moved(3), &pages[1]), sheet(2, &moved(-2), &pages[2])]);
    assert_eq!(d.tables.len(), 1, "{:?}", reasons(&d));
    assert_eq!(count(&d, "sub_mismatch"), 0);
}

// ---------------------------------------------------------------- what must stay apart

fn tables_of(pages: &[PageData]) -> usize {
    go(pages).tables.len()
}

/// Same number of columns, same roles, different widths: two tables, also on the route that merges
/// pages with equal roles.
#[test]
fn same_roles_with_different_column_widths_stay_apart() {
    let mut s = 0;
    let p1 = six(&mut s, |_| show(5_000));
    let p2 = six(&mut s, |_| show(5_000));
    assert_eq!(tables_of(&[sheet(0, &XS, &p1), sheet(1, &XS, &p2)]), 1, "the control: the same grid merges");
    let other = [100u32, 420, 560, 660, 1000, 1100];
    assert_eq!(tables_of(&[sheet(0, &XS, &p1), sheet(1, &other, &p2)]), 2);
}

/// Same columns but elsewhere on the page, and roles that differ: nothing says it is the same table.
#[test]
fn different_roles_at_another_place_on_the_page_stay_apart() {
    let pages = ledger_pages();
    let shifted: Vec<u32> = XS.iter().map(|x| x + 30).collect();
    assert_eq!(tables_of(&[sheet(0, &XS, &pages[0]), sheet(1, &shifted, &pages[1])]), 2);
    let within: Vec<u32> = XS.iter().map(|x| x + 5).collect();
    assert_eq!(tables_of(&[sheet(0, &XS, &pages[0]), sheet(1, &within, &pages[1])]), 1, "the control: inside the tolerance");
}

/// Its own printed heading, even one the app does not know: another table.
#[test]
fn a_table_with_its_own_heading_stays_apart() {
    let mut s = 0;
    let heading = |w: &str| row(&[&format!("{w} no"), &format!("{w} text"), &format!("{w} first"), &format!("{w} second"), &format!("{w} third")]);
    let mut p1 = six(&mut s, |_| show(5_000));
    p1.insert(0, heading("Rent"));
    let mut p2 = six(&mut s, |_| show(5_000));
    p2.insert(0, heading("Wages"));
    assert_eq!(tables_of(&[sheet(0, &XS, &p1), sheet(1, &XS, &p2)]), 2);
    // A heading only the second has is no continuation either.
    let mut bare = six(&mut s, |_| show(5_000));
    bare.truncate(5);
    assert_eq!(tables_of(&[sheet(0, &XS, &bare), sheet(1, &XS, &p2)]), 2);
}

/// The same heading printed again on each page is the same table: one heading, no rows of words.
#[test]
fn the_same_heading_on_every_page_is_one_table_and_no_rows_of_words() {
    let mut s = 0;
    let heading = row(&["Ref", "Item", "First", "Second", "Third"]);
    let mut pages: Vec<Rows> = (0..3).map(|_| six(&mut s, |_| show(5_000))).collect();
    let rows_sum = |pages: &[Rows], c: usize| -> i64 { pages.iter().flatten().map(|r| r[c].replace([',', '.'], "").parse::<i64>().unwrap()).sum() };
    let total = row(&["", "Total", &show(rows_sum(&pages, A)), &show(rows_sum(&pages, B)), &show(rows_sum(&pages, C))]);
    pages[2].push(total);
    for p in &mut pages {
        p.insert(0, heading.clone());
    }
    let d = go(&pages.iter().enumerate().map(|(i, r)| sheet(i as u32, &XS, r)).collect::<Vec<_>>());
    assert_eq!(d.tables.len(), 1, "{:?}", reasons(&d));
    let t = &d.tables[0];
    assert_eq!(t.rows.iter().filter(|r| r.kind == RowKind::Data).count(), 18);
    assert_eq!(t.columns[A].header.as_deref(), Some("First"));
    assert_eq!(d.summary.state, State::Consistent, "{:?}", reasons(&d));
}

/// A row of words at the top of a table with no money in it is that table's first row.
#[test]
fn a_row_of_words_stays_a_row_when_the_table_holds_no_money() {
    let words = |r: u32| row(&[&format!("Ref {r}"), &format!("Item {r}"), &format!("First {r}"), &format!("Second {r}"), &format!("Third {r}")]);
    let p1: Rows = (0..4).map(words).collect();
    let p2: Rows = (4..8).map(words).collect();
    let d = go(&[sheet(0, &XS, &p1), sheet(1, &XS, &p2)]);
    let all: usize = d.tables.iter().map(|t| t.rows.len()).sum();
    assert_eq!(all, 8, "no row is lost");
}

/// Recognised headers that differ, with equal roles: the route that merges equal roles used to join
/// these.
#[test]
fn tables_with_different_printed_headers_stay_apart() {
    let body = |h: [&str; 5]| -> Rows {
        let mut v = vec![row(&h)];
        for r in 0..5u32 {
            v.push(row(&[&format!("{}/01/2026", r + 13), "Synthetic", &show(1_000 + i64::from(r)), &show(2_000 + i64::from(r)), &show(3_000 + i64::from(r))]));
        }
        v
    };
    let a = body(["Date", "Details", "Amount", "Debit", "Credit"]);
    let same = body(["Date", "Details", "Amount", "Debit", "Credit"]);
    let other = body(["Date", "Description", "Value", "Withdrawal", "Deposit"]);
    let (p1, p2, p3) = (sheet_dir(0, &XS, &a, false), sheet_dir(1, &XS, &same, false), sheet_dir(1, &XS, &other, false));
    assert_eq!(tables_of(&[p1, p2]), 1, "the control: the same headers on the next page");
    let p1 = sheet_dir(0, &XS, &a, false);
    let d = go(&[p1, p3]);
    assert_eq!(d.tables.len(), 2, "same roles, other headers");
    assert_eq!(d.tables[1].columns[1].header.as_deref(), Some("Description"));
}

/// A printed total ends a table: what follows on the same grid starts another.
#[test]
fn a_table_after_a_printed_total_stays_apart() {
    let pages = ledger_pages();
    let mut p1 = pages[0].clone();
    let sum = |c: usize| -> i64 { p1.iter().map(|r| r[c].replace([',', '.'], "").parse::<i64>().unwrap()).sum() };
    let total = row(&["", "Total", &show(sum(A)), &sum(B).to_string(), &show(sum(C))]);
    p1.push(total);
    assert_eq!(tables_of(&[sheet(0, &XS, &p1), sheet(1, &XS, &pages[1])]), 2);
}

/// Numbered from 1 again: another table on the same form. Merged, its rows would count twice.
#[test]
fn a_table_whose_serial_starts_again_stays_apart() {
    let mut s = 0;
    let p1 = ledger_pages()[0].clone();
    let p2 = six(&mut s, |_| show(5_000));
    assert_eq!(tables_of(&[sheet(0, &XS, &p1), sheet(1, &XS, &p2)]), 2);
}

/// Small whole numbers that are not in sequence are no serial that could start again.
#[test]
fn small_whole_numbers_out_of_order_do_not_split_a_table() {
    let mut pages = ledger_pages();
    for (p, rows) in pages.iter_mut().enumerate() {
        for (r, cells) in rows.iter_mut().enumerate() {
            if !cells[SERIAL].is_empty() {
                cells[SERIAL] = ((p + 1) * 40 - r * 7).to_string();
            }
        }
    }
    let d = go(&pages.iter().enumerate().map(|(i, r)| sheet(i as u32, &XS, r)).collect::<Vec<_>>());
    assert_eq!(d.tables.len(), 1, "{:?}", reasons(&d));
    assert_eq!(count(&d, "sub_mismatch"), 0);
}

#[test]
fn a_page_between_them_keeps_differing_tables_apart() {
    let pages = ledger_pages();
    let blank = PageData { i: 1, dpi: 150, image: GrayImage::from_pixel(1240, 800, Luma([255])), chars: vec![] };
    assert_eq!(tables_of(&[sheet(0, &XS, &pages[0]), blank, sheet(2, &XS, &pages[1])]), 2);
}

/// Three columns give little to compare: one inner ruling or two.
#[test]
fn too_few_columns_are_not_enough_evidence() {
    let xs = [100u32, 400, 800, 1100];
    let p1 = vec![row(&["1500", "Rent", "1,000.50"]), row(&["2500", "Rent", "2,000.50"]), row(&["3500", "Rent", "3,000.50"])];
    let p2 = vec![row(&["10.50", "Rent", "4,000.50"]), row(&["20.50", "Rent", "5,000.50"]), row(&["30.50", "Rent", "6,000.50"])];
    assert_eq!(tables_of(&[sheet(0, &xs, &p1), sheet(1, &xs, &p2)]), 2);
}

/// Same grid, but most columns say something else: the same form with other contents.
#[test]
fn a_grid_with_mostly_different_contents_stays_apart() {
    let p1: Rows = (0..4).map(|r| vec![format!("{}", r + 1), "Rent".into(), show(1_000), show(2_000), show(3_000)]).collect();
    let p2: Rows = (0..4).map(|r| vec![format!("note {r}"), show(4_000), format!("text {r}"), format!("more {r}"), format!("rest {r}")]).collect();
    assert_eq!(tables_of(&[sheet(0, &XS, &p1), sheet(1, &XS, &p2)]), 2);
}

/// A page read by OCR has other readers per role: its cells cannot change role afterwards.
#[test]
fn a_page_without_a_text_layer_does_not_join_on_the_new_route() {
    let pages = ledger_pages();
    let mut scanned = sheet(1, &XS, &pages[1]);
    scanned.chars.clear();
    assert_eq!(tables_of(&[sheet(0, &XS, &pages[0]), scanned]), 2);
}

/// One table, however the pages arrive: same grouping, same ids, same flags as all at once.
#[test]
fn batches_decide_the_same_way_as_all_at_once() {
    let pages = || pattern_pages(None).iter().enumerate().map(|(i, r)| sheet(i as u32, &wide_edges(), r)).collect::<Vec<_>>();
    let mut whole = go(&pages());
    for size in [1, 3, 10] {
        let mut stream = Stream::new(Mode::Fast);
        let all = pages();
        let mut streamed: Vec<String> = Vec::new();
        for batch in all.chunks(size) {
            for p in stream.push(batch, &|_| ()).expect("read") {
                streamed.extend(p.rows.into_iter().map(|r| r.id));
            }
        }
        let (mut d, _) = stream.finish(&opts(10));
        for x in [&mut d, &mut whole] {
            for p in &mut x.pages {
                p.ms = 0;
            }
        }
        assert_eq!(d, whole, "batches of {size}");
        // The heading's row was shown while reading, and left the table when it ended.
        let final_ids: Vec<&str> = d.tables[0].rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(streamed.first().map(String::as_str), Some("r0"));
        assert_eq!(streamed.iter().skip(1).map(String::as_str).collect::<Vec<_>>(), final_ids, "the ids are the final ones");
    }
}
