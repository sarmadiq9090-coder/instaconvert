//! Integrator review case: on an Arabic-Indic page, both Western readers agree on the
//! same WRONG value. The page must not be read as Western-only: the number cell has to be
//! flagged (or read right). Fake engines make the case exact and need no models.

extern crate check_agreement;
extern crate check_numbers;

use std::sync::atomic::{AtomicBool, Ordering};

use image::{GrayImage, Luma};
use linkme::distributed_slice;
use model::{ENGINES, Engine, Hints, Mode, PageInput, Placement, Read, ReadSink, Role, Slot, Source, SourceKind};
use pipeline::{Options, PageData, convert};

/// Columns, left to right: amount | details | serial. Rows: header + 6 data rows.
const XS: [u32; 4] = [100, 500, 900, 1100];
const Y0: u32 = 100;
const RH: u32 = 60;

fn col_of(bbox: [u32; 4]) -> usize {
    let cx = bbox[0] + bbox[2] / 2;
    (0..3).find(|&c| cx >= XS[c] && cx < XS[c + 1]).unwrap_or(0)
}

fn is_header(bbox: [u32; 4]) -> bool {
    bbox[1] < Y0 + RH
}

/// When true the two Indic readers disagree (only the Western pair agrees).
static INDIC_SPLIT: AtomicBool = AtomicBool::new(false);

struct Fake {
    id: &'static str,
    slot: Slot,
}

fn read(id: &str, raw: &str, p: f32) -> Read {
    Read { reader: id.into(), raw: raw.into(), p_min: p, alts: vec![] }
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
            let c = col_of(j.bbox);
            let raw = match self.slot {
                // The text reader sees the real glyphs: Arabic headers, Arabic-Indic digits.
                Slot::Text if is_header(j.bbox) => ["المبلغ", "التفاصيل", "ت"][c],
                Slot::Text if c == 1 => "قرطاسية",
                Slot::Text => "١٠٠",
                // Both Western readers agree, confidently, on the same wrong value.
                Slot::NumA | Slot::NumB if c == 0 => "500",
                Slot::NumA | Slot::NumB => "5",
                Slot::IndicA if c == 0 => "١٠٠",
                Slot::IndicB if c == 0 && INDIC_SPLIT.load(Ordering::SeqCst) => "١٥٠",
                Slot::IndicB if c == 0 => "١٠٠",
                _ => "١",
            };
            out.push(j.idx, read(self.id, raw, 0.99));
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
fn page() -> PageData {
    let mut img = GrayImage::from_pixel(1240, 1000, Luma([255]));
    let rows = 7u32;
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
    for r in 0..rows {
        for c in 0..3 {
            for y in Y0 + r * RH + 20..Y0 + r * RH + 40 {
                for x in XS[c] + 40..XS[c] + 90 {
                    img.put_pixel(x, y, Luma([20]));
                }
            }
        }
    }
    PageData { i: 0, dpi: 300, image: img, chars: vec![] }
}

fn check(split: bool) {
    INDIC_SPLIT.store(split, Ordering::SeqCst);
    let src = Source { sha256: "0".repeat(64), kind: SourceKind::Scan, pages: 1, locked: false, name: None };
    let (doc, _) = convert(&[page()], &Options { mode: Mode::Fast, source: src });
    let t = &doc.tables[0];
    let amount = t.columns.iter().find(|c| c.role == Role::Amount).expect("amount column").key.clone();
    for r in &t.rows {
        let c = r.cell(&amount).unwrap();
        let wrong = c.raw == "500";
        let cell_flagged = doc.flags.iter().any(|f| f.is_open() && f.cell.as_deref() == Some(format!("{}/{}/{}", t.id, r.id, amount).as_str()));
        assert!(!wrong || cell_flagged, "split={split}: {} read {:?} (reads {:?}) with no flag on the cell", r.id, c.raw, c.reads);
        assert!(cell_flagged || c.raw == "١٠٠", "split={split}: {} unflagged but not the Indic reading: {:?}", r.id, c.raw);
    }
}

#[test]
fn western_readers_agreeing_on_an_indic_page_are_never_silent() {
    check(false);
    check(true);
}
