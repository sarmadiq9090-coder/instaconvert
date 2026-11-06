//! A page scanned sideways is turned and read; a page nothing can read is flagged, and a healthy
//! page is left alone. A fake Text reader stands in: it reads only when the page is wider than
//! tall, like an OCR engine that needs upright lines.

use std::sync::atomic::{AtomicU8, Ordering};

use image::{GrayImage, Luma};
use model::{Engine, Hints, Mode, PageInput, Placement, Read, ReadSink, Slot, Source, SourceKind};
use pipeline::{Options, PageData, convert};

const ONLY_WIDE: u8 = 0;
const NEVER: u8 = 1;
const ALWAYS: u8 = 2;
const UPSIDE_DOWN_IS_UPRIGHT: u8 = 3;
const SURE_FRAGMENTS_UNLESS_WIDE: u8 = 4;
const MORE_UNLESS_WIDE: u8 = 5;
const SURER_WHEN_WIDE: u8 = 6;
static READS: AtomicU8 = AtomicU8::new(ONLY_WIDE);

struct FakeText;

impl Engine for FakeText {
    fn id(&self) -> &'static str {
        "fake-text"
    }
    fn placement(&self) -> Placement {
        Placement::Worker
    }
    fn slot(&self) -> Slot {
        Slot::Text
    }
    fn read(&self, page: &PageInput<'_>, _: &Hints, out: &mut dyn ReadSink) -> Result<(), String> {
        let g = page.image.ok_or("no image")?;
        let mode = READS.load(Ordering::SeqCst);
        let reads = match mode {
            NEVER => false,
            ALWAYS | UPSIDE_DOWN_IS_UPRIGHT | SURE_FRAGMENTS_UNLESS_WIDE | MORE_UNLESS_WIDE | SURER_WHEN_WIDE => true,
            _ => g.w > g.h,
        };
        // Upright for this mode: the page's corner mark sits at the bottom right.
        let short = (mode == SURE_FRAGMENTS_UNLESS_WIDE && g.w <= g.h) || (mode == MORE_UNLESS_WIDE && g.w > g.h);
        for j in page.cells {
            let sure = match mode {
                UPSIDE_DOWN_IS_UPRIGHT => g.get(g.w - 30, g.h - 30) < 128,
                SURE_FRAGMENTS_UNLESS_WIDE => g.w <= g.h,
                // Reads plenty either way, but one line in three in doubt unless the page is wide.
                SURER_WHEN_WIDE => g.w > g.h || j.idx % 3 != 0,
                _ => true,
            };
            let line = "synthetic words read from this line of text";
            let raw = if short {
                "ab12".to_string()
            } else if mode == SURER_WHEN_WIDE && g.w > g.h {
                line.repeat(3)
            } else if reads {
                line.to_string()
            } else {
                String::new()
            };
            out.push(j.idx, Read { reader: "fake-text".into(), raw, p_min: if sure { 0.99 } else { 0.3 }, alts: vec![] });
        }
        Ok(())
    }
}

#[linkme::distributed_slice(model::ENGINES)]
static FAKE: &'static dyn Engine = &FakeText;

/// Portrait page holding columns of glyph-sized blobs: text lines that run down the page.
fn sideways_page() -> GrayImage {
    let mut g = GrayImage::from_pixel(1200, 1800, Luma([255]));
    for col in 0..24u32 {
        for row in 0..24u32 {
            let (x0, y0) = (80 + col * 44, 80 + row * 70);
            for y in y0..y0 + 22 {
                for x in x0..x0 + 16 {
                    g.put_pixel(x, y, Luma([0]));
                }
            }
        }
    }
    g
}

/// Portrait page whose blobs stand close along the columns and far apart across them, the way
/// letters do when the writing runs down the page.
fn runs_down_page() -> GrayImage {
    let mut g = GrayImage::from_pixel(1200, 1800, Luma([255]));
    for col in 0..16u32 {
        for row in 0..50u32 {
            let (x0, y0) = (40 + col * 70, 60 + row * 30);
            for y in y0..y0 + 22 {
                for x in x0..x0 + 16 {
                    g.put_pixel(x, y, Luma([0]));
                }
            }
        }
    }
    g
}

fn convert_one(img: GrayImage) -> (model::Document, Vec<GrayImage>) {
    let source = Source { sha256: "0".repeat(64), kind: SourceKind::Scan, pages: 1, locked: false, name: None };
    convert(&[PageData { i: 0, dpi: 150, image: img, chars: vec![] }], &Options { mode: Mode::Fast, source })
}

// One test: the fake reader's mode is global to this binary.
#[test]
fn sideways_pages_are_turned_and_unreadable_ones_flagged() {
    let reasons = |d: &model::Document| d.flags.iter().map(|f| f.reason.clone()).collect::<Vec<_>>();

    READS.store(ONLY_WIDE, Ordering::SeqCst);
    let (d, images) = convert_one(sideways_page());
    assert!(images[0].width() > images[0].height(), "the page used is the turned one");
    assert_eq!((d.pages[0].width, d.pages[0].height), images[0].dimensions(), "page and image agree");
    assert!(reasons(&d).iter().any(|r| r == "pipe_page_turned"), "{:?}", reasons(&d));
    assert!(reasons(&d).iter().all(|r| r != "pipe_read_poor"), "{:?}", reasons(&d));

    READS.store(NEVER, Ordering::SeqCst);
    let (d, images) = convert_one(sideways_page());
    assert!(images[0].height() > images[0].width(), "nothing better: the page stays as scanned");
    let r = reasons(&d);
    assert!(r.iter().any(|x| x == "pipe_read_poor"), "never silent: {r:?}");
    assert!(r.iter().all(|x| x != "pipe_page_turned"), "{r:?}");

    // Plenty of characters, all in doubt: tried upside down, where the reader is sure.
    READS.store(UPSIDE_DOWN_IS_UPRIGHT, Ordering::SeqCst);
    let mut page = sideways_page();
    for y in 10..50 {
        for x in 10..50 {
            page.put_pixel(x, y, Luma([0]));
        }
    }
    let (d, images) = convert_one(page);
    let r = reasons(&d);
    assert!(d.flags.iter().any(|f| f.reason == "pipe_page_turned" && f.args.get("turn").is_some_and(|t| t == "180")), "{r:?}");
    assert!(images[0].get_pixel(images[0].width() - 30, images[0].height() - 30).0[0] < 128, "the page used is the turned one");

    // Writing that runs down the page, on a poor scan: its fragments read surer than the real
    // lines, which read far more but in doubt. It is still turned a quarter, never a half.
    READS.store(SURE_FRAGMENTS_UNLESS_WIDE, Ordering::SeqCst);
    let (d, images) = convert_one(runs_down_page());
    let r = reasons(&d);
    assert!(images[0].width() > images[0].height(), "the page used is the turned one: {r:?}");
    assert!(d.flags.iter().any(|f| f.reason == "pipe_page_turned" && f.args.get("turn").is_some_and(|t| t == "270" || t == "90")), "{r:?}");

    // Fragments of sideways writing read nearly as surely and as much as the real lines: being
    // surer is enough on such a page, without being twice as sure.
    READS.store(SURER_WHEN_WIDE, Ordering::SeqCst);
    let (d, images) = convert_one(runs_down_page());
    let r = reasons(&d);
    assert!(images[0].width() > images[0].height(), "the page used is the turned one: {r:?}");
    assert!(d.flags.iter().any(|f| f.reason == "pipe_page_turned"), "{r:?}");

    // Looks sideways from its pixels, but turning it finds less to read: it stays as scanned.
    READS.store(MORE_UNLESS_WIDE, Ordering::SeqCst);
    let (d, images) = convert_one(runs_down_page());
    let r = reasons(&d);
    assert!(images[0].height() > images[0].width(), "a wrong guess from the pixels turns nothing: {r:?}");
    assert!(r.iter().all(|x| x != "pipe_page_turned"), "{r:?}");

    READS.store(ALWAYS, Ordering::SeqCst);
    let (d, images) = convert_one(sideways_page());
    assert!(images[0].height() > images[0].width(), "a page that reads is left alone");
    let r = reasons(&d);
    assert!(r.iter().all(|x| x != "pipe_page_turned" && x != "pipe_read_poor"), "{r:?}");
}
