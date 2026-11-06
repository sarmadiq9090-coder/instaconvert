//! No silent path from choosing the digit readers: on a page with Arabic-Indic digits two
//! Western readers can agree, confidently, on the same wrong value, and no check would ever
//! see it. Every number they misread must be flagged or read right, however the rest of the
//! evidence falls. Fake engines make each case exact and need no models.

extern crate check_agreement;
extern crate check_numbers;

use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

use image::{GrayImage, Luma};
use linkme::distributed_slice;
use model::{Document, ENGINES, Engine, Hints, Mode, PageInput, Placement, Read, ReadSink, Role, Slot, Source, SourceKind};
use pipeline::{Options, PageData, convert};

/// Grid columns, left to right: debit | credit | details | serial. Arabic headers make the
/// table right-to-left, so credit comes before debit in logical order.
const XS: [u32; 5] = [100, 400, 700, 1000, 1140];
const HEADERS: [&str; 4] = ["مدين", "دائن", "التفاصيل", "ت"];
const Y0: u32 = 100;
const RH: u32 = 60;

fn col_of(bbox: [u32; 4]) -> usize {
    let cx = bbox[0] + bbox[2] / 2;
    (0..4).find(|&c| cx >= XS[c] && cx < XS[c + 1]).unwrap_or(0)
}

/// Grid row (0 is the header).
fn row_of(bbox: [u32; 4]) -> u32 {
    (bbox[1] + bbox[3] / 2).saturating_sub(Y0) / RH
}

const INDIC_PAGE: u8 = 0;
/// The Indic pair disagrees on every number: only the Western pair agrees.
const INDIC_PAIR_SPLIT: u8 = 1;
/// The text reader also sees Western digits where Indic ones are printed.
const SHAPES_MISSED: u8 = 2;
/// Debit is printed in Indic digits, credit (sampled first) in Western ones.
const INDIC_IN_LAST_COLUMN: u8 = 3;
/// The rows of the upper half are Western, those of the lower half Indic.
const INDIC_IN_LOWER_ROWS: u8 = 4;
/// Reader B of the Indic pair fails, and the text reader sees nothing Indic.
const INDIC_READER_FAILS: u8 = 5;
/// A plain Western page: nothing may be flagged and only the Western pair reads the table.
const WESTERN_PAGE: u8 = 6;
/// A plain Indic page where the Western pair is unsure.
const CLEAN_INDIC_PAGE: u8 = 7;

static CASE: AtomicU8 = AtomicU8::new(0);
static ROWS: AtomicUsize = AtomicUsize::new(6);
static INDIC_READS: AtomicUsize = AtomicUsize::new(0);
static WESTERN_READS: AtomicUsize = AtomicUsize::new(0);
/// The cases share the fake engines: one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn printed_indic(c: usize, row: u32) -> bool {
    match CASE.load(Ordering::SeqCst) {
        WESTERN_PAGE => false,
        INDIC_IN_LAST_COLUMN => c == 0,
        INDIC_IN_LOWER_ROWS => row as usize > ROWS.load(Ordering::SeqCst) / 2,
        _ => true,
    }
}

struct Fake {
    id: &'static str,
    slot: Slot,
}

impl Fake {
    fn number(&self, indic: bool) -> (&'static str, f32) {
        let case = CASE.load(Ordering::SeqCst);
        match self.slot {
            Slot::Text if !indic || case == SHAPES_MISSED || case == INDIC_READER_FAILS => ("100", 0.99),
            Slot::Text => ("١٠٠", 0.99),
            Slot::NumA | Slot::NumB if !indic => ("100", 0.99),
            // Western readers on Indic glyphs.
            Slot::NumA | Slot::NumB if case == CLEAN_INDIC_PAGE => ("500", 0.4),
            Slot::NumA | Slot::NumB => ("500", 0.99),
            // Indic readers on Western glyphs: noise.
            Slot::IndicA if !indic => ("٥", 0.6),
            Slot::IndicB if !indic => ("٨", 0.6),
            Slot::IndicB if case == INDIC_PAIR_SPLIT => ("١٥٠", 0.99),
            _ => ("١٠٠", 0.99),
        }
    }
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
    fn read(&self, page: &PageInput<'_>, _h: &Hints, out: &mut dyn ReadSink) -> Result<(), String> {
        if matches!(self.slot, Slot::IndicA | Slot::IndicB) {
            INDIC_READS.fetch_add(page.cells.len(), Ordering::SeqCst);
        }
        if matches!(self.slot, Slot::NumA | Slot::NumB) {
            WESTERN_READS.fetch_add(page.cells.len(), Ordering::SeqCst);
        }
        if self.slot == Slot::IndicB && CASE.load(Ordering::SeqCst) == INDIC_READER_FAILS {
            return Err("reader failed".into());
        }
        for j in page.cells {
            let (c, row) = (col_of(j.bbox), row_of(j.bbox));
            let (raw, p) = match c {
                _ if row == 0 => (HEADERS[c], 0.99),
                2 if self.slot == Slot::Text => ("قرطاسية", 0.99),
                _ => {
                    // A number reaches the text reader only as the shape probe, which the
                    // reader must take the full way (no Latin-first batch).
                    assert!(self.slot != Slot::Text || c == 3 || j.role == Role::Other, "probe read as {:?}", j.role);
                    self.number(printed_indic(c, row))
                }
            };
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

/// A ruled page with ink in every cell (the readers above decide what it "says").
fn page(data_rows: u32) -> PageData {
    let rows = data_rows + 1;
    let mut img = GrayImage::from_pixel(1240, Y0 + rows * RH + 100, Luma([255]));
    for r in 0..=rows {
        for x in XS[0]..=XS[4] {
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
    for r in 0..rows {
        for c in 0..4 {
            for y in Y0 + r * RH + 20..Y0 + r * RH + 40 {
                for x in XS[c] + 40..XS[c] + 90 {
                    img.put_pixel(x, y, Luma([20]));
                }
            }
        }
    }
    PageData { i: 0, dpi: 300, image: img, chars: vec![] }
}

fn run(case: u8, data_rows: u32) -> Document {
    CASE.store(case, Ordering::SeqCst);
    ROWS.store(data_rows as usize, Ordering::SeqCst);
    INDIC_READS.store(0, Ordering::SeqCst);
    WESTERN_READS.store(0, Ordering::SeqCst);
    let src = Source { sha256: "0".repeat(64), kind: SourceKind::Scan, pages: 1, locked: false, name: None };
    convert(&[page(data_rows)], &Options { mode: Mode::Fast, source: src }).0
}

/// Every money cell holds the right value (in either script) or carries an open flag.
fn assert_no_silent_number(d: &Document, case: &str) {
    let t = &d.tables[0];
    let money: Vec<&str> = t.columns.iter().filter(|c| matches!(c.role, Role::Debit | Role::Credit)).map(|c| c.key.as_str()).collect();
    assert_eq!(money.len(), 2, "{case}: columns {:?}", t.columns);
    for r in &t.rows {
        for key in &money {
            let c = r.cell(key).unwrap();
            let right = matches!(c.raw.as_str(), "١٠٠" | "100");
            let flagged = d.flags.iter().any(|f| f.is_open() && f.cell.as_deref() == Some(format!("{}/{}/{key}", t.id, r.id).as_str()));
            assert!(right || flagged, "{case}: {}/{key} read {:?} (reads {:?}) with no flag on the cell", r.id, c.raw, c.reads);
        }
    }
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

#[test]
fn western_readers_agreeing_on_an_indic_page_are_never_silent() {
    let _g = lock();
    assert_no_silent_number(&run(INDIC_PAGE, 6), "the pairs read different values");
    assert_no_silent_number(&run(INDIC_PAIR_SPLIT, 6), "only the Western pair agrees");
}

#[test]
fn a_missed_shape_probe_is_not_enough_to_trust_the_western_readers() {
    let _g = lock();
    let d = run(SHAPES_MISSED, 6);
    assert_no_silent_number(&d, "the text reader saw Western digits");
    assert!(INDIC_READS.load(Ordering::SeqCst) > 0, "the Indic readers always get a say");
}

#[test]
fn indic_digits_outside_the_first_sampled_cells_are_seen() {
    let _g = lock();
    assert_no_silent_number(&run(INDIC_IN_LAST_COLUMN, 6), "Indic in the money column sampled last");
    assert_no_silent_number(&run(INDIC_IN_LOWER_ROWS, 24), "Indic below the first rows");
}

#[test]
fn a_failed_indic_reader_is_not_evidence_for_western() {
    let _g = lock();
    let d = run(INDIC_READER_FAILS, 6);
    assert_no_silent_number(&d, "Indic reader B failed");
    assert!(d.flags.iter().any(|f| f.is_open() && f.reason == "pipe_engine_missing" && f.args.get("slot").is_some_and(|s| s == "IndicB")), "{:?}", d.flags);
}

/// The guards above must not turn clean pages into flagged ones.
#[test]
fn clean_pages_stay_clean() {
    let _g = lock();
    for (case, want, name) in [(WESTERN_PAGE, "100", "Western"), (CLEAN_INDIC_PAGE, "١٠٠", "Indic")] {
        let d = run(case, 6);
        assert!(INDIC_READS.load(Ordering::SeqCst) > 0, "{name}: the Indic score is never skipped");
        let open: Vec<_> = d.flags.iter().filter(|f| f.is_open()).map(|f| (&f.reason, &f.cell)).collect();
        assert!(open.is_empty(), "{name}: {open:?}");
        let t = &d.tables[0];
        for r in &t.rows {
            let c = r.cell("debit").unwrap();
            assert_eq!(c.raw, want, "{name}");
            assert_eq!(c.reads.len(), 2, "{name}: one reader pair only");
        }
    }
}

/// The column pass reuses the reads made while choosing the script: same readers in the same
/// order on every cell, sampled or not, and no cell read twice by one reader.
#[test]
fn sampled_cells_are_read_once_and_like_the_others() {
    let _g = lock();
    let d = run(WESTERN_PAGE, 24);
    let (money, serial) = (24 * 2, 24);
    assert_eq!(WESTERN_READS.load(Ordering::SeqCst), 2 * (money + serial));
    for r in &d.tables[0].rows {
        let readers: Vec<&str> = r.cell("debit").unwrap().reads.iter().map(|x| x.reader.as_str()).collect();
        assert_eq!(readers, ["fake-num-a", "fake-num-b"]);
    }
    let d = run(INDIC_PAGE, 24);
    for r in &d.tables[0].rows {
        let readers: Vec<&str> = r.cell("credit").unwrap().reads.iter().map(|x| x.reader.as_str()).collect();
        assert_eq!(readers, ["fake-indic-a", "fake-indic-b", "fake-num-a", "fake-num-b"], "both pairs, Indic first");
    }
}
