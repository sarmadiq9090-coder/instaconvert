use std::io::Read;

use model::build::{doc, table};
use model::{ExportOpts, Exporter, Lang, Role, Shape};

#[test]
fn rtl_table_no_fields_no_external_links() {
    let tb = table("t0", Shape::NoTotal, &[("d", Role::Details), ("a", Role::Amount)], &[&["Transfer to شركة النور", "-125,000"], &["<b>&", "1"]]);
    let d = doc(vec![tb]);
    let mut out = Vec::new();
    exporter_docx::Docx.export(&d, &ExportOpts { lang: Lang::Ar, review: true, images: None }, &mut out).unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(&out)).unwrap();
    let mut s = String::new();
    z.by_name("word/document.xml").unwrap().read_to_string(&mut s).unwrap();
    assert!(s.contains("<w:bidiVisual/>"));
    assert!(s.contains("&lt;b&gt;&amp;"));
    assert!(!s.contains("fldSimple") && !s.contains("instrText"));
    // "-125,000" has no strong char: LTR paragraph, no w:rtl on its run.
    let i = s.find("-125,000").unwrap();
    let run_start = s[..i].rfind("<w:r>").unwrap();
    assert!(!s[run_start..i].contains("<w:rtl/>"));
    let mut rels = String::new();
    z.by_name("word/_rels/document.xml.rels").unwrap().read_to_string(&mut rels).unwrap();
    assert!(!rels.contains("External"));
}

/// Info notes read "Note / ملاحظة" in the review, and only real flags read "no decision".
#[test]
fn info_notes_are_notes() {
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["25,000"]])]);
    let mut n = model::Flag::new("numbers", "num_sep_default").on_table("t0").info();
    n.id = "f0".into();
    d.flags = vec![n];
    let mut out = Vec::new();
    exporter_docx::Docx.export(&d, &ExportOpts { lang: Lang::En, review: true, images: None }, &mut out).unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(out)).unwrap();
    let mut s = String::new();
    z.by_name("word/document.xml").unwrap().read_to_string(&mut s).unwrap();
    assert!(s.contains(">Note<"), "{s}");
    assert!(!s.contains(&model::walk::t("st_open", Lang::En)));
}

/// With the Review option off a fix still shows its original (no crop column); a document with
/// no fix gets no Review section.
#[test]
fn review_off_keeps_the_original_of_a_fix() {
    let body = |d: &model::Document| {
        let mut out = Vec::new();
        exporter_docx::Docx.export(d, &ExportOpts { lang: Lang::En, review: false, images: None }, &mut out).unwrap();
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(out)).unwrap();
        let mut s = String::new();
        z.by_name("word/document.xml").unwrap().read_to_string(&mut s).unwrap();
        s
    };
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["25,000"], &["31,000"]])]);
    let review = format!(">{}<", model::walk::t("exp_review", Lang::En));
    assert!(!body(&d).contains(&review));
    model::user_edit(&mut d, "t0/r0/a", "26,000".into(), model::Value::Money { minor: "26000".into(), scale: 0 }).unwrap();
    let s = body(&d);
    let sect = s.find(&review).expect("a Review section");
    assert!(s[..sect].contains(">26,000<") && !s[..sect].contains(">25,000<"), "the table has the fixed value");
    assert!(s[sect..].contains(">25,000<") && s[sect..].contains(">26,000<"), "the original is next to it: {s}");
    assert!(!s.contains(&format!(">{}<", model::walk::t("exp_crop", Lang::En))));
}
