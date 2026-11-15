//! An OCR cell with ink that every reader returns empty must not pass for a blank cell
//! (`Cell::ink`, `agr_ink_unread`), nor one whose wide ink both readers read as a lone 0
//! (`agr_zero_fragment`). Fake engines make the cases exact and need no models.

extern crate check_agreement;
extern crate check_numbers;

use image::{GrayImage, Luma};
use linkme::distributed_slice;
use model::{Document, ENGINES, Engine, Hints, Mode, PageInput, Placement, Read, ReadSink, Slot, Source, SourceKind};
use pipeline::{Options, PageData, convert};

/// Grid columns, left to right: date | debit | credit | details. Arabic headers: right-to-left.
const XS: [u32; 5] = [100, 400, 700, 1000, 1300];
const HEADERS: [&str; 4] = ["التاريخ", "مدين", "دائن", "التفاصيل"];
const Y0: u32 = 100;
const RH: u32 = 60;
const ROWS: u32 = 6;

fn col_of(bbox: [u32; 4]) -> usize {
    let cx = bbox[0] + bbox[2] / 2;
    (0..4).find(|&c| cx >= XS[c] && cx < XS[c + 1]).unwrap_or(0)
}

fn row_of(bbox: [u32; 4]) -> u32 {
    (bbox[1] + bbox[3] / 2).saturating_sub(Y0) / RH
}

/// Printed but read as nothing by every reader: debit of grid row 3, date of grid row 4.
fn unread(c: usize, row: u32) -> bool {
    (c == 1 && row == 3) || (c == 0 && row == 4)
}

/// Ink about four digits wide that both readers read as "0": debit of grid row 5.
fn zero(c: usize, row: u32) -> bool {
    c == 1 && row == 5
}

/// Blank cells: credit everywhere but row 1; a 2 px speck sits in the credit cell of row 2.
fn blank(c: usize, row: u32) -> bool {
    c == 2 && row != 1 && row != 0
}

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
    fn read(&self, page: &PageInput<'_>, _h: &Hints, out: &mut dyn ReadSink) -> Result<(), String> {
        for j in page.cells {
            let (c, row) = (col_of(j.bbox), row_of(j.bbox));
            let raw = match (c, self.slot) {
                _ if row == 0 => HEADERS[c],
                (3, _) => "قرطاسية",
                // Western digits; the Indic pair sees nothing it knows.
                (_, Slot::IndicA | Slot::IndicB) => "",
                _ if unread(c, row) => "",
                _ if zero(c, row) => "0",
                (0, _) => "01/02/2024",
                _ => "100",
            };
            out.push(j.idx, Read { reader: self.id.into(), raw: raw.into(), p_min: 0.99, alts: vec![] });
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

fn page() -> PageData {
    let rows = ROWS + 1;
    let mut img = GrayImage::from_pixel(1400, Y0 + rows * RH + 100, Luma([255]));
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
            if blank(c, r) {
                continue;
            }
            for y in Y0 + r * RH + 20..Y0 + r * RH + 40 {
                for x in XS[c] + 40..XS[c] + 90 {
                    img.put_pixel(x, y, Luma([20]));
                }
            }
        }
    }
    // A speck of dust in an empty cell.
    for (x, y) in [(XS[2] + 150, Y0 + 2 * RH + 30), (XS[2] + 151, Y0 + 2 * RH + 30), (XS[2] + 150, Y0 + 2 * RH + 31)] {
        img.put_pixel(x, y, Luma([0]));
    }
    PageData { i: 0, dpi: 300, image: img, chars: vec![] }
}

fn run() -> Document {
    let src = Source { sha256: "0".repeat(64), kind: SourceKind::Scan, pages: 1, locked: false, name: None };
    convert(&[page()], &Options { mode: Mode::Fast, source: src }).0
}

fn open_at<'a>(d: &'a Document, cell: &str) -> Vec<&'a str> {
    d.flags.iter().filter(|f| f.is_open() && f.cell.as_deref() == Some(cell)).map(|f| f.reason.as_str()).collect()
}

#[test]
fn ink_every_reader_returned_empty_is_flagged_and_blank_cells_are_not() {
    let d = run();
    let t = &d.tables[0];
    let key = |name: &str| t.columns.iter().find(|c| model::walk::header(c, model::Lang::Ar) == name).map(|c| c.key.clone()).unwrap();
    let (date, debit, credit) = (key("التاريخ"), key("مدين"), key("دائن"));
    let at = |row: usize, col: &str| format!("{}/{}/{col}", t.id, t.rows[row].id);
    // Grid row n is data row n - 1.
    assert!(t.rows[2].cell(&debit).unwrap().raw.is_empty());
    assert!(t.rows[2].cell(&debit).unwrap().ink.is_some(), "the ink the readers were given is recorded");
    assert_eq!(open_at(&d, &at(2, &debit)), vec!["agr_ink_unread"], "{:?}", d.flags);
    assert_eq!(open_at(&d, &at(3, &date)), vec!["agr_ink_unread"], "{:?}", d.flags);
    // Blank credits (one with a speck) carry no ink and no flag.
    for r in 1..t.rows.len() {
        let c = t.rows[r].cell(&credit).unwrap();
        assert!(c.ink.is_none() && c.raw.is_empty(), "row {r}: {c:?}");
        assert!(open_at(&d, &at(r, &credit)).is_empty(), "row {r}: {:?}", d.flags);
    }
    // Read cells: ink recorded, no new flag.
    assert!(t.rows[0].cell(&debit).unwrap().ink.is_some());
    assert!(open_at(&d, &at(0, &debit)).is_empty(), "{:?}", d.flags);
    // The lone "0" in four digits' worth of ink, and only there.
    assert_eq!(t.rows[4].cell(&debit).unwrap().raw, "0");
    assert_eq!(open_at(&d, &at(4, &debit)), vec!["agr_zero_fragment"], "{:?}", d.flags);
    assert_eq!(d.flags.iter().filter(|f| f.reason == "agr_zero_fragment").count(), 1, "{:?}", d.flags);
    // The field survives the canonical JSON.
    let back = Document::from_json(&serde_json::to_string(&d).unwrap()).unwrap();
    assert_eq!(back.tables[0].rows[2].cell(&debit).unwrap().ink, t.rows[2].cell(&debit).unwrap().ink);
}
