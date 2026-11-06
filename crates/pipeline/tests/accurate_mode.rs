//! What high accuracy does that fast does not, cell by cell: a second reader for numbers fast
//! reads once, and a third read that can flag what two readers agreed on. It never changes a value.
//! Fake engines make each case exact and need no models.

extern crate check_agreement;
extern crate check_numbers;

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};

use image::{GrayImage, Luma};
use linkme::distributed_slice;
use model::{Document, ENGINES, Engine, Hints, Mode, PageInput, Placement, Read, ReadSink, Role, Slot, Source, SourceKind, TextChar};
use pipeline::{Options, PageData, convert, convert_with};

/// Grid columns, left to right: amount | details. English headers: left-to-right logical order.
const XS: [u32; 3] = [100, 500, 1000];
const Y0: u32 = 100;
const RH: u32 = 60;
const ROWS: u32 = 24;
/// The row whose amount both readers (or the text layer) get wrong. 0 is the header.
const ODD_ROW: u32 = 7;
/// The row whose details cell holds nothing but a number.
const NUMBER_IN_TEXT_ROW: u32 = 3;

const PLAIN: u8 = 0;
/// Reader B misreads the number in the details column.
const SECOND_READER_DIFFERS: u8 = 1;
/// On `ODD_ROW` wide blocks are printed and both number readers say what thin bars mean.
const READERS_SHARE_A_MISTAKE: u8 = 2;
/// Both number readers disagree with the text reader on the number in the details column.
const NUMBER_READERS_DIFFER: u8 = 3;

static CASE: AtomicU8 = AtomicU8::new(PLAIN);
static NUM_READS: AtomicUsize = AtomicUsize::new(0);
static NUM_READERS_ON: AtomicBool = AtomicBool::new(true);
/// The cases share the fake engines: one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

fn row_of(bbox: [u32; 4]) -> u32 {
    (bbox[1] + bbox[3] / 2).saturating_sub(Y0) / RH
}

fn is_details(bbox: [u32; 4]) -> bool {
    bbox[0] + bbox[2] / 2 >= XS[1]
}

/// What a row's amount cell prints: mostly thin bars, and enough wide blocks to read those too.
fn amount_of(row: u32) -> &'static str {
    if row % 4 == 1 { "22" } else { "11" }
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
    fn available(&self) -> bool {
        NUM_READERS_ON.load(Ordering::SeqCst) || !matches!(self.slot, Slot::NumA | Slot::NumB)
    }
    fn read(&self, page: &PageInput<'_>, _: &Hints, out: &mut dyn ReadSink) -> Result<(), String> {
        if matches!(self.slot, Slot::NumA | Slot::NumB) {
            NUM_READS.fetch_add(page.cells.len(), Ordering::SeqCst);
        }
        let case = CASE.load(Ordering::SeqCst);
        for j in page.cells {
            let (row, details) = (row_of(j.bbox), is_details(j.bbox));
            let raw = match self.slot {
                // Indic readers on Western glyphs: noise, so the page is Western.
                Slot::IndicA => "٥",
                Slot::IndicB => "٨",
                _ if row == 0 && details => "Details",
                _ if row == 0 => "Amount",
                _ if details && row != NUMBER_IN_TEXT_ROW => "stationery",
                _ if details && self.slot == Slot::NumB && case == SECOND_READER_DIFFERS => "1099",
                _ if details && self.slot != Slot::Text && case == NUMBER_READERS_DIFFER => "1099",
                _ if details => "1002",
                _ if case == READERS_SHARE_A_MISTAKE && row == ODD_ROW => "11",
                _ => amount_of(row),
            };
            let p = if matches!(self.slot, Slot::IndicA | Slot::IndicB) { 0.6 } else { 0.99 };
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

/// Glyphs the page's own templates can tell apart: `1` a thin bar, `2` a wide block.
fn draw(img: &mut GrayImage, x0: u32, y0: u32, text: &str) {
    for (i, ch) in text.chars().enumerate() {
        rect(img, x0 + 40 + i as u32 * 50, y0 + 15, if ch == '1' { 6 } else { 30 }, 30);
    }
}

/// A ruled page (lines thick enough for the deskew to see). `printed(row)` is drawn in the amount column; the details column gets a blob,
/// so the number readers have something to read there.
fn ruled(printed: &dyn Fn(u32) -> &'static str) -> GrayImage {
    let rows = ROWS + 1;
    let mut img = GrayImage::from_pixel(1240, Y0 + rows * RH + 100, Luma([255]));
    for r in 0..=rows {
        rect(&mut img, XS[0], Y0 + r * RH, XS[2] - XS[0] + 5, 5);
    }
    for &x in &XS {
        rect(&mut img, x, Y0, 5, rows * RH + 5);
    }
    for r in 0..rows {
        let y = Y0 + r * RH;
        draw(&mut img, XS[0], y, printed(r));
        rect(&mut img, XS[1] + 40, y + 20, 90, 20);
    }
    img
}

fn scan() -> PageData {
    let shared = CASE.load(Ordering::SeqCst) == READERS_SHARE_A_MISTAKE;
    let printed = move |r: u32| if shared && r == ODD_ROW { "22" } else { amount_of(r) };
    PageData { i: 0, dpi: 300, image: ruled(&printed), chars: vec![] }
}

/// A text-layer page: the same picture, and in the layer the same words, except that
/// `layer_amount` may say something else than the page shows.
fn text_pdf(layer_amount: &dyn Fn(u32) -> String, blank_row: Option<u32>) -> PageData {
    let mut image = ruled(&amount_of);
    if let Some(r) = blank_row {
        let y = Y0 + r * RH;
        for yy in y + 5..y + RH - 5 {
            for x in XS[0] + 5..XS[1] - 5 {
                image.put_pixel(x, yy, Luma([255]));
            }
        }
    }
    let mut chars = Vec::new();
    let mut put = |r: u32, c: usize, s: &str| {
        for (i, ch) in s.chars().enumerate() {
            chars.push(TextChar { ch, bbox: [(XS[c] + 40 + i as u32 * 10) as f32, (Y0 + r * RH + 20) as f32, 9.0, 18.0] });
        }
    };
    put(0, 0, "Amount");
    put(0, 1, "Details");
    for r in 1..=ROWS {
        put(r, 0, &layer_amount(r));
        put(r, 1, if r == NUMBER_IN_TEXT_ROW { "1002" } else { "stationery" });
    }
    PageData { i: 0, dpi: 150, image, chars }
}

fn go(p: PageData, mode: Mode, kind: SourceKind) -> Document {
    NUM_READS.store(0, Ordering::SeqCst);
    convert(&[p], &Options { mode, source: Source { sha256: "0".repeat(64), kind, pages: 1, locked: false, name: None } }).0
}

fn scanned(case: u8, mode: Mode) -> Document {
    CASE.store(case, Ordering::SeqCst);
    go(scan(), mode, SourceKind::Scan)
}

fn flags_of<'a>(d: &'a Document, reason: &str) -> Vec<&'a str> {
    d.flags.iter().filter(|f| f.is_open() && f.reason == reason).filter_map(|f| f.cell.as_deref()).collect()
}

fn reads_at(d: &Document, row: u32, col: &str) -> Vec<String> {
    d.tables[0].rows[row as usize - 1].cell(col).unwrap().reads.iter().map(|r| r.reader.clone()).collect()
}

fn raw_at(d: &Document, row: u32, col: &str) -> String {
    d.tables[0].rows[row as usize - 1].cell(col).unwrap().raw.clone()
}

fn amount_key(row: u32) -> String {
    format!("t0/r{}/amount", row - 1)
}

const AGREED: &str = "the text layer says what the page shows";

/// A blank number cell in a text layer must say whether the page shows anything there.
#[test]
fn a_blank_in_the_text_layer_is_told_apart_from_ink_with_no_text() {
    let _g = lock();
    let layer = |r: u32| if r == 2 { String::new() } else { amount_of(r).to_string() };
    let d = go(text_pdf(&layer, None), Mode::Fast, SourceKind::Text);
    assert_eq!(reads_at(&d, 2, "amount"), vec!["text-layer-ink"], "ink on the page, no text in the layer");
    assert_eq!(raw_at(&d, 2, "amount"), "");
    let d = go(text_pdf(&layer, Some(2)), Mode::Fast, SourceKind::Text);
    assert!(reads_at(&d, 2, "amount").is_empty(), "nothing on the page and nothing in the layer");
}

#[test]
fn a_text_layer_is_read_again_only_in_high_accuracy() {
    let _g = lock();
    CASE.store(PLAIN, Ordering::SeqCst);
    NUM_READERS_ON.store(true, Ordering::SeqCst);
    let layer = |r: u32| amount_of(r).to_string();
    let d = go(text_pdf(&layer, None), Mode::Fast, SourceKind::Text);
    assert_eq!(NUM_READS.load(Ordering::SeqCst), 0, "fast trusts the layer");
    assert_eq!(reads_at(&d, 1, "amount"), ["text-layer"]);
    let d = go(text_pdf(&layer, None), Mode::Accurate, SourceKind::Text);
    // Two readers for each amount and for the one details cell that holds a number.
    assert_eq!(NUM_READS.load(Ordering::SeqCst), 2 * (ROWS as usize + 1));
    for r in 1..=ROWS {
        assert_eq!(reads_at(&d, r, "amount"), ["text-layer", "fake-num-a", "fake-num-b"], "row {r}");
        assert_eq!(raw_at(&d, r, "amount"), amount_of(r), "the layer stays the value");
    }
    assert_eq!(reads_at(&d, NUMBER_IN_TEXT_ROW, "details"), ["text-layer", "fake-num-a", "fake-num-b"]);
    assert_eq!(reads_at(&d, 1, "details"), ["text-layer"], "a word is not a number");
    assert!(flags_of(&d, "pipe_second_read").is_empty(), "{AGREED}: {:?}", d.flags);
    assert!(flags_of(&d, "pipe_third_read").is_empty(), "{AGREED}: {:?}", d.flags);
}

#[test]
fn a_wrong_digit_in_the_text_layer_is_flagged_only_in_high_accuracy() {
    let _g = lock();
    CASE.store(PLAIN, Ordering::SeqCst);
    NUM_READERS_ON.store(true, Ordering::SeqCst);
    let layer = |r: u32| if r == ODD_ROW { "12".to_string() } else { amount_of(r).to_string() };
    let d = go(text_pdf(&layer, None), Mode::Fast, SourceKind::Text);
    assert!(d.flags.iter().filter(|f| f.is_open()).all(|f| f.cell.as_deref() != Some(amount_key(ODD_ROW).as_str())), "{:?}", d.flags);
    let d = go(text_pdf(&layer, None), Mode::Accurate, SourceKind::Text);
    assert_eq!(flags_of(&d, "pipe_second_read"), [amount_key(ODD_ROW)], "{:?}", d.flags);
    assert_eq!(raw_at(&d, ODD_ROW, "amount"), "12", "flagged, never corrected");
    let f = d.flags.iter().find(|f| f.reason == "pipe_second_read").unwrap();
    assert_eq!((f.args["a"].as_str(), f.args["b"].as_str()), ("12", amount_of(ODD_ROW)));
    assert_eq!(f.severity, model::Severity::Error);
}

#[test]
fn a_number_in_the_layer_that_does_not_show_on_the_page_is_flagged() {
    let _g = lock();
    CASE.store(PLAIN, Ordering::SeqCst);
    NUM_READERS_ON.store(true, Ordering::SeqCst);
    let layer = |r: u32| amount_of(r).to_string();
    let p = text_pdf(&layer, Some(ODD_ROW));
    let d = go(p, Mode::Accurate, SourceKind::Text);
    assert_eq!(flags_of(&d, "pipe_text_unseen"), [amount_key(ODD_ROW)], "{:?}", d.flags);
    let d = go(text_pdf(&layer, Some(ODD_ROW)), Mode::Fast, SourceKind::Text);
    assert!(flags_of(&d, "pipe_text_unseen").is_empty());
}

#[test]
fn high_accuracy_without_its_readers_says_so_and_still_converts() {
    let _g = lock();
    CASE.store(PLAIN, Ordering::SeqCst);
    NUM_READERS_ON.store(false, Ordering::SeqCst);
    let layer = |r: u32| amount_of(r).to_string();
    let d = go(text_pdf(&layer, None), Mode::Accurate, SourceKind::Text);
    NUM_READERS_ON.store(true, Ordering::SeqCst);
    let slots: Vec<&str> = d.flags.iter().filter(|f| f.reason == "pipe_second_missing").filter_map(|f| f.args.get("slot").map(String::as_str)).collect();
    // One flag: what is missing is missing for the whole document.
    assert_eq!(slots, ["NumA"], "{:?}", d.flags);
    assert!(d.flags.iter().filter(|f| f.reason == "pipe_second_missing").all(model::Flag::is_open), "the document cannot show green");
    assert!(d.flags.iter().all(|f| f.reason != "pipe_engine_missing"), "that one refuses the document: the layer was read");
    assert_eq!(raw_at(&d, 1, "amount"), amount_of(1));
}

/// Readers that are not installed are not installed on any page.
#[test]
fn a_missing_second_reader_is_one_open_flag_for_the_document() {
    let _g = lock();
    CASE.store(PLAIN, Ordering::SeqCst);
    NUM_READERS_ON.store(false, Ordering::SeqCst);
    let layer = |r: u32| amount_of(r).to_string();
    let mut pages: Vec<PageData> = (0..4).map(|_| text_pdf(&layer, None)).collect();
    for (i, p) in pages.iter_mut().enumerate() {
        p.i = i as u32;
    }
    let source = Source { sha256: "0".repeat(64), kind: SourceKind::Text, pages: 4, locked: false, name: None };
    let mut d = convert(&pages, &Options { mode: Mode::Accurate, source }).0;
    NUM_READERS_ON.store(true, Ordering::SeqCst);
    let check = |d: &Document| {
        let f: Vec<_> = d.flags.iter().filter(|f| f.reason == "pipe_second_missing").collect();
        assert_eq!(f.len(), 1, "{f:?}");
        assert!(f[0].is_open(), "the document cannot show green");
        assert_eq!(f[0].severity, model::Severity::Warn);
        assert_eq!(f[0].cell, None);
        // The exporters and Review list a flag with no cell by its page: without it, Review off drops it.
        assert_eq!(f[0].args.get("page").map(String::as_str), Some("1"));
        for lang in [model::Lang::Ar, model::Lang::En] {
            let text = model::reason_text(&f[0].reason, &f[0].args, lang);
            assert!(!text.contains('{') && !text.contains("NumA") && text.contains('1'), "{text}");
        }
    };
    check(&d);
    assert_ne!(d.summary.state, model::State::Consistent);
    pipeline::revalidate(&mut d);
    check(&d);
    let id = d.flags.iter().find(|f| f.reason == "pipe_second_missing").unwrap().id.clone();
    model::apply_decision(&mut d, &id, model::Decision::Keep).unwrap();
    pipeline::revalidate(&mut d);
    assert!(d.flags.iter().any(|f| f.reason == "pipe_second_missing" && f.status == model::FlagStatus::Kept), "a decision stays");
}

/// A saved document still shows the flags it has, one per page, in words.
#[test]
fn a_saved_document_with_a_flag_per_page_still_reads() {
    let args: std::collections::BTreeMap<String, String> = [("slot", "NumB"), ("page", "3")].map(|(k, v)| (k.to_string(), v.to_string())).into();
    for lang in [model::Lang::Ar, model::Lang::En] {
        let text = model::reason_text("pipe_second_missing", &args, lang);
        assert!(!text.contains('{') && !text.contains("NumB") && text.contains('3'), "{text}");
    }
}

#[test]
fn a_number_in_a_text_column_of_a_scan_gets_a_second_reader_only_in_high_accuracy() {
    let _g = lock();
    NUM_READERS_ON.store(true, Ordering::SeqCst);
    let d = scanned(PLAIN, Mode::Fast);
    assert_eq!(reads_at(&d, NUMBER_IN_TEXT_ROW, "details"), ["fake-text"]);
    let d = scanned(PLAIN, Mode::Accurate);
    assert_eq!(reads_at(&d, NUMBER_IN_TEXT_ROW, "details"), ["fake-text", "fake-num-a", "fake-num-b"]);
    assert!(flags_of(&d, "pipe_second_read").is_empty(), "{:?}", d.flags);
    // One of the two sides with the text reader: no flag.
    let d = scanned(SECOND_READER_DIFFERS, Mode::Accurate);
    assert!(flags_of(&d, "pipe_second_read").is_empty(), "{:?}", d.flags);
    assert_eq!(raw_at(&d, NUMBER_IN_TEXT_ROW, "details"), "1002");
    // Neither does: a warning, since this number is in no total, and the value stays.
    let d = scanned(NUMBER_READERS_DIFFER, Mode::Accurate);
    assert_eq!(flags_of(&d, "pipe_second_read"), [format!("t0/r{}/details", NUMBER_IN_TEXT_ROW - 1)], "{:?}", d.flags);
    assert_eq!(d.flags.iter().find(|f| f.reason == "pipe_second_read").unwrap().severity, model::Severity::Warn);
    assert_eq!(raw_at(&d, NUMBER_IN_TEXT_ROW, "details"), "1002");
    let d = scanned(NUMBER_READERS_DIFFER, Mode::Fast);
    assert!(flags_of(&d, "pipe_second_read").is_empty());
}

#[test]
fn every_scanned_number_has_both_readers_in_either_mode() {
    let _g = lock();
    NUM_READERS_ON.store(true, Ordering::SeqCst);
    for mode in [Mode::Fast, Mode::Accurate] {
        let d = scanned(PLAIN, mode);
        for r in 1..=ROWS {
            assert_eq!(reads_at(&d, r, "amount"), ["fake-num-a", "fake-num-b"], "{mode:?}");
        }
    }
}

/// The same scan where two readers share a mistake: the third read tells the modes apart.
#[test]
fn agreeing_readers_are_questioned_only_in_high_accuracy() {
    let _g = lock();
    NUM_READERS_ON.store(true, Ordering::SeqCst);
    let fast = scanned(READERS_SHARE_A_MISTAKE, Mode::Fast);
    assert!(fast.flags.iter().filter(|f| f.is_open()).all(|f| f.cell.as_deref() != Some(amount_key(ODD_ROW).as_str())), "{:?}", fast.flags);
    let accurate = scanned(READERS_SHARE_A_MISTAKE, Mode::Accurate);
    assert_eq!(flags_of(&accurate, "pipe_third_read"), [amount_key(ODD_ROW)], "{:?}", accurate.flags);
    // No value differs between the modes.
    for r in 1..=ROWS {
        assert_eq!(raw_at(&fast, r, "amount"), raw_at(&accurate, r, "amount"));
    }
    assert_eq!(raw_at(&accurate, ODD_ROW, "amount"), "11", "never corrected");
    // The stats the gate reports.
    CASE.store(READERS_SHARE_A_MISTAKE, Ordering::SeqCst);
    let src = Source { sha256: "0".repeat(64), kind: SourceKind::Scan, pages: 1, locked: false, name: None };
    let (_, _, st) = convert_with(&[scan()], &Options { mode: Mode::Accurate, source: src.clone() }, true);
    assert_eq!(st.audit_flags, 1);
    assert_eq!(st.audited, ROWS);
    let (_, _, st) = convert_with(&[scan()], &Options { mode: Mode::Fast, source: src }, true);
    assert_eq!((st.audited, st.audit_flags), (0, 0));
}

/// A clean page: high accuracy adds reads, not work for the user.
#[test]
fn a_clean_scan_stays_clean_in_high_accuracy() {
    let _g = lock();
    NUM_READERS_ON.store(true, Ordering::SeqCst);
    let d = scanned(PLAIN, Mode::Accurate);
    let open: Vec<_> = d.flags.iter().filter(|f| f.is_open() && matches!(f.reason.as_str(), "pipe_second_read" | "pipe_third_read")).collect();
    assert!(open.is_empty(), "{open:?}");
    let t = &d.tables[0];
    assert_eq!(t.columns.iter().map(|c| c.role).collect::<Vec<_>>(), [Role::Amount, Role::Details]);
}
