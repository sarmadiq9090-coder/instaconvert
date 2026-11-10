//! A text-layer page whose layer has no text for a line outside its tables (text drawn as a
//! picture or as outlines, a pasted scan): the line is read like a scan, never dropped as blank,
//! and when it cannot be read it stays an open question. Fake readers stand in.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use image::{GrayImage, Luma};
use model::{Document, Engine, Hints, Mode, PageInput, Placement, Read, ReadSink, Slot, Source, SourceKind, TextChar};
use pipeline::{Options, PageData, convert};

/// What the line reader says (`None`: it fails), and what v5-ar finds on the whole line.
struct Case {
    line: Option<&'static str>,
    whole: &'static str,
}

static CASE: Mutex<Option<Case>> = Mutex::new(None);
/// The case is global to this binary: one test at a time.
static ONE: Mutex<()> = Mutex::new(());
/// Line-reader jobs, to show which lines went to it.
static TEXT_JOBS: AtomicUsize = AtomicUsize::new(0);

struct Fake(Slot);

impl Engine for Fake {
    fn id(&self) -> &'static str {
        "fake"
    }
    fn placement(&self) -> Placement {
        Placement::Worker
    }
    fn slot(&self) -> Slot {
        self.0
    }
    fn read(&self, page: &PageInput<'_>, _: &Hints, out: &mut dyn ReadSink) -> Result<(), String> {
        let case = CASE.lock().map_err(|e| e.to_string())?;
        let c = case.as_ref().ok_or("no case")?;
        let raw = match self.0 {
            Slot::Text => {
                TEXT_JOBS.fetch_add(page.cells.len(), Ordering::SeqCst);
                c.line.ok_or("reader failed")?
            }
            Slot::NumB => c.whole,
            _ => "",
        };
        for j in page.cells {
            out.push(j.idx, Read { reader: "fake".into(), raw: raw.into(), p_min: 0.99, alts: vec![] });
        }
        Ok(())
    }
}

#[linkme::distributed_slice(model::ENGINES)]
static TEXT: &'static dyn Engine = &Fake(Slot::Text);
#[linkme::distributed_slice(model::ENGINES)]
static NUM_A: &'static dyn Engine = &Fake(Slot::NumA);
#[linkme::distributed_slice(model::ENGINES)]
static NUM_B: &'static dyn Engine = &Fake(Slot::NumB);
#[linkme::distributed_slice(model::ENGINES)]
static INDIC_A: &'static dyn Engine = &Fake(Slot::IndicA);
#[linkme::distributed_slice(model::ENGINES)]
static INDIC_B: &'static dyn Engine = &Fake(Slot::IndicB);

fn rect(g: &mut GrayImage, x0: u32, y0: u32, w: u32, h: u32) {
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            g.put_pixel(x, y, Luma([0]));
        }
    }
}

const LINE: [u32; 4] = [300, 900, 400, 30];

/// How much of the line below the table the layer has text for.
#[derive(Clone, Copy, PartialEq)]
enum Layer {
    /// Nothing: the whole line is a picture.
    None,
    /// Its word only: the number beside it is a picture.
    Word,
    /// All of it.
    All,
}

/// A ruled three-column table with its text in the layer and its dates also drawn on the page,
/// and below it one line of ink: a long word and six digit-shaped glyphs. `date_gap`: the layer
/// has no text for the second row's date.
fn page(layer: Layer, date_gap: bool) -> PageData {
    let mut img = GrayImage::from_pixel(1240, 1754, Luma([255]));
    let (xs, y0, rh, n) = ([100u32, 500, 800, 1100], 100u32, 50u32, 4u32);
    for r in 0..=n {
        rect(&mut img, xs[0], y0 + r * rh, xs[3] - xs[0] + 2, 2);
    }
    for &x in &xs {
        rect(&mut img, x, y0, 2, n * rh + 2);
    }
    let mut chars = Vec::new();
    let mut put = |x: u32, y: u32, visual: &str| {
        for (i, ch) in visual.chars().enumerate() {
            chars.push(TextChar { ch, bbox: [x as f32 + 10.0 * i as f32, y as f32, 9.0, 18.0] });
        }
    };
    let rows = [("Details", "Amount", "Date"), ("Rent", "1,000.00", "03/01/2025"), ("Fees", "250.50", "15/01/2025"), ("Water", "49.50", "20/01/2025")];
    for (r, (d, a, t)) in rows.iter().enumerate() {
        let y = y0 + r as u32 * rh + 15;
        put(xs[0] + 20, y, d);
        put(xs[1] + 20, y, a);
        if r > 0 {
            rect(&mut img, xs[2] + 20, y, 100, 18);
        }
        if !(date_gap && r == 2) {
            put(xs[2] + 20, y, t);
        }
    }
    rect(&mut img, LINE[0], LINE[1], 220, LINE[3]);
    for i in 0..6u32 {
        rect(&mut img, 540 + i * 26, LINE[1], 18, LINE[3]);
    }
    // The layer's characters spread over [x0, x1).
    let mut spread = |x0: u32, x1: u32, text: &str| {
        let n = text.chars().count() as f32;
        let w = (x1 - x0) as f32 / n;
        for (i, ch) in text.chars().enumerate() {
            chars.push(TextChar { ch, bbox: [x0 as f32 + w * i as f32, (LINE[1] + 6) as f32, w * 0.9, 18.0] });
        }
    };
    match layer {
        Layer::None => {}
        Layer::Word => spread(LINE[0], LINE[0] + 220, "Total due"),
        Layer::All => spread(LINE[0], LINE[0] + LINE[2], "Total due 125,000"),
    }
    PageData { i: 0, dpi: 150, image: img, chars }
}

fn run_page(case: Case, layer: Layer, date_gap: bool) -> Document {
    *CASE.lock().expect("case") = Some(case);
    TEXT_JOBS.store(0, Ordering::SeqCst);
    let source = Source { sha256: "0".repeat(64), kind: SourceKind::Text, pages: 1, locked: false, name: Some("t.pdf".into()) };
    convert(&[page(layer, date_gap)], &Options { mode: Mode::Fast, source }).0
}

fn run(case: Case, layer: Layer) -> Document {
    run_page(case, layer, false)
}

fn lines(d: &Document) -> Vec<&str> {
    d.blocks.iter().filter(|b| b.table.is_none()).flat_map(|b| b.text.lines()).collect()
}

fn reasons(d: &Document) -> Vec<&str> {
    d.flags.iter().filter(|f| f.is_open()).map(|f| f.reason.as_str()).collect()
}

#[test]
fn a_line_missing_from_the_layer_is_read_or_flagged() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // The layer has the line: no reader is asked.
    let d = run(Case { line: Some("never asked"), whole: "" }, Layer::All);
    assert_eq!(lines(&d), vec!["Total due 125,000"], "{:#?}", d.blocks);
    assert_eq!(TEXT_JOBS.load(Ordering::SeqCst), 0);
    assert_eq!(d.tables.len(), 1);
    assert_eq!(d.tables[0].rows.iter().filter(|r| r.kind == model::RowKind::Data).count(), 3, "{:#?}", d.tables[0]);

    // The defect: the layer has no text for the line, which came back as nothing, with no flag.
    let d = run(Case { line: Some("Total due 125,000"), whole: "Total due 125,000" }, Layer::None);
    assert_eq!(lines(&d), vec!["Total due 125,000"], "{:#?}", d.blocks);
    assert_eq!(TEXT_JOBS.load(Ordering::SeqCst), 1, "only the line the layer lacks");
    assert!(!reasons(&d).iter().any(|r| r.starts_with("pipe_text_")), "{:?}", reasons(&d));
    // The table still comes from the layer.
    assert_eq!(d.tables[0].rows[0].cells.iter().map(|c| c.raw.as_str()).collect::<Vec<_>>(), vec!["Rent", "1,000.00", "03/01/2025"]);

    // Read from the ink, its numbers get the same cross-check as a scan's.
    let d = run(Case { line: Some("Total due"), whole: "Total due 125,000" }, Layer::None);
    assert_eq!(lines(&d), vec!["Total due"]);
    assert!(reasons(&d).contains(&"pipe_text_number"), "{:?}", reasons(&d));

    // The line reader fails: an open flag on the line's crop, never a silent blank.
    let d = run(Case { line: None, whole: "" }, Layer::None);
    assert!(lines(&d).is_empty());
    let f: Vec<&model::Flag> = d.flags.iter().filter(|f| f.reason == "pipe_text_unread").collect();
    assert_eq!(f.len(), 1, "{:#?}", d.flags);
    assert!(f[0].is_open());
    let c = f[0].crop_ref.as_ref().expect("crop");
    assert!(c.bbox[1] <= LINE[1] && c.bbox[1] + c.bbox[3] >= LINE[1] + LINE[3], "{:?}", c.bbox);

    // The layer has the word, not the number beside it: the layer's text stays, and the number
    // the ink shows puts the line in doubt.
    let d = run(Case { line: Some("Total due 125,000"), whole: "" }, Layer::Word);
    assert_eq!(lines(&d), vec!["Total due"]);
    assert_eq!(TEXT_JOBS.load(Ordering::SeqCst), 1);
    assert_eq!(reasons(&d), vec!["pipe_text_number"], "{:#?}", d.flags);
    // The ink there is letters: nothing to say.
    let d = run(Case { line: Some("Total due now"), whole: "" }, Layer::Word);
    assert!(reasons(&d).is_empty(), "{:?}", reasons(&d));
    // No reader to look at it: in doubt.
    let d = run(Case { line: None, whole: "" }, Layer::Word);
    assert_eq!(reasons(&d), vec!["pipe_text_number"], "{:#?}", d.flags);
}

#[test]
fn a_date_the_layer_lacks_where_the_page_shows_one_is_flagged() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let d = run_page(Case { line: Some("never asked"), whole: "" }, Layer::All, true);
    let t = &d.tables[0];
    let date = t.columns.iter().find(|c| c.role == model::Role::Date).expect("date column").key.clone();
    let row = &t.rows.iter().filter(|r| r.kind == model::RowKind::Data).nth(1).expect("row");
    assert_eq!(row.cell(&date).map(|c| c.raw.as_str()), Some(""), "never a guessed value");
    let f: Vec<&model::Flag> = d.flags.iter().filter(|f| f.is_open()).collect();
    assert_eq!(f.iter().map(|f| f.reason.as_str()).collect::<Vec<_>>(), vec!["pipe_cell_no_layer"], "{f:#?}");
    assert_eq!(f[0].cell.as_deref(), Some(format!("{}/{}/{date}", t.id, row.id).as_str()));
    // With the date in the layer: nothing to say.
    let d = run_page(Case { line: Some("never asked"), whole: "" }, Layer::All, false);
    assert!(reasons(&d).is_empty(), "{:?}", reasons(&d));
}

#[test]
fn reason_texts_exist_in_both_languages() {
    for key in ["pipe_text_unread", "pipe_cell_no_layer"] {
        let r = model::REASONS.iter().flat_map(|s| s.iter()).find(|r| r.key == key).expect(key);
        assert!(!r.ar.is_empty() && !r.en.is_empty(), "{key}");
    }
    let r = model::REASONS.iter().flat_map(|s| s.iter()).find(|r| r.key == "pipe_text_unread").expect("reason");
    assert!(r.ar.contains("{page}") && r.en.contains("{page}"));
}
