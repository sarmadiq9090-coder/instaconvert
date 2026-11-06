use model::build::{doc, table};
use model::{ExportOpts, Exporter, Flag, Lang, Role, Shape};

/// Info notes read "Note / ملاحظة" in the review section, never "no decision".
#[test]
fn info_notes_are_notes() {
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["25,000"], &["1,0O0"]])]);
    let mut n = Flag::new("numbers", "num_sep_default").on_table("t0").info();
    n.id = "f0".into();
    let mut o = Flag::new("numbers", "num_unparsed").at(&model::CellRef::new("t0", "r1", "a")).arg("raw", "1,0O0");
    o.id = "f1".into();
    d.flags = vec![n, o];
    let mut out = Vec::new();
    exporter_txt::Txt.export(&d, &ExportOpts { lang: Lang::Ar, review: true, images: None }, &mut out).unwrap();
    let s = String::from_utf8(out).unwrap();
    let open = model::walk::t("st_open", Lang::Ar);
    let row = |k: &str| s.lines().find(|l| l.starts_with(k)).unwrap_or_default().to_string();
    assert!(row("t0\t").ends_with("ملاحظة"), "{s}");
    assert!(row("t0/r1/a").ends_with(&open), "{s}");
}

fn fixed_doc() -> model::Document {
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["25,000"], &["31,000"]])]);
    model::user_edit(&mut d, "t0/r0/a", "26,000".into(), model::Value::Money { minor: "26000".into(), scale: 0 }).unwrap();
    d
}

/// With the Review option off a fix still shows its original; a document with no fix gets no section.
#[test]
fn review_off_keeps_the_original_of_a_fix() {
    let review = model::walk::t("exp_review", Lang::En);
    let render = |d: &model::Document| {
        let mut out = Vec::new();
        exporter_txt::Txt.export(d, &ExportOpts { lang: Lang::En, review: false, images: None }, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    };
    let s = render(&fixed_doc());
    assert!(s.contains("t0/r0/a\t25,000\t26,000\t"), "{s}");
    assert!(s.lines().any(|l| l == "26,000"), "the body has the fixed value: {s}");
    let plain = render(&doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["25,000"]])]));
    assert!(!plain.contains(&review), "{plain}");
}

/// A letter line with a number the user corrected through its word, and the page's words.
fn letter_with_word_fix() -> model::Document {
    let mut d = doc(vec![]);
    d.blocks = vec![model::Block {
        page: 0,
        kind: model::BlockKind::Paragraph,
        text: "المبلغ 150 ثم 150".into(),
        bbox: Some([0, 0, 500, 40]),
        align: model::BlockAlign::Start,
        table: None,
        crop_ref: None,
    }];
    let word = |t: &str, x: u32| model::Word { text: t.into(), bbox: [x, 5, 40, 20], fix: None };
    d.pages = vec![model::Page {
        i: 0,
        dpi: 150,
        width: 500,
        height: 200,
        words: vec![word("المبلغ", 400), word("150", 300), word("ثم", 200), word("150", 100)],
        ..Default::default()
    }];
    model::user_edit(&mut d, "word/0/3", "160".into(), model::Value::Text { s: "160".into() }).unwrap();
    d
}

/// The letter's own text has the user's fix, on the word it was made on; the original is in the
/// Review section, also with the Review option off, and the row says where in words.
#[test]
fn a_fixed_word_is_in_the_text_with_its_original_in_review() {
    let d = letter_with_word_fix();
    for review in [true, false] {
        let mut out = Vec::new();
        exporter_txt::Txt.export(&d, &ExportOpts { lang: Lang::En, review, images: None }, &mut out).unwrap();
        let s = String::from_utf8(out).unwrap();
        assert!(s.lines().any(|l| l == "المبلغ 150 ثم 160"), "{s}");
        assert!(s.contains("Word on page 1\t150\t160\t"), "{s}");
    }
}

/// A page that was not read has no cell to highlight: it stays listed with Review off, and says
/// which page it is. A reader is named in words, never by its slot.
#[test]
fn a_page_flag_stays_listed_and_says_its_page() {
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["25,000"]])]);
    let mut f = Flag::new("pipeline", "pipe_page_unread").arg("page", 3);
    f.id = "f0".into();
    let mut m = Flag::new("pipeline", "pipe_second_missing").arg("page", 2).arg("slot", "NumB").warn();
    m.id = "f1".into();
    let mut turned = Flag::new("pipeline", "pipe_page_turned").arg("page", 1).arg("turn", 90).info();
    turned.id = "f2".into();
    d.flags = vec![f, m, turned];
    let mut out = Vec::new();
    exporter_txt::Txt.export(&d, &ExportOpts { lang: Lang::En, review: false, images: None }, &mut out).unwrap();
    let s = String::from_utf8(out).unwrap();
    assert!(s.lines().any(|l| l.starts_with("Page 3\t")), "{s}");
    assert!(s.lines().any(|l| l.starts_with("Page 2\t")), "{s}");
    assert!(!s.contains("NumB"), "{s}");
    assert!(!s.lines().any(|l| l.starts_with("Page 1\t")), "a note needs nothing from the user: {s}");
}

/// A page the user looked at says so: nothing was read there, so no original was kept.
#[test]
fn a_checked_page_is_not_an_original_kept() {
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["25,000"]])]);
    let mut f = Flag::new("pipeline", "pipe_page_unread").arg("page", 3);
    f.id = "f0".into();
    d.flags = vec![f];
    model::apply_decision(&mut d, "f0", model::Decision::Keep).unwrap();
    let mut out = Vec::new();
    exporter_txt::Txt.export(&d, &ExportOpts { lang: Lang::En, review: true, images: None }, &mut out).unwrap();
    let s = String::from_utf8(out).unwrap();
    let row = s.lines().find(|l| l.starts_with("Page 3\t")).unwrap_or_default();
    assert!(row.ends_with("Checked by the user"), "{s}");
}
