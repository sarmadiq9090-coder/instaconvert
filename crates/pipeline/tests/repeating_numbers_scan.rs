//! A repeating code column on a scan, read by fake readers. Taking it out of the serial role must
//! not take away what two number readers say about its cells. Also what a scanned ruled form with
//! no writing leaves.

extern crate check_agreement;
extern crate check_completeness;
extern crate check_numbers;
extern crate check_serials;

use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering};

use image::{GrayImage, Luma};
use linkme::distributed_slice;
use model::{Document, ENGINES, Engine, Hints, Mode, PageInput, Placement, Read, ReadSink, Role, Severity, Slot, Source, SourceKind};
use pipeline::{Options, PageData, convert};

const XS: [u32; 4] = [100, 400, 800, 1100];
const Y0: u32 = 100;
const RH: u32 = 60;
const ROWS: u32 = 12;
/// The row whose code the second reader reads differently. 0 is the header.
const ODD_ROW: u32 = 7;

const PLAIN: u8 = 0;
const READER_B_DIFFERS: u8 = 1;
/// The number readers agree on the codes, with a confidence under what text would be flagged at.
const UNSURE_BUT_AGREED: u8 = 2;
/// The reader of the codes is sure, and agreeing would be easy: only reader A ran.
const ONE_READER_UNSURE: u8 = 3;
/// Every reader is given the ink and returns nothing.
const NOTHING_READ: u8 = 4;

static CASE: AtomicU8 = AtomicU8::new(PLAIN);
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
        let case = CASE.load(Ordering::SeqCst);
        for j in page.cells {
            let row = (j.bbox[1] + j.bbox[3] / 2).saturating_sub(Y0) / RH;
            let x = j.bbox[0] + j.bbox[2] / 2;
            let col = XS.iter().rposition(|&l| l <= x).unwrap_or(0);
            let code = matches!(self.slot, Slot::NumA | Slot::NumB | Slot::Text) && col == 0 && row > 0;
            let raw = match (self.slot, col, row) {
                _ if case == NOTHING_READ => "",
                (Slot::IndicA, ..) => "٥",
                (Slot::IndicB, ..) => "٨",
                (_, 0, 0) => "Code",
                (_, 1, 0) => "Details",
                (_, 2, 0) => "Amount",
                (Slot::NumB, 0, ODD_ROW) if case == READER_B_DIFFERS => "107",
                (_, 0, r) if r % 3 == 0 => "102",
                (_, 0, _) => "101",
                (_, 1, _) => "stationery",
                _ => "1,000.00",
            };
            let p = match self.slot {
                Slot::IndicA | Slot::IndicB => 0.6,
                Slot::NumA | Slot::NumB if code && matches!(case, UNSURE_BUT_AGREED | ONE_READER_UNSURE) => 0.7,
                _ => 0.99,
            };
            if self.slot == Slot::NumB && code && case == ONE_READER_UNSURE {
                continue;
            }
            out.push(j.idx, Read { reader: self.id.into(), raw: raw.into(), p_min: p, alts: vec![] });
        }
        Ok(())
    }
}

#[distributed_slice(ENGINES)]
static T: &dyn Engine = &Fake { id: "fake-text", slot: Slot::Text };
#[distributed_slice(ENGINES)]
static NA: &dyn Engine = &Fake { id: "fake-num-a", slot: Slot::NumA };
#[distributed_slice(ENGINES)]
static NB: &dyn Engine = &Fake { id: "fake-num-b", slot: Slot::NumB };
#[distributed_slice(ENGINES)]
static IA: &dyn Engine = &Fake { id: "fake-indic-a", slot: Slot::IndicA };
#[distributed_slice(ENGINES)]
static IB: &dyn Engine = &Fake { id: "fake-indic-b", slot: Slot::IndicB };

fn rect(img: &mut GrayImage, x0: u32, y0: u32, w: u32, h: u32) {
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            img.put_pixel(x, y, Luma([0]));
        }
    }
}

/// A ruled scan. `ink` says which cells (row, col) show something.
fn scan(ink: &dyn Fn(u32, u32) -> bool) -> PageData {
    let rows = ROWS + 1;
    let mut img = GrayImage::from_pixel(1240, Y0 + rows * RH + 100, Luma([255]));
    for r in 0..=rows {
        rect(&mut img, XS[0], Y0 + r * RH, XS[3] - XS[0] + 5, 5);
    }
    for &x in &XS {
        rect(&mut img, x, Y0, 5, rows * RH + 5);
    }
    for r in 0..rows {
        for c in 0..3 {
            if ink(r, c) {
                rect(&mut img, XS[c as usize] + 40, Y0 + r * RH + 20, 90, 20);
            }
        }
    }
    PageData { i: 0, dpi: 300, image: img, chars: vec![] }
}

fn go(case: u8, mode: Mode, ink: &dyn Fn(u32, u32) -> bool) -> Document {
    CASE.store(case, Ordering::SeqCst);
    let source = Source { sha256: "0".repeat(64), kind: SourceKind::Scan, pages: 1, locked: false, name: None };
    convert(&[scan(ink)], &Options { mode, source }).0
}

fn all(_: u32, _: u32) -> bool {
    true
}

fn open<'a>(d: &'a Document, reason: &str) -> Vec<&'a model::Flag> {
    d.flags.iter().filter(|f| f.is_open() && f.reason == reason).collect()
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

#[test]
fn a_code_column_is_still_read_by_the_number_readers_and_their_doubt_stays_on_the_cell() {
    let _g = lock();
    for mode in [Mode::Fast, Mode::Accurate] {
        let d = go(READER_B_DIFFERS, mode, &all);
        assert_eq!(d.tables[0].columns[0].role, Role::Other, "{mode:?}");
        let cell = &d.tables[0].rows[ODD_ROW as usize - 1].cells[0];
        assert_eq!(cell.reads.iter().map(|r| r.reader.as_str()).collect::<Vec<_>>(), ["fake-num-a", "fake-num-b"], "{mode:?}");
        assert_eq!(cell.raw, "101", "{mode:?}: the first read stays the value");
        let f = open(&d, "pipe_second_read");
        assert_eq!(f.len(), 1, "{mode:?}: {:?}", d.flags);
        assert_eq!(f[0].cell.as_deref(), Some(format!("t0/r{}/serial", ODD_ROW - 1).as_str()));
        assert_eq!(f[0].severity, Severity::Error, "as the disagreement of two number readers always was");
        assert_eq!((f[0].args["a"].as_str(), f[0].args["b"].as_str()), ("101", "107"));
        assert_eq!(open(&d, "ser_column_numbers").len(), 1, "{mode:?}");
        assert!(open(&d, "ser_dup").is_empty(), "{mode:?}");
    }
}

#[test]
fn number_readers_that_agree_on_a_code_column_say_nothing_per_cell() {
    let _g = lock();
    let d = go(UNSURE_BUT_AGREED, Mode::Fast, &all);
    assert_eq!(d.tables[0].columns[0].role, Role::Other);
    assert!(open(&d, "pipe_second_read").is_empty(), "{:?}", d.flags);
    assert!(open(&d, "pipe_text_unclear").is_empty(), "two readers agreeing was enough as a serial: {:?}", d.flags);
    assert_eq!(open(&d, "ser_column_numbers").len(), 1);
}

#[test]
fn one_unsure_reader_on_a_code_column_is_flagged_on_the_cell() {
    let _g = lock();
    let d = go(ONE_READER_UNSURE, Mode::Fast, &all);
    assert_eq!(d.tables[0].columns[0].role, Role::Other);
    assert_eq!(open(&d, "pipe_text_unclear").len(), ROWS as usize, "{:?}", d.flags);
}

/// A reader was given the ink and gave nothing back: `num_column_unread` needs those reads.
#[test]
fn a_scanned_table_with_ink_the_readers_could_not_read_is_kept() {
    let _g = lock();
    let d = go(NOTHING_READ, Mode::Fast, &|r, c| r > 0 && c == 1);
    assert_eq!(d.tables.len(), 1, "{:#?}", d.tables);
    assert!(d.tables[0].rows.iter().all(|r| r.cells.iter().all(|c| c.raw.is_empty())), "nothing is invented");
    assert_eq!(open(&d, "num_column_unread").len(), 1, "{:?}", d.flags);
}

#[test]
fn a_scanned_ruled_form_with_no_ink_in_any_cell_is_dropped() {
    let _g = lock();
    let d = go(PLAIN, Mode::Fast, &|_, _| false);
    assert!(d.tables.is_empty(), "{:#?}", d.tables);
    assert_eq!(open(&d, "cmp_no_rows").len(), 1, "nothing was found, and it still says so");
    assert_eq!(d.summary.state, model::State::Empty);
}
