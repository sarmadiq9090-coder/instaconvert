//! No number may vanish silently from a text line. Fake readers stand in: the line reader says
//! what the current case says, the second readers say what they find in the number's ink.

use std::sync::Mutex;

use image::{GrayImage, Luma};
use model::{Engine, Hints, Mode, PageInput, Placement, Read, ReadSink, Slot, Source, SourceKind};
use pipeline::{Options, PageData, convert};

/// (line reader's text, its alternatives, what v5-ar finds on the whole line, what v6 finds on
/// the number's span, what the Arabic-Indic reader finds there).
struct Case {
    line: &'static str,
    alts: &'static [&'static str],
    whole: &'static str,
    span: &'static str,
    indic: &'static str,
}

static CASE: Mutex<Option<Case>> = Mutex::new(None);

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
        let (raw, alts) = match self.0 {
            Slot::Text => (c.line, c.alts),
            Slot::NumB => (c.whole, &[][..]),
            Slot::NumA => (c.span, &[][..]),
            _ => (c.indic, &[][..]),
        };
        for j in page.cells {
            out.push(j.idx, Read { reader: "fake".into(), raw: raw.into(), p_min: 0.99, alts: alts.iter().map(|s| s.to_string()).collect() });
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

/// One line: a long joined word with a dot above it, then six digit-shaped glyphs.
fn page() -> GrayImage {
    let mut g = GrayImage::from_pixel(1200, 800, Luma([255]));
    rect(&mut g, 720, 110, 240, 30);
    rect(&mut g, 820, 92, 8, 8);
    for i in 0..6u32 {
        rect(&mut g, 540 + i * 26, 110, 18, 30);
    }
    g
}

fn flags(case: Case) -> Vec<(String, String)> {
    *CASE.lock().expect("case") = Some(case);
    let source = Source { sha256: "0".repeat(64), kind: SourceKind::Scan, pages: 1, locked: false, name: None };
    let (d, _) = convert(&[PageData { i: 0, dpi: 300, image: page(), chars: vec![] }], &Options { mode: Mode::Fast, source });
    d.flags.iter().filter(|f| f.reason.starts_with("pipe_text_number")).map(|f| (f.reason.clone(), f.args.get("raw").cloned().unwrap_or_default())).collect()
}

const NUMBER: &str = "pipe_text_number";

// One test: the case is global to this binary.
#[test]
fn numbers_in_lines_are_cross_checked() {
    let ar = "نرفق فاتورة بمبلغ دينار";
    // The defect: the amount is gone from the line and its ink still looks like digits.
    let lost = flags(Case { line: ar, alts: &[], whole: "", span: "125,000", indic: "" });
    assert_eq!(lost, vec![(NUMBER.to_string(), ar.to_string())]);

    // Arabic-Indic digits lost: v6 knows none, their own reader finds them.
    let lost = flags(Case { line: ar, alts: &[], whole: "", span: "", indic: "١٢٥٬٠٠٠" });
    assert_eq!(lost.len(), 1, "{lost:?}");

    // The number is there, the readers agree: nothing to say.
    let fine = flags(Case { line: "بمبلغ 125,000 دينار", alts: &[], whole: "", span: "125,000", indic: "" });
    assert!(fine.is_empty(), "{fine:?}");

    // The line reader's two models differ on the digits.
    let split = flags(Case { line: "بمبلغ 125,000 دينار", alts: &["بمبلغ 126,000 دينار"], whole: "", span: "125,000", indic: "" });
    assert_eq!(split.len(), 1, "{split:?}");

    // An Arabic-Indic number alone on a line, read differently by its own reader.
    let indic = flags(Case { line: "١٢٥٬٠٠٠", alts: &[], whole: "", span: "", indic: "١٢٦٬٠٠٠" });
    assert_eq!(indic.len(), 1, "{indic:?}");
    let indic = flags(Case { line: "١٢٥٬٠٠٠", alts: &[], whole: "", span: "", indic: "١٢٥٬٠٠٠" });
    assert!(indic.is_empty(), "{indic:?}");

    // Latin lines: v5-ar over the whole line is the second reader.
    let en = flags(Case { line: "Please pay 125,000 today", alts: &[], whole: "Please pay 125,000 today", span: "", indic: "" });
    assert!(en.is_empty(), "{en:?}");
    let en = flags(Case { line: "Please pay today", alts: &[], whole: "Please pay 125,000 today", span: "", indic: "" });
    assert_eq!(en.len(), 1, "{en:?}");
    let en = flags(Case { line: "Please pay 125,000 today", alts: &[], whole: "Please pay 126,000 today", span: "", indic: "" });
    assert_eq!(en.len(), 1, "{en:?}");

    // A line read as nothing, with digits in it: flagged, not dropped.
    let empty = flags(Case { line: "", alts: &[], whole: "125,000", span: "", indic: "" });
    assert_eq!(empty, vec![(NUMBER.to_string(), String::new())]);

    // Numbers side by side in an Arabic line: their order is flagged, whatever the digits.
    let order = flags(Case { line: "الهاتف 0770 123 4567", alts: &[], whole: "", span: "0770 123 4567", indic: "" });
    assert_eq!(order.iter().filter(|f| f.0 == "pipe_text_number_order").count(), 1, "{order:?}");
}

#[test]
fn reason_texts_exist_in_both_languages() {
    for key in [NUMBER, "pipe_text_number_order"] {
        let r = model::REASONS.iter().flat_map(|s| s.iter()).find(|r| r.key == key).expect(key);
        assert!(r.ar.contains("{raw}") && r.en.contains("{raw}"), "{key}");
    }
}
