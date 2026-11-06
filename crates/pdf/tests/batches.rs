//! A document read in batches is the same document as one read all at once, on a synthetic PDF
//! with scan-like pages (read by fake engines), text-layer pages, a page of prose and a blank
//! page, with tables that run over several pages and page templates that make suggestions. And
//! a page that fails in the middle fails the conversion: it is never lost. Needs pdfium
//! (`PDFIUM_DIR` or next to the test binary); skips (passes) without it.

extern crate check_agreement;
extern crate check_balance;
extern crate check_completeness;
extern crate check_dates;
extern crate check_numbers;
extern crate check_serials;
extern crate check_totals;

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use image::GrayImage;
use linkme::distributed_slice;
use model::{Document, ENGINES, Engine, Gray, Hints, Mode, PageInput, Placement, Read, ReadSink, Role, Slot, Source, SourceKind};
use pdf::{BatchLimit, Reader};
use pipeline::{Options, Stream, convert};

/// Column edges in points: serial | details | amount.
const XS: [f32; 4] = [30.0, 90.0, 170.0, 270.0];
const PAGE_H: f32 = 420.0;
const TOP: f32 = 380.0;
const RH: f32 = 20.0;
const DATA_ROWS: u32 = 14;
const HEADERS: [&str; 3] = ["No.", "Details", "Amount"];
const PX_PER_PT: f32 = 300.0 / 72.0;

/// What is printed on scan-like page `page`, data row `row` (from 0). Glyphs are bars: `1` thin,
/// `2` wide. Only these two digits, and every row has both shapes around it to teach them.
fn printed_amount(page: u32, row: u32) -> &'static str {
    ["11", "12", "21", "22"][((page * 3 + row) % 4) as usize]
}

fn printed_serial(row: u32) -> String {
    let (a, b) = (row / 2 % 2, row % 2);
    format!("{}{}", a + 1, b + 1)
}

/// Reader A sees these cells' digits swapped; reader B reads them right.
fn disputed(page: u32, row: u32) -> bool {
    (page + row).is_multiple_of(7)
}

fn cell_of(bbox: [u32; 4]) -> (usize, Option<u32>) {
    let cx = (bbox[0] + bbox[2] / 2) as f32 / PX_PER_PT;
    let cy = (bbox[1] + bbox[3] / 2) as f32 / PX_PER_PT;
    let c = (0..3).find(|&c| cx >= XS[c] && cx < XS[c + 1]).unwrap_or(0);
    let top = PAGE_H - TOP;
    let r = if cy >= top && cy < top + RH { None } else { Some(((cy - top - RH) / RH).max(0.0) as u32) };
    (c, r)
}

/// The bars in a box, left to right.
fn bars(g: &Gray<'_>, b: [u32; 4]) -> String {
    let (mut out, mut run) = (String::new(), 0u32);
    let mut close = |run: &mut u32| {
        if *run > 0 {
            out.push(if *run <= 10 { '1' } else { '2' });
            *run = 0;
        }
    };
    for x in b[0]..(b[0] + b[2]).min(g.w) {
        let dark = (b[1]..(b[1] + b[3]).min(g.h)).any(|y| g.px[(y * g.w + x) as usize] < 128);
        if dark {
            run += 1;
        } else {
            close(&mut run);
        }
    }
    close(&mut run);
    out
}

/// Fails (panics) on this page, when set.
static PANIC_ON: AtomicU32 = AtomicU32::new(u32::MAX);
/// The tests share the fake engines: one at a time.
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
    fn read(&self, page: &PageInput<'_>, _: &Hints, out: &mut dyn ReadSink) -> Result<(), String> {
        let g = page.image.ok_or("no image")?;
        assert!(page.page != PANIC_ON.load(Ordering::SeqCst), "the reader broke on this page");
        for j in page.cells {
            let (c, row) = cell_of(j.bbox);
            let read = bars(&g, j.bbox);
            let raw = match (self.slot, row) {
                // Headings and table headers.
                (Slot::Text, None) => HEADERS[c].to_string(),
                (Slot::Text, Some(_)) if c == 1 || j.role == Role::Details && read.is_empty() => "Synthetic rent".to_string(),
                (Slot::Text, Some(_)) if j.role == Role::Details => "Synthetic heading line".to_string(),
                (Slot::Text, _) => read,
                (Slot::NumA, Some(r)) if c == 2 && disputed(page.page, r) => read.replace('1', "x").replace('2', "1").replace('x', "2"),
                (Slot::NumA | Slot::NumB, _) => read,
                // Indic readers on Western glyphs: noise, so the page counts as Western.
                (Slot::IndicA, _) => "٥".to_string(),
                (Slot::IndicB, _) => "٨".to_string(),
                _ => String::new(),
            };
            out.push(j.idx, Read { reader: self.id.into(), raw, p_min: 0.99, alts: vec![] });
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

fn lines() -> String {
    let mut s = String::from("0.8 w\n");
    let bottom = TOP - RH * (DATA_ROWS + 1) as f32;
    for r in 0..=DATA_ROWS + 1 {
        let y = TOP - RH * r as f32;
        s += &format!("{} {y} m {} {y} l S\n", XS[0], XS[3]);
    }
    for x in XS {
        s += &format!("{x} {TOP} m {x} {bottom} l S\n");
    }
    s
}

fn glyphs(text: &str, x: f32, y: f32) -> String {
    let mut s = String::new();
    for (k, ch) in text.chars().enumerate() {
        let w = if ch == '1' { 1.2 } else { 6.0 };
        s += &format!("{} {y} {w} 8 re f\n", x + k as f32 * 9.6);
    }
    s
}

/// A ruled table with bars for digits and no text layer.
fn scan_like(page: u32) -> String {
    let mut s = lines();
    s += &glyphs("2", 250.0 / 2.0, PAGE_H - 25.0); // a heading outside the table
    for c in 0..3 {
        s += &glyphs("2", XS[c] + 8.0, TOP - RH + 6.0);
    }
    for r in 0..DATA_ROWS {
        let y = TOP - RH * (r + 2) as f32 + 6.0;
        s += &glyphs(&printed_serial(r), XS[0] + 8.0, y);
        s += &glyphs("2", XS[1] + 8.0, y);
        s += &glyphs(printed_amount(page, r), XS[2] + 8.0, y);
    }
    s
}

/// The same table with a text layer.
fn with_text(page: u32) -> String {
    let mut s = lines();
    let text = |x: f32, y: f32, t: &str| format!("BT /F1 8 Tf {x} {y} Td ({t}) Tj ET\n");
    for c in 0..3 {
        s += &text(XS[c] + 6.0, TOP - RH + 6.0, HEADERS[c]);
    }
    for r in 0..DATA_ROWS {
        let y = TOP - RH * (r + 2) as f32 + 6.0;
        s += &text(XS[0] + 6.0, y, &(r + 1).to_string());
        s += &text(XS[1] + 6.0, y, "Rent");
        s += &text(XS[2] + 6.0, y, &format!("{},{:03}.50", page + 1, 100 + r));
    }
    s
}

fn prose(page: u32) -> String {
    format!(
        "BT /F1 10 Tf 30 350 Td (Synthetic letter for page {page}, nothing here is real.) Tj ET\nBT /F1 10 Tf 30 330 Td (Ref. 12/2024 and more words on a second line.) Tj ET\n"
    )
}

/// Pages from their content streams; `bad` page numbers point at an object that does not exist.
fn pdf_of(pages: &[String], bad: &[usize]) -> Vec<u8> {
    let n = pages.len();
    let kid = |i: usize| if bad.contains(&i) { "9999 0 R".to_string() } else { format!("{} 0 R", 4 + 2 * i) };
    let mut objs = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!("<< /Type /Pages /Kids [{}] /Count {n} >>", (0..n).map(kid).collect::<Vec<_>>().join(" ")),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    for (i, content) in pages.iter().enumerate() {
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 {PAGE_H}] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>", 5 + 2 * i));
        objs.push(format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()));
    }
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offs = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

fn mixed_pdf() -> Vec<u8> {
    let pages: Vec<String> = (0..11u32)
        .map(|i| match i {
            3 | 8 => with_text(i),
            5 => prose(i),
            7 => String::new(),
            _ => scan_like(i),
        })
        .collect();
    pdf_of(&pages, &[])
}

fn lib_dir() -> Option<PathBuf> {
    let name = if cfg!(windows) { "pdfium.dll" } else { "libpdfium.so" };
    let mut c: Vec<PathBuf> = std::env::var_os("PDFIUM_DIR").map(PathBuf::from).into_iter().collect();
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
        c.push(d.clone());
        c.extend(d.parent().map(|p| p.to_path_buf()));
    }
    c.into_iter().find(|d| d.join(name).is_file())
}

fn opts(mode: Mode, kind: SourceKind, pages: u32) -> Options {
    Options { mode, source: Source { sha256: "0".repeat(64), kind, pages, locked: false, name: Some("batches.pdf".into()) } }
}

/// How long a page took is the one thing that may differ.
fn without_times(mut d: Document) -> Document {
    for p in &mut d.pages {
        p.ms = 0;
    }
    d
}

fn in_batches(mode: Mode, bytes: &[u8], dir: &std::path::Path, limit: BatchLimit) -> (Document, Vec<GrayImage>, pipeline::harvest::HarvestStats) {
    let mut reader = Reader::open(bytes, None, dir).expect("open");
    let mut stream = Stream::new(mode);
    let mut images = Vec::new();
    loop {
        let batch = reader.next_batch(limit).expect("render");
        if batch.is_empty() {
            break;
        }
        assert!(batch.len() <= limit.pages);
        for p in stream.push(&batch, &|g| g).expect("read") {
            assert_eq!(p.i as usize, images.len(), "pages come out in order");
            images.push(p.output);
        }
    }
    let (doc, st) = stream.finish(&opts(mode, reader.kind(), reader.pages()));
    (without_times(doc), images, st)
}

#[test]
fn batches_make_the_same_document_as_all_at_once() {
    let Some(dir) = lib_dir() else {
        eprintln!("skip: pdfium not found (set PDFIUM_DIR)");
        return;
    };
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = mixed_pdf();
    let whole = pdf::decode(&bytes, None, &dir).expect("decode");
    assert_eq!(whole.pages.len(), 11);
    assert_eq!(whole.kind, SourceKind::Scan);
    let (doc, images) = convert(&whole.pages, &opts(Mode::Fast, whole.kind, 11));
    let doc = without_times(doc);

    // The fixture exercises what batching could break.
    assert_eq!(doc.pages.len(), 11);
    assert!(doc.pages.iter().any(|p| p.dpi == pdf::TEXT_DPI) && doc.pages.iter().any(|p| p.dpi == pdf::SCAN_DPI), "text and scan pages");
    let pages_of = |t: &model::Table| t.rows.iter().map(|r| r.page).collect::<std::collections::BTreeSet<_>>().len();
    assert!(doc.tables.iter().any(|t| pages_of(t) >= 3), "a table over several pages: {:?}", doc.tables.iter().map(pages_of).collect::<Vec<_>>());
    assert!(doc.flags.iter().any(|f| f.reason == "agr_disagree"), "readers disagree on some cells");
    assert!(doc.flags.iter().any(|f| f.suggestion.is_some()), "the harvest made suggestions: {:?}", doc.flags.iter().map(|f| &f.reason).collect::<Vec<_>>());
    assert!(!doc.blocks.is_empty() && !doc.pages[5].words.is_empty(), "text outside tables");
    assert!(!doc.pages[0].words.is_empty(), "table words");

    for limit in [
        BatchLimit { pages: 1, pixels: u64::MAX },
        BatchLimit { pages: 2, pixels: u64::MAX },
        BatchLimit { pages: 3, pixels: u64::MAX },
        BatchLimit { pages: 7, pixels: u64::MAX },
        BatchLimit { pages: 32, pixels: 4_000_000 },
        BatchLimit::DEFAULT,
    ] {
        let (d, imgs, st) = in_batches(Mode::Fast, &bytes, &dir, limit);
        assert_eq!(st.pages_skipped, 0);
        assert!(imgs == images, "{limit:?}: page images");
        assert_eq!(d.pages, doc.pages, "{limit:?}: pages");
        assert_eq!(d.tables, doc.tables, "{limit:?}: tables");
        assert_eq!(d.flags, doc.flags, "{limit:?}: flags");
        assert_eq!(d, doc, "{limit:?}: document");
    }
}

/// High accuracy reads every number again, from pixels kept after the page images are gone.
#[test]
fn high_accuracy_in_batches_is_the_same_document_too() {
    let Some(dir) = lib_dir() else {
        eprintln!("skip: pdfium not found (set PDFIUM_DIR)");
        return;
    };
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = mixed_pdf();
    let whole = pdf::decode(&bytes, None, &dir).expect("decode");
    let (doc, _, st) = pipeline::convert_with(&whole.pages, &opts(Mode::Accurate, whole.kind, 11), true);
    assert!(st.audited > 0, "the audit ran: {st:?}");
    let doc = without_times(doc);
    for limit in [BatchLimit { pages: 1, pixels: u64::MAX }, BatchLimit { pages: 3, pixels: u64::MAX }, BatchLimit::DEFAULT] {
        let (d, _, s) = in_batches(Mode::Accurate, &bytes, &dir, limit);
        assert_eq!((s.audited, s.audit_votes, s.audit_flags, s.pages_skipped), (st.audited, st.audit_votes, st.audit_flags, 0), "{limit:?}");
        assert_eq!(d.tables, doc.tables, "{limit:?}: tables");
        assert_eq!(d.flags, doc.flags, "{limit:?}: flags");
        assert_eq!(d, doc, "{limit:?}: document");
    }
}

/// One table over four text-layer pages with no header and one total at the end: serial | details |
/// a | b | c, and column b holds whole small numbers on the first page, so that page calls it a serial.
fn headerless_pages() -> Vec<String> {
    const EDGES: [f32; 6] = [30.0, 90.0, 140.0, 190.0, 230.0, 270.0];
    let money = |cents: u32| format!("{}.{:02}", cents / 100, cents % 100);
    let text = |c: usize, y: f32, t: &str| format!("BT /F1 8 Tf {} {y} Td ({t}) Tj ET\n", EDGES[4 - c] + 4.0);
    let mut sums = [0u32; 3];
    let mut serial = 0;
    (0..4u32)
        .map(|page| {
            let rows = 5 + usize::from(page == 3);
            let mut s = String::from("0.8 w\n");
            for r in 0..=rows {
                let y = TOP - RH * r as f32;
                s += &format!("{} {y} m {} {y} l S\n", EDGES[0], EDGES[5]);
            }
            for x in EDGES {
                s += &format!("{x} {TOP} m {x} {} l S\n", TOP - RH * rows as f32);
            }
            for r in 0..5 {
                serial += 1;
                let y = TOP - RH * (r + 1) as f32 + 6.0;
                let cents = [1_000 + 150 * serial, if page == 0 { (15 + r) * 100 } else { 500 + 25 * serial }, 3_000 + 75 * serial];
                for (sum, v) in sums.iter_mut().zip(cents) {
                    *sum += v;
                }
                let b = if page == 0 { (cents[1] / 100).to_string() } else { money(cents[1]) };
                for (c, t) in [serial.to_string(), "Rent".to_string(), money(cents[0]), b, money(cents[2])].iter().enumerate() {
                    s += &text(c, y, t);
                }
            }
            if page == 3 {
                let y = TOP - RH * 6.0 + 6.0;
                s += &text(1, y, "Total");
                for (i, v) in sums.iter().enumerate() {
                    s += &text(i + 2, y, &money(*v));
                }
            }
            s
        })
        .collect()
}

/// Whether pages continue a table is decided the moment each arrives, and the final roles at the
/// end: batches change neither, in either mode, and high accuracy still has its cells' pixels.
#[test]
fn a_headerless_table_over_several_pages_is_the_same_in_batches() {
    let Some(dir) = lib_dir() else {
        eprintln!("skip: pdfium not found (set PDFIUM_DIR)");
        return;
    };
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = pdf_of(&headerless_pages(), &[]);
    let whole = pdf::decode(&bytes, None, &dir).expect("decode");
    assert_eq!(whole.pages.len(), 4);
    for mode in [Mode::Fast, Mode::Accurate] {
        let (doc, _, st) = pipeline::convert_with(&whole.pages, &opts(mode, whole.kind, 4), true);
        let doc = without_times(doc);
        assert_eq!(doc.tables.len(), 1, "{mode:?}: {:?}", doc.flags.iter().map(|f| &f.reason).collect::<Vec<_>>());
        assert_eq!(doc.tables[0].columns.len(), 5);
        assert_eq!(doc.tables[0].columns[3].role, Role::Amount, "{:?}", doc.tables[0].columns);
        assert_eq!(doc.tables[0].rows.len(), 21);
        assert!(doc.tables[0].rows.iter().all(|r| r.cells.iter().all(|c| c.crop_ref.as_ref().is_some_and(|k| k.page == r.page))));
        assert!(!doc.flags.iter().any(|f| f.reason == "sub_mismatch"), "{mode:?}");
        for limit in [BatchLimit { pages: 1, pixels: u64::MAX }, BatchLimit { pages: 3, pixels: u64::MAX }, BatchLimit::DEFAULT] {
            let (d, _, s) = in_batches(mode, &bytes, &dir, limit);
            assert_eq!((s.audited, s.audit_votes, s.audit_flags, s.pages_skipped), (st.audited, st.audit_votes, st.audit_flags, 0), "{mode:?} {limit:?}");
            assert_eq!(d, doc, "{mode:?} {limit:?}");
        }
    }
}

#[test]
fn a_batch_stops_at_its_pixel_limit_but_always_holds_a_page() {
    let Some(dir) = lib_dir() else { return };
    let bytes = pdf_of(&[scan_like(0), scan_like(1), scan_like(2), scan_like(3)], &[]);
    let mut r = Reader::open(&bytes, None, &dir).unwrap();
    assert_eq!(r.pages(), 4);
    assert_eq!(r.next_batch(BatchLimit { pages: 9, pixels: 1 }).unwrap().len(), 1);
    assert_eq!(r.next_batch(BatchLimit { pages: 2, pixels: u64::MAX }).unwrap().iter().map(|p| p.i).collect::<Vec<_>>(), vec![1, 2]);
    let last = r.next_batch(BatchLimit::DEFAULT).unwrap();
    assert_eq!(last.iter().map(|p| p.i).collect::<Vec<_>>(), vec![3]);
    assert!(r.next_batch(BatchLimit::DEFAULT).unwrap().is_empty());
}

#[test]
fn a_page_that_cannot_be_loaded_fails_with_its_number_and_loses_nothing_silently() {
    let Some(dir) = lib_dir() else { return };
    let good = with_text(0);
    let bytes = pdf_of(&[good.clone(), good.clone(), good.clone(), good], &[2]);
    let mut r = Reader::open(&bytes, None, &dir).unwrap();
    // pdfium counts the broken page and only fails on loading it; page 4 would load fine.
    assert_eq!(r.pages(), 4);
    let mut failure = None;
    for _ in 0..4 {
        match r.next_batch(BatchLimit { pages: 1, pixels: u64::MAX }) {
            Ok(b) => assert_eq!(b.len(), 1, "never an early end"),
            Err(e) => {
                failure = Some(e);
                break;
            }
        }
    }
    assert!(matches!(&failure, Some(pdf::InputError::Corrupt(m)) if m.contains("page 3")), "{failure:?}");
    // All at once: the same rule. `pages().iter()` stopped here and returned a two-page document.
    let e = pdf::decode(&bytes, None, &dir).err().expect("no document without page 3");
    assert!(matches!(&e, pdf::InputError::Corrupt(m) if m.contains("page 3")), "{e}");
}

#[test]
fn a_reader_that_breaks_in_the_middle_fails_that_page() {
    let Some(dir) = lib_dir() else { return };
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = pdf_of(&[scan_like(0), scan_like(1), scan_like(2), scan_like(3)], &[]);
    PANIC_ON.store(2, Ordering::SeqCst);
    let result = (|| {
        let mut reader = Reader::open(&bytes, None, &dir).expect("open");
        let mut stream = Stream::new(Mode::Fast);
        let limit = BatchLimit { pages: 2, pixels: u64::MAX };
        loop {
            let batch = reader.next_batch(limit).expect("render");
            if batch.is_empty() {
                return Ok(stream.pages());
            }
            stream.push(&batch, &|g| g.width())?;
        }
    })();
    PANIC_ON.store(u32::MAX, Ordering::SeqCst);
    let e: pipeline::PageFailure = result.expect_err("no document without page 3");
    assert_eq!(e.page, 2);
    assert!(e.to_string().starts_with("page 3: panic"), "{e}");
}

#[test]
fn pages_out_of_order_are_refused() {
    let Some(dir) = lib_dir() else { return };
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = pdf_of(&[with_text(0), with_text(1), with_text(2)], &[]);
    let d = pdf::decode(&bytes, None, &dir).unwrap();
    let mut stream = Stream::new(Mode::Fast);
    stream.push(&d.pages[..1], &|_| ()).unwrap();
    let e = stream.push(&d.pages[2..], &|_| ()).err().expect("page 2 was skipped");
    assert_eq!(e.page, 1);
    assert_eq!(stream.pages(), 1);
}
