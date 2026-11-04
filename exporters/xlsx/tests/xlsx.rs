use std::io::Read;

use model::build::{doc, table, total};
use model::{ExportOpts, Exporter, Flag, Lang, Role, Shape};

fn part(bytes: &[u8], name: &str) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

#[test]
fn rtl_typed_cells_formula_guard_and_review() {
    let mut tb = table(
        "t0",
        Shape::TotalsOnly,
        &[("d", Role::Details), ("a", Role::Amount)],
        &[&["=HYPERLINK(\"http://x\",\"click\")", "1,000"], &["@cmd", "250.50"], &["+1+1", "49.50"]],
    );
    tb.printed_total = Some(total("1300.00", "a"));
    let mut d = doc(vec![tb]);
    let mut f = Flag::new("x", "num_unparsed").at(&model::CellRef::new("t0", "r1", "a")).arg("raw", "250.50");
    f.id = "f0".into();
    d.flags.push(f);
    let mut out = Vec::new();
    exporter_xlsx::Xlsx.export(&d, &ExportOpts { lang: Lang::Ar, review: true, images: None }, &mut out).unwrap();
    let s1 = part(&out, "xl/worksheets/sheet1.xml");
    assert!(s1.contains("rightToLeft=\"1\""));
    // Exactly one formula: our SUM. The injected texts are strings.
    assert_eq!(s1.matches("<f>").count(), 1, "{s1}");
    assert!(s1.contains("<f>SUM(B2:B4)</f>"));
    let shared = part(&out, "xl/sharedStrings.xml");
    assert!(shared.contains("=HYPERLINK"));
    assert!(shared.contains("مراجعة") || part(&out, "xl/workbook.xml").contains("مراجعة"));
    let wbx = part(&out, "xl/workbook.xml");
    assert!(wbx.contains("name=\"البيانات\"") && wbx.contains("name=\"مراجعة\""));
}
