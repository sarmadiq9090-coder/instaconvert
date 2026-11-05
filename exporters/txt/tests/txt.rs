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
