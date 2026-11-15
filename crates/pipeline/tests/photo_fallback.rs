//! A photographed statement whose grid is not found (the paper bent and seen at an angle): its
//! lines go to the text path, and each figure lands as loose text with nothing to check it
//! against. Such a page is an error and every figure on it is flagged, so the document is never
//! "consistent" and Review and the exports mark each one. Before the `no-table` check these
//! figures went out with no flag at all (photos of a screen or of paper, 2026-11-13).
//!
//! Fake engines read every span as the same synthetic amount and agree with each other, so
//! nothing but the lost table can raise a flag. No models needed.

extern crate check_no_table;
extern crate check_numbers;

use image::{GrayImage, Luma};
use linkme::distributed_slice;
use model::{
    Document, ENGINES, Engine, Hints, Mode, PageInput, Placement, Read, ReadSink, Severity, Slot, Source, SourceKind, State, TABLE_NOT_DETECTED, Target,
};
use pipeline::{Options, PageData, convert};

const AMOUNT: &str = "375,000";
const XS: [u32; 4] = [100, 450, 800, 1150];
const Y0: u32 = 100;
const RH: u32 = 60;
const ROWS: u32 = 14;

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
    fn read(&self, page: &PageInput<'_>, _: &Hints, out: &mut dyn ReadSink) -> Result<(), String> {
        for j in page.cells {
            let (raw, p) = match self.slot {
                // Indic readers on Western glyphs: unsure noise, so the page is Western.
                Slot::IndicA | Slot::IndicB => ("", 0.1),
                _ => (AMOUNT, 0.99),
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

fn rect(img: &mut GrayImage, x0: u32, y0: u32, w: u32, h: u32) {
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            img.put_pixel(x, y, Luma([0]));
        }
    }
}

/// A small ruled statement: three columns of figures, each cell a run of glyph-sized blobs.
fn statement() -> GrayImage {
    let rows = ROWS + 1;
    let mut img = GrayImage::from_pixel(1300, Y0 + rows * RH + 100, Luma([255]));
    for r in 0..=rows {
        rect(&mut img, XS[0], Y0 + r * RH, XS[3] - XS[0] + 5, 5);
    }
    for &x in &XS {
        rect(&mut img, x, Y0, 5, rows * RH + 5);
    }
    for r in 0..rows {
        for c in 0..3 {
            for k in 0..6 {
                rect(&mut img, XS[c] + 60 + k * 34, Y0 + r * RH + 18, 20, 26);
            }
        }
    }
    img
}

/// The page as a phone sees bent paper: each column of pixels shifted by a wave, so no ruling
/// line stays straight, while a line of glyphs keeps its order.
fn bent(src: &GrayImage) -> GrayImage {
    let (w, h) = src.dimensions();
    let mut out = GrayImage::from_pixel(w, h + 80, Luma([255]));
    for x in 0..w {
        let dy = 40.0 + 36.0 * (x as f32 / 160.0).sin();
        for y in 0..h {
            let ty = (y as f32 + dy) as u32;
            if ty < h + 80 {
                out.put_pixel(x, ty, *src.get_pixel(x, y));
            }
        }
    }
    out
}

fn go(image: GrayImage) -> Document {
    let source = Source { sha256: "0".repeat(64), kind: SourceKind::Scan, pages: 1, locked: false, name: None };
    convert(&[PageData { i: 0, dpi: 300, image, chars: vec![] }], &Options { mode: Mode::Fast, source }).0
}

fn rows(d: &Document) -> usize {
    d.tables.iter().map(|t| t.rows.len()).sum()
}

#[test]
fn the_straight_page_is_a_table_and_raises_nothing_of_this_kind() {
    let d = go(statement());
    assert!(rows(&d) >= ROWS as usize, "{:#?}", d.tables);
    assert!(d.flags.iter().all(|f| f.check != "no-table"), "{:#?}", d.flags);
}

#[test]
fn a_bent_photo_with_no_table_is_a_page_error_and_every_figure_is_flagged() {
    let d = go(bent(&statement()));
    assert_eq!(rows(&d), 0, "the warp must defeat the grid: {:#?}", d.tables);
    let page: Vec<_> = d.flags.iter().filter(|f| f.reason == TABLE_NOT_DETECTED).collect();
    assert_eq!(page.len(), 1, "{:#?}", d.flags);
    assert_eq!((page[0].severity.clone(), page[0].args["page"].as_str()), (Severity::Error, "1"));
    assert_ne!(d.summary.state, State::Consistent);
    assert_eq!(d.summary.state, State::Open);
    // Every word that holds a digit has its own open flag with its crop: nothing loose is silent.
    let words = &d.pages[0].words;
    let numeric: Vec<usize> = (0..words.len()).filter(|&i| words[i].text.chars().any(|c| c.is_ascii_digit())).collect();
    assert!(numeric.len() >= ROWS as usize, "{words:#?}");
    for i in numeric {
        let f = d
            .flags
            .iter()
            .find(|f| f.is_open() && f.target() == Some(Target::Word(0, i)) && f.reason == check_no_table::NUMBER_UNCHECKED)
            .unwrap_or_else(|| panic!("word {i} {:?} has no flag: {:#?}", words[i], d.flags));
        assert_eq!(f.crop_ref.as_ref().map(|c| c.bbox), Some(words[i].bbox));
    }
    // The exporters' lines (`ooxml::block_lines`): every printed line holding a figure is marked.
    for (b, lines) in d.blocks.iter().zip(ooxml::block_lines(&d)) {
        for line in lines {
            let text = ooxml::line_text(&line);
            if text.chars().any(|c| c.is_ascii_digit()) {
                assert!(line.iter().any(|p| p.mark == ooxml::Mark::Open), "block {:?}: line {text:?} is not marked", b.bbox);
            }
        }
    }
}
