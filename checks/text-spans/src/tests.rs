//! Synthetic lines only (no real document text).

use super::*;
use model::build::{doc, table};
use model::{Page, Read, Shape, Word};

/// A one-column details table whose cells were read by OCR.
fn ocr_doc(cells: &[&str]) -> Document {
    let rows: Vec<[&str; 1]> = cells.iter().map(|c| [*c]).collect();
    let rr: Vec<&[&str]> = rows.iter().map(|r| &r[..]).collect();
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("details", Role::Details)], &rr)]);
    for r in &mut d.tables[0].rows {
        for c in &mut r.cells {
            c.reads = vec![Read { reader: "ppocr-v5ar".into(), raw: c.raw.clone(), p_min: 0.95, alts: vec![] }];
        }
    }
    d
}

fn reasons(d: &Document) -> Vec<(String, Option<String>)> {
    TextSpans.run(d).into_iter().map(|f| (f.reason, f.suggestion)).collect()
}

#[test]
fn a_lone_alef_or_bar_at_an_edge_is_a_stray_mark() {
    // RTL: the stray «ا» typed last (drawn leftmost), and a bar typed first.
    let d = ocr_doc(&["تسديد فاتورة الهاتف ا", "| أجور نقل بضاعة", "Office stationery l", "مشتريات قرطاسية|"]);
    assert_eq!(
        reasons(&d),
        vec![
            ("tsp_stray".into(), Some("تسديد فاتورة الهاتف".into())),
            ("tsp_stray".into(), Some("أجور نقل بضاعة".into())),
            ("tsp_stray".into(), Some("Office stationery".into())),
            ("tsp_stray".into(), Some("مشتريات قرطاسية".into())),
        ]
    );
    let f = &TextSpans.run(&d)[0];
    assert_eq!(f.args["suggestion_text"], "تسديد فاتورة الهاتف");
    assert_eq!(f.cell.as_deref(), Some("t0/r0/details"));
    assert_eq!(f.severity, model::Severity::Warn);
}

#[test]
fn a_digit_one_or_an_english_i_is_left_to_the_pixels() {
    // «١» and "I" are printed alone too: only the pipeline's re-read may say they are strays.
    assert!(reasons(&ocr_doc(&["الفقرة ١", "Item 1", "I confirm the payment"])).is_empty());
    let t = edge_trim("الفقرة ١").unwrap();
    assert_eq!((t.class, t.end, t.removed.as_str(), t.rest.as_str(), t.sure), (Class::Stray, End::End, "١", "الفقرة", false));
    let t = edge_trim("I confirm the payment").unwrap();
    assert_eq!((t.end, t.rest.as_str()), (End::Start, "confirm the payment"));
}

#[test]
fn an_alef_cut_off_its_word_is_flagged_without_a_suggestion() {
    // "شهرا" read as "شهر ا", "المبلغ" read as "ا لمبلغ": removing the «ا» would be wrong.
    assert_eq!(reasons(&ocr_doc(&["مدة العقد شهر ا", "ا لمبلغ الكلي"])), vec![("tsp_stray".into(), None), ("tsp_stray".into(), None)]);
}

#[test]
fn correct_spans_get_no_flag() {
    let ok = [
        "تسديد فاتورة كهرباء",
        "اشتراك إنترنت",
        "إيداع من الفرع الرئيسي",
        "Electricity bill payment",
        "Transfer from head office",
        "رقم ١٢٣",
        "A4 copy paper",
        "ا",
        "|",
        "",
    ];
    assert!(reasons(&ocr_doc(&ok)).is_empty(), "{:?}", reasons(&ocr_doc(&ok)));
}

#[test]
fn text_layers_hand_edits_and_pipeline_flags_are_left_alone() {
    let mut d = ocr_doc(&["تسديد فاتورة ا", "أجور نقل ا", "صيانة مولدة ا"]);
    d.tables[0].rows[0].cells[0].reads[0].reader = "text-layer".into();
    d.tables[0].rows[1].cells[0].fix = Some(model::Fix {
        original: "أجور نقل ا".into(),
        value: model::Value::Text { s: "أجور نقل".into() },
        raw: "أجور نقل".into(),
        reason: "user".into(),
        by: model::FixBy::User,
    });
    let mut p = Flag::new("pipeline", "pipe_span_edge").at(&CellRef::new("t0", "r2", "details"));
    p.id = "p0".into();
    d.flags.push(p);
    assert!(reasons(&d).is_empty());
}

#[test]
fn a_lone_alef_word_outside_tables_is_flagged_on_ocr_pages_only() {
    let mut d = doc(vec![]);
    let w = |t: &str, x: u32| Word { text: t.into(), bbox: [x, 100, 40, 30], fix: None };
    d.pages = vec![Page { i: 0, dpi: 300, words: vec![w("تسديد", 300), w("الفاتورة", 200), w("ا", 150)], ..Default::default() }];
    let f = TextSpans.run(&d);
    assert_eq!(f.len(), 1);
    assert_eq!((f[0].reason.as_str(), f[0].cell.as_deref(), f[0].suggestion.as_deref()), ("tsp_stray", Some("word/0/2"), None));
    d.pages[0].text_order = Some(model::TextOrder { score: 0.99, fallback_ocr: false });
    assert!(TextSpans.run(&d).is_empty(), "a text layer has the characters as typed");
}
