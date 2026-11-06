//! Ink a text layer does not cover goes to the line readers. Fake readers stand in, and say what
//! the case gives for the line their box is on. Synthetic data only.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use image::{GrayImage, Luma};
use model::{Document, Engine, Flag, Hints, Mode, PageInput, Placement, Read, ReadSink, Slot, Source, SourceKind, State, TextChar};
use pipeline::{Options, PageData, convert, ink_stats};

/// What the readers give for the line at `y`.
#[derive(Clone, Copy)]
struct Ink {
    y: u32,
    /// The line reader's text and confidence.
    line: (&'static str, f32),
    /// The second reader of a whole line, and its confidence.
    whole: (&'static str, f32),
}

static CASE: Mutex<Vec<Ink>> = Mutex::new(Vec::new());
static CALLS: AtomicUsize = AtomicUsize::new(0);
/// The case and the call count are global to this binary.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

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
        CALLS.fetch_add(1, Ordering::SeqCst);
        let case = CASE.lock().map_err(|e| e.to_string())?;
        for j in page.cells {
            let ink = case.iter().find(|i| i.y >= j.bbox[1].saturating_sub(5) && i.y <= j.bbox[1] + j.bbox[3]);
            let (raw, p) = match (ink, self.0) {
                (Some(i), Slot::Text) => i.line,
                (Some(i), Slot::NumB) => i.whole,
                _ => ("", 0.0),
            };
            out.push(j.idx, Read { reader: "fake".into(), raw: raw.into(), p_min: p, alts: vec![] });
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

fn blank() -> PageData {
    PageData { i: 0, dpi: 150, image: GrayImage::from_pixel(1240, 1754, Luma([255])), chars: vec![] }
}

/// `visual`, left to right, in the layer at (x0, y0), with ink under every glyph. Returns its end.
fn layer(p: &mut PageData, x0: u32, y0: u32, visual: &str) -> u32 {
    let mut x = x0;
    for ch in visual.chars() {
        p.chars.push(TextChar { ch, bbox: [x as f32, y0 as f32, 18.0, 30.0] });
        if ch != ' ' {
            for y in y0..y0 + 30 {
                for xx in x + 2..x + 16 {
                    p.image.put_pixel(xx, y, Luma([0]));
                }
            }
        }
        x += 20;
    }
    x
}

/// Glyphs of ink with no layer under them. Returns their end.
fn picture(p: &mut PageData, x0: u32, y0: u32, n: u32) -> u32 {
    for i in 0..n {
        for y in y0..y0 + 30 {
            for x in x0 + i * 26..x0 + i * 26 + 18 {
                p.image.put_pixel(x, y, Luma([0]));
            }
        }
    }
    x0 + n * 26
}

fn rev(s: &str) -> String {
    s.chars().rev().collect()
}

/// A line of layer text far above the rest, so the page is a text page.
fn text_page() -> PageData {
    let mut p = blank();
    layer(&mut p, 200, 100, "Synthetic statement of account");
    p
}

fn run(p: PageData, ink: &[Ink]) -> (Document, usize) {
    *CASE.lock().expect("case") = ink.to_vec();
    CALLS.store(0, Ordering::SeqCst);
    let source = Source { sha256: "0".repeat(64), kind: SourceKind::Text, pages: 1, locked: false, name: None };
    let (d, _) = convert(&[p], &Options { mode: Mode::Fast, source });
    (d, CALLS.load(Ordering::SeqCst))
}

fn lines(d: &Document) -> Vec<&str> {
    d.blocks.iter().filter(|b| b.table.is_none()).flat_map(|b| b.text.lines()).collect()
}

fn open<'a>(d: &'a Document, reason: &str) -> Vec<&'a Flag> {
    d.flags.iter().filter(|f| f.is_open() && f.reason == reason).collect()
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

const TOP: &str = "Synthetic statement of account";
const FROM_INK: &str = "pipe_text_from_ink";
const NOT_READ: &str = "pipe_text_not_in_layer";
const NUMBER: &str = "pipe_text_number";

#[test]
fn a_page_the_layer_covers_calls_no_reader() {
    let _g = lock();
    let mut p = text_page();
    layer(&mut p, 200, 800, "Total due 1,300.00 IQD");
    let (d, calls) = run(p, &[]);
    assert_eq!(calls, 0);
    assert_eq!(lines(&d), [TOP, "Total due 1,300.00 IQD"]);
    assert!(d.flags.iter().all(|f| !f.is_open()), "{:#?}", d.flags);
    assert_eq!(d.summary.state, State::Document);
}

#[test]
fn a_pictured_number_is_read_shown_and_flagged_even_when_the_readers_agree() {
    let _g = lock();
    let mut p = text_page();
    picture(&mut p, 300, 800, 6);
    let (d, calls) = run(p, &[Ink { y: 800, line: ("2,675,200.00", 0.99), whole: ("2,675,200.00", 0.99) }]);
    assert!(calls > 0);
    assert_eq!(lines(&d), [TOP, "2,675,200.00"]);
    let f = open(&d, FROM_INK);
    assert_eq!(f.len(), 1, "{:#?}", d.flags);
    assert_eq!(f[0].args.get("raw").map(String::as_str), Some("2,675,200.00"));
    assert!(f[0].crop_ref.is_some());
    assert!(open(&d, NOT_READ).is_empty());
    assert_eq!(d.summary.state, State::Open);
}

#[test]
fn readers_that_disagree_on_a_pictured_number_raise_the_number_flag() {
    let _g = lock();
    let mut p = text_page();
    picture(&mut p, 300, 800, 6);
    let (d, _) = run(p, &[Ink { y: 800, line: ("1,000.00", 0.99), whole: ("7,000.00", 0.99) }]);
    assert_eq!(lines(&d), [TOP, "1,000.00"]);
    assert_eq!(open(&d, NUMBER).len(), 1, "{:#?}", d.flags);
    assert!(open(&d, FROM_INK).is_empty(), "one number flag for one line");
}

#[test]
fn a_number_only_the_second_reader_sees_stays_visible() {
    let _g = lock();
    let mut p = text_page();
    picture(&mut p, 300, 800, 6);
    let (d, _) = run(p, &[Ink { y: 800, line: ("", 0.0), whole: ("1,000.00", 0.9) }]);
    assert_eq!(lines(&d), [TOP, "1,000.00"]);
    assert_eq!(open(&d, NUMBER).len(), 1, "{:#?}", d.flags);
    assert_eq!(open(&d, NUMBER)[0].args.get("raw").map(String::as_str), Some("1,000.00"));
}

#[test]
fn a_digit_read_with_little_confidence_is_not_thrown_away() {
    let _g = lock();
    let mut p = text_page();
    picture(&mut p, 300, 800, 2);
    let (d, _) = run(p, &[Ink { y: 800, line: ("12", 0.2), whole: ("12", 0.2) }]);
    assert_eq!(lines(&d), [TOP, "12"]);
    assert_eq!(open(&d, FROM_INK).len() + open(&d, NUMBER).len(), 1, "{:#?}", d.flags);
    assert!(open(&d, "pipe_text_unclear").is_empty(), "the number flag is enough");
}

#[test]
fn letters_read_well_join_the_text_with_no_flag() {
    let _g = lock();
    let mut p = text_page();
    picture(&mut p, 300, 800, 6);
    let (d, _) = run(p, &[Ink { y: 800, line: ("Thank you", 0.99), whole: ("Thank you", 0.99) }]);
    assert_eq!(lines(&d), [TOP, "Thank you"]);
    assert!(d.flags.iter().all(|f| !f.is_open()), "{:#?}", d.flags);
}

#[test]
fn letters_read_in_doubt_are_flagged_like_a_scanned_line() {
    let _g = lock();
    let mut p = text_page();
    picture(&mut p, 300, 800, 6);
    let (d, _) = run(p, &[Ink { y: 800, line: ("Thank you", 0.7), whole: ("Thanks", 0.7) }]);
    assert_eq!(lines(&d), [TOP, "Thank you"]);
    assert_eq!(open(&d, "pipe_text_unclear").len(), 1, "{:#?}", d.flags);
}

#[test]
fn ink_with_no_usable_read_is_one_flag_for_the_page() {
    let _g = lock();
    let mut p = text_page();
    picture(&mut p, 300, 500, 6);
    picture(&mut p, 300, 800, 6);
    picture(&mut p, 300, 1100, 6);
    let ink = [
        // A logo: nothing.
        Ink { y: 500, line: ("", 0.0), whole: ("", 0.0) },
        // A signature: letters no reader believes.
        Ink { y: 800, line: ("xqz", 0.2), whole: ("", 0.0) },
        // Specks a second reader takes for a digit, with little confidence.
        Ink { y: 1100, line: ("", 0.0), whole: ("1", 0.2) },
    ];
    let (d, _) = run(p, &ink);
    assert_eq!(lines(&d), [TOP], "nothing guessed");
    let f = open(&d, NOT_READ);
    assert_eq!(f.len(), 1, "{:#?}", d.flags);
    assert_eq!(f[0].args.get("count").map(String::as_str), Some("3"));
    assert!(f[0].crop_ref.as_ref().is_some_and(|c| c.bbox[1] <= 500 && c.bbox[1] + c.bbox[3] >= 530));
    assert_eq!(d.flags.iter().filter(|f| f.is_open()).count(), 1, "{:#?}", d.flags);
    assert_eq!(d.summary.state, State::Open);
}

#[test]
fn a_pictured_number_between_latin_words_keeps_its_place() {
    let _g = lock();
    let mut p = text_page();
    let x = layer(&mut p, 200, 800, "Total due");
    let x = picture(&mut p, x + 30, 800, 6);
    layer(&mut p, x + 30, 800, "IQD only");
    let (d, _) = run(p, &[Ink { y: 800, line: ("3,722,400.00", 0.99), whole: ("3,722,400.00", 0.99) }]);
    assert_eq!(lines(&d), [TOP, "Total due 3,722,400.00 IQD only"]);
    let f = open(&d, FROM_INK);
    assert_eq!(f.len(), 1, "{:#?}", d.flags);
    assert_eq!(f[0].args.get("raw").map(String::as_str), Some("Total due 3,722,400.00 IQD only"));
}

#[test]
fn a_pictured_number_inside_an_arabic_line_keeps_its_place() {
    let _g = lock();
    let mut p = blank();
    layer(&mut p, 200, 100, &rev("كشف حساب تجريبي لغرض الاختبار فقط"));
    // Read right to left: label, number, currency.
    let x = layer(&mut p, 200, 800, &rev("دينار فقط"));
    let x = picture(&mut p, x + 30, 800, 6);
    layer(&mut p, x + 30, 800, &rev("المبلغ الكلي"));
    let (d, _) = run(p, &[Ink { y: 800, line: ("2,675,200.00", 0.99), whole: ("", 0.0) }]);
    assert_eq!(lines(&d).last(), Some(&"المبلغ الكلي 2,675,200.00 دينار فقط"), "{:#?}", d.blocks);
    assert_eq!(open(&d, FROM_INK).len() + open(&d, NUMBER).len(), 1, "{:#?}", d.flags);
}

#[test]
fn a_pictured_arabic_word_inside_an_arabic_line_keeps_its_place() {
    let _g = lock();
    let mut p = blank();
    layer(&mut p, 200, 100, &rev("كشف حساب تجريبي لغرض الاختبار فقط"));
    let x = layer(&mut p, 200, 800, &rev("معنا"));
    let x = picture(&mut p, x + 30, 800, 6);
    layer(&mut p, x + 30, 800, &rev("شكرا"));
    let (d, _) = run(p, &[Ink { y: 800, line: ("لتعاملكم", 0.99), whole: ("", 0.0) }]);
    assert_eq!(lines(&d).last(), Some(&"شكرا لتعاملكم معنا"), "{:#?}", d.blocks);
    assert!(d.flags.iter().all(|f| !f.is_open()), "{:#?}", d.flags);
}

#[test]
fn numbers_next_to_each_other_across_layer_and_ink_raise_the_order_flag() {
    let _g = lock();
    let mut p = blank();
    layer(&mut p, 200, 100, &rev("كشف حساب تجريبي لغرض الاختبار فقط"));
    let x = picture(&mut p, 200, 800, 3);
    let x = layer(&mut p, x + 30, 800, "456");
    layer(&mut p, x + 30, 800, &rev("الرقم"));
    let (d, _) = run(p, &[Ink { y: 800, line: ("123", 0.99), whole: ("", 0.0) }]);
    assert_eq!(open(&d, "pipe_text_number_order").len(), 1, "{:#?}", d.flags);
}

#[test]
fn layer_text_is_not_changed_by_noise_beside_it() {
    let _g = lock();
    let mut p = text_page();
    let x = layer(&mut p, 200, 800, "Thank you");
    picture(&mut p, x + 30, 800, 1);
    let (d, _) = run(p, &[Ink { y: 800, line: ("xq", 0.7), whole: ("", 0.0) }]);
    assert_eq!(lines(&d), [TOP, "Thank you"]);
    assert_eq!(open(&d, NOT_READ).len(), 1, "{:#?}", d.flags);
}

/// Arabic beside a layer text with none: nothing says which way the line runs.
#[test]
fn what_cannot_be_ordered_stays_apart_and_flagged() {
    let _g = lock();
    let mut p = text_page();
    let x = layer(&mut p, 200, 800, "Total");
    picture(&mut p, x + 30, 800, 4);
    let (d, _) = run(p, &[Ink { y: 800, line: ("شكرا", 0.99), whole: ("", 0.0) }]);
    assert_eq!(lines(&d), [TOP, "Total", "شكرا"], "{:#?}", d.blocks);
    assert_eq!(open(&d, FROM_INK).len(), 1, "{:#?}", d.flags);
}

#[test]
fn the_diagnostic_counts_lines_and_a_mean_only() {
    let _g = lock();
    let mut p = text_page();
    picture(&mut p, 300, 500, 6);
    picture(&mut p, 300, 800, 6);
    picture(&mut p, 300, 1100, 6);
    *CASE.lock().expect("case") = vec![
        Ink { y: 500, line: ("1,000.00", 0.8), whole: ("1,000.00", 0.8) },
        Ink { y: 800, line: ("Thank you", 0.6), whole: ("Thank", 0.6) },
        Ink { y: 1100, line: ("", 0.0), whole: ("", 0.0) },
    ];
    let s = ink_stats(&p, Mode::Fast);
    assert_eq!((s.uncovered, s.with_digit, s.letters, s.unclear, s.unusable, s.reads), (3, 1, 1, 1, 1, 2), "{s:?}");
    assert!((s.p_sum - 1.4).abs() < 1e-3, "{s:?}");
}
