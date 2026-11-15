//! A text-layer page whose layer has no text for some of the writing outside its tables (a line or
//! a number drawn as a picture or as outlines, a pasted scan): a whole line is read like a scan,
//! never dropped as blank; ink beside layer text is read by the number readers and puts its line
//! in doubt; what cannot be read stays an open question. Fake readers stand in.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use image::{GrayImage, Luma};
use model::{Document, Engine, Hints, Mode, PageInput, Placement, Read, ReadSink, Slot, Source, SourceKind, TextChar};
use pipeline::{Options, PageData, convert};

/// What the line reader says (`None`: it fails), what v5-ar finds on the whole line, and what the
/// number readers find on ink the layer has no text for (`None`: they fail).
struct Case {
    line: Option<&'static str>,
    whole: &'static str,
    span: Option<&'static str>,
}

const SPAN: Option<&str> = Some("");

static CASE: Mutex<Option<Case>> = Mutex::new(None);
/// The case is global to this binary: one test at a time.
static ONE: Mutex<()> = Mutex::new(());
/// Line-reader jobs, to show which lines went to it.
static TEXT_JOBS: AtomicUsize = AtomicUsize::new(0);
/// The page is [`page`], with its table (not [`label_page`]).
static TABLE_PAGE: AtomicBool = AtomicBool::new(false);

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
        // Fast reads the table's dates again (no total reconciles them): the number readers see
        // what the layer says there.
        if matches!(self.0, Slot::NumA | Slot::NumB)
            && TABLE_PAGE.load(Ordering::SeqCst)
            && !page.cells.is_empty()
            && page.cells.iter().all(|j| table_text(j.bbox).is_some())
        {
            for j in page.cells {
                let raw = table_text(j.bbox).unwrap_or_default();
                out.push(j.idx, Read { reader: "fake".into(), raw: raw.into(), p_min: 0.99, alts: vec![] });
            }
            return Ok(());
        }
        let case = CASE.lock().map_err(|e| e.to_string())?;
        let c = case.as_ref().ok_or("no case")?;
        let raw = match self.0 {
            Slot::Text => {
                TEXT_JOBS.fetch_add(page.cells.len(), Ordering::SeqCst);
                c.line.ok_or("reader failed")?
            }
            Slot::NumB => c.whole,
            _ => c.span.ok_or("reader failed")?,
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

/// The table of [`page`]: column edges, top, row height, and its rows (the first is the header).
const XS: [u32; 4] = [100, 500, 800, 1100];
const Y0: u32 = 100;
const RH: u32 = 50;
const ROWS: [(&str, &str, &str); 4] =
    [("Details", "Amount", "Date"), ("Rent", "1,000.00", "03/01/2025"), ("Fees", "250.50", "15/01/2025"), ("Water", "49.50", "20/01/2025")];

/// What the page prints in the table cell at `bbox`, if it is one.
fn table_text(bbox: [u32; 4]) -> Option<&'static str> {
    let (x, y) = (bbox[0] + bbox[2] / 2, bbox[1] + bbox[3] / 2);
    if !(Y0..Y0 + ROWS.len() as u32 * RH).contains(&y) || !(XS[0]..XS[3]).contains(&x) {
        return None;
    }
    let row = ROWS[((y - Y0) / RH) as usize];
    Some(if x < XS[1] {
        row.0
    } else if x < XS[2] {
        row.1
    } else {
        row.2
    })
}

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
    TABLE_PAGE.store(true, Ordering::SeqCst);
    let mut img = GrayImage::from_pixel(1240, 1754, Luma([255]));
    let (xs, y0, rh, n) = (XS, Y0, RH, ROWS.len() as u32);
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
    for (r, (d, a, t)) in ROWS.iter().enumerate() {
        let y = y0 + r as u32 * rh + 15;
        put(xs[0] + 20, y, d);
        put(xs[1] + 20, y, a);
        if r > 0 {
            // Amounts and dates show on the page too (Fast reads them again: no total here).
            rect(&mut img, xs[1] + 20, y, 80, 18);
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
        // The long word is one solid block of ink: its text has no space a picture could hide in.
        Layer::Word => spread(LINE[0], LINE[0] + 220, "Totaldue"),
        Layer::All => {
            spread(LINE[0], LINE[0] + 220, "Totaldue");
            spread(540, 540 + 5 * 26 + 18, "125,000");
        }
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

fn open(d: &Document) -> Vec<&model::Flag> {
    d.flags.iter().filter(|f| f.is_open()).collect()
}

fn reasons(d: &Document) -> Vec<&str> {
    open(d).into_iter().map(|f| f.reason.as_str()).collect()
}

#[test]
fn a_line_missing_from_the_layer_is_read_or_flagged() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // The layer has the line: no reader is asked.
    let d = run(Case { line: Some("never asked"), whole: "", span: SPAN }, Layer::All);
    assert_eq!(lines(&d), vec!["Totaldue 125,000"], "{:#?}", d.blocks);
    assert_eq!(TEXT_JOBS.load(Ordering::SeqCst), 0);
    assert!(reasons(&d).is_empty(), "{:#?}", d.flags);
    assert_eq!(d.tables.len(), 1);
    assert_eq!(d.tables[0].rows.iter().filter(|r| r.kind == model::RowKind::Data).count(), 3, "{:#?}", d.tables[0]);

    // The defect: the layer has no text for the line, which came back as nothing, with no flag.
    let d = run(Case { line: Some("Total due 125,000"), whole: "Total due 125,000", span: SPAN }, Layer::None);
    assert_eq!(lines(&d), vec!["Total due 125,000"], "{:#?}", d.blocks);
    assert_eq!(TEXT_JOBS.load(Ordering::SeqCst), 1, "only the line the layer lacks");
    assert!(!reasons(&d).iter().any(|r| r.starts_with("pipe_text_")), "{:?}", reasons(&d));
    // The table still comes from the layer.
    assert_eq!(d.tables[0].rows[0].cells.iter().map(|c| c.raw.as_str()).collect::<Vec<_>>(), vec!["Rent", "1,000.00", "03/01/2025"]);

    // Read from the ink, its numbers get the same cross-check as a scan's.
    let d = run(Case { line: Some("Total due"), whole: "Total due 125,000", span: SPAN }, Layer::None);
    assert_eq!(lines(&d), vec!["Total due"]);
    assert!(reasons(&d).contains(&"pipe_text_number"), "{:?}", reasons(&d));

    // The line reader fails: an open flag on the line's crop, never a silent blank.
    let d = run(Case { line: None, whole: "", span: SPAN }, Layer::None);
    assert!(lines(&d).is_empty());
    let f: Vec<&model::Flag> = d.flags.iter().filter(|f| f.reason == "pipe_text_unread").collect();
    assert_eq!(f.len(), 1, "{:#?}", d.flags);
    assert!(f[0].is_open());
    let c = f[0].crop_ref.as_ref().expect("crop");
    assert!(c.bbox[1] <= LINE[1] && c.bbox[1] + c.bbox[3] >= LINE[1] + LINE[3], "{:?}", c.bbox);

    // Read from the ink and read as nothing: an open question, never a blank.
    let d = run(Case { line: Some(""), whole: "", span: SPAN }, Layer::None);
    assert!(lines(&d).is_empty());
    assert_eq!(reasons(&d), vec!["pipe_text_unread"], "{:#?}", d.flags);

    // The layer has the word, not the number beside it: the layer's text stays, the line is in
    // doubt, and what the ink reads is shown with the flag, never applied.
    let d = run(Case { line: Some("never asked"), whole: "", span: Some("125,000") }, Layer::Word);
    assert_eq!(lines(&d), vec!["Totaldue"]);
    assert_eq!(TEXT_JOBS.load(Ordering::SeqCst), 0, "only the number readers look at that ink");
    let f = open(&d);
    assert_eq!(f.iter().map(|f| f.reason.as_str()).collect::<Vec<_>>(), vec!["pipe_text_layer_ink"], "{:#?}", d.flags);
    assert_eq!(f[0].args.get("alt").map(String::as_str), Some("125,000"));
    assert_eq!(f[0].args.get("raw").map(String::as_str), Some("Totaldue"));
    assert!(f[0].suggestion.is_none(), "a line is no cell: nothing to accept");
    // Shaped like digits, read as nothing: still in doubt.
    let d = run(Case { line: Some("never asked"), whole: "", span: SPAN }, Layer::Word);
    assert_eq!(reasons(&d), vec!["pipe_text_number"], "{:#?}", d.flags);
    // No reader to look at it: in doubt.
    let d = run(Case { line: Some("never asked"), whole: "", span: None }, Layer::Word);
    assert_eq!(reasons(&d), vec!["pipe_text_number"], "{:#?}", d.flags);
}

/// What the ink beside a layer label shows.
#[derive(Clone, Copy, PartialEq)]
enum Pic {
    /// Five digit-shaped glyphs (black, or grey: a grey picture beside black text).
    Digits { grey: bool },
    /// One wide word.
    Word,
    /// A minus drawn as a path, just before digits the layer has.
    Minus,
}

/// A text-layer page with one line and no table: six label glyphs 9 px wide, 2 px apart, `ink_h`
/// tall, in the layer as "Total:" (or "125000" for `Pic::Minus`), then `space` px, then `pic`.
fn label_page(ink_h: u32, space: u32, pic: Pic) -> PageData {
    TABLE_PAGE.store(false, Ordering::SeqCst);
    let mut img = GrayImage::from_pixel(1240, 600, Luma([255]));
    let (x0, y0) = (300u32, 200u32);
    let mut chars = Vec::new();
    let label = if pic == Pic::Minus { "125000" } else { "Total:" };
    let mut x = x0;
    if pic == Pic::Minus {
        // The minus: 8 px wide, 3 px tall, at mid height, `space` px before the digits.
        rect(&mut img, x0 - space - 8, y0 + ink_h / 2, 8, 3);
    }
    for ch in label.chars() {
        rect(&mut img, x, y0, 9, ink_h);
        chars.push(TextChar { ch, bbox: [x as f32, y0 as f32, 9.0, ink_h as f32] });
        x += 11;
    }
    let mut x = x - 2 + space;
    match pic {
        Pic::Digits { grey } => {
            for _ in 0..5 {
                for yy in y0 + ink_h / 5..y0 + ink_h / 5 + ink_h * 3 / 5 {
                    for xx in x..x + 9 {
                        img.put_pixel(xx, yy, Luma([if grey { 150 } else { 0 }]));
                    }
                }
                x += 11;
            }
        }
        Pic::Word => rect(&mut img, x, y0, 140, ink_h),
        Pic::Minus => {}
    }
    PageData { i: 0, dpi: 150, image: img, chars }
}

fn run_label(case: Case, ink_h: u32, space: u32, pic: Pic) -> Document {
    *CASE.lock().expect("case") = Some(case);
    let source = Source { sha256: "0".repeat(64), kind: SourceKind::Text, pages: 1, locked: false, name: Some("t.pdf".into()) };
    convert(&[label_page(ink_h, space, pic)], &Options { mode: Mode::Fast, source }).0
}

#[test]
fn a_pictured_number_one_space_from_layer_text_is_never_silent() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let case = |span| Case { line: Some("never asked"), whole: "", span };
    // 150 dpi Arabic with marks: 28 px of ink, a 6 px word space (one ink box to `word_boxes`).
    for (ink_h, space) in [(28, 6), (22, 6), (28, 7), (22, 5)] {
        for grey in [false, true] {
            let d = run_label(case(Some("125,000")), ink_h, space, Pic::Digits { grey });
            assert_eq!(lines(&d), vec!["Total:"], "{ink_h}/{space}/{grey}");
            let f = open(&d);
            assert_eq!(f.iter().map(|f| f.reason.as_str()).collect::<Vec<_>>(), vec!["pipe_text_layer_ink"], "{ink_h}/{space}/{grey}: {:#?}", d.flags);
            assert_eq!(f[0].args.get("alt").map(String::as_str), Some("125,000"));
        }
    }
    // A minus drawn as a path before digits the layer has: the sign is in doubt.
    let d = run_label(case(Some("-")), 28, 4, Pic::Minus);
    assert_eq!(lines(&d), vec!["125000"]);
    assert_eq!(reasons(&d), vec!["pipe_text_layer_ink"], "{:#?}", d.flags);
    // A pictured word away from any number, read as no number: nothing to say.
    let d = run_label(case(Some("Paid")), 28, 6, Pic::Word);
    assert!(reasons(&d).is_empty(), "{:#?}", d.flags);
    // The same word read as a number: in doubt.
    let d = run_label(case(Some("12")), 28, 6, Pic::Word);
    assert_eq!(reasons(&d), vec!["pipe_text_layer_ink"], "{:#?}", d.flags);
}

#[test]
fn a_date_the_layer_lacks_where_the_page_shows_one_is_flagged() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let d = run_page(Case { line: Some("never asked"), whole: "", span: SPAN }, Layer::All, true);
    let t = &d.tables[0];
    let date = t.columns.iter().find(|c| c.role == model::Role::Date).expect("date column").key.clone();
    let row = &t.rows.iter().filter(|r| r.kind == model::RowKind::Data).nth(1).expect("row");
    assert_eq!(row.cell(&date).map(|c| c.raw.as_str()), Some(""), "never a guessed value");
    let f: Vec<&model::Flag> = d.flags.iter().filter(|f| f.is_open()).collect();
    assert_eq!(f.iter().map(|f| f.reason.as_str()).collect::<Vec<_>>(), vec!["pipe_cell_no_layer"], "{f:#?}");
    assert_eq!(f[0].cell.as_deref(), Some(format!("{}/{}/{date}", t.id, row.id).as_str()));
    // With the date in the layer: nothing to say.
    let d = run_page(Case { line: Some("never asked"), whole: "", span: SPAN }, Layer::All, false);
    assert!(reasons(&d).is_empty(), "{:?}", reasons(&d));
}

#[test]
fn reason_texts_exist_in_both_languages() {
    for key in ["pipe_text_unread", "pipe_cell_no_layer", "pipe_text_layer_ink"] {
        let r = model::REASONS.iter().flat_map(|s| s.iter()).find(|r| r.key == key).expect(key);
        assert!(!r.ar.is_empty() && !r.en.is_empty(), "{key}");
    }
    let r = model::REASONS.iter().flat_map(|s| s.iter()).find(|r| r.key == "pipe_text_unread").expect("reason");
    assert!(r.ar.contains("{page}") && r.en.contains("{page}"));
}
