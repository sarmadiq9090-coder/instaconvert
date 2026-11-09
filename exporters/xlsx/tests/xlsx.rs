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

struct Crops;
impl model::Images for Crops {
    fn crop_png(&self, c: &model::CropRef) -> Option<Vec<u8>> {
        let g = image::GrayImage::from_pixel(c.bbox[2], c.bbox[3], image::Luma([60]));
        let mut out = Vec::new();
        g.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
        Some(out)
    }
    fn page_png(&self, _: u32) -> Option<Vec<u8>> {
        None
    }
}

/// The Review sheet shows the cell crop next to original, value used and reason; openpyxl
/// reads the workbook back (skipped when not installed).
#[test]
fn review_sheet_has_crop_images() {
    let tb = table("t0", Shape::NoTotal, &[("d", Role::Details), ("a", Role::Amount)], &[&["سحب", "35.13"]]);
    let mut d = doc(vec![tb]);
    let crop = model::CropRef { page: 0, bbox: [10, 10, 190, 44], sha256: None };
    let mut f = Flag::new("x", "num_unparsed").at(&model::CellRef::new("t0", "r0", "a")).crop(Some(&crop));
    f.id = "f0".into();
    d.flags.push(f);
    let mut out = Vec::new();
    exporter_xlsx::Xlsx.export(&d, &ExportOpts { lang: Lang::Ar, review: true, images: Some(&Crops) }, &mut out).unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(&out)).unwrap();
    assert!(z.by_name("xl/media/image1.png").is_ok(), "crop embedded");
    drop(z);
    let review = part(&out, "xl/worksheets/sheet2.xml");
    assert!(review.contains("<drawing "), "{review}");
    let p = std::env::temp_dir().join(format!("ic-xlsx-{}.xlsx", std::process::id()));
    std::fs::write(&p, &out).unwrap();
    let py = "import sys,openpyxl\nwb=openpyxl.load_workbook(sys.argv[1])\nws=wb.worksheets[1]\nprint(len(ws._images), ws['B4'].value, ws['C4'].value)";
    match std::process::Command::new("python3").args(["-I", "-c", py]).arg(&p).output() {
        Ok(o) if o.status.success() => assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "1 35.13 35.13"),
        // The Store's python3 stub on Windows answers "Python was not found": no Python either.
        Ok(o) if String::from_utf8_lossy(&o.stderr).contains("Python was not found") => eprintln!("python3 missing: skipped"),
        Ok(o) if String::from_utf8_lossy(&o.stderr).contains("No module named") => eprintln!("openpyxl missing: skipped"),
        Ok(o) => panic!("openpyxl: {}", String::from_utf8_lossy(&o.stderr)),
        Err(_) => eprintln!("python3 missing: skipped"),
    }
    let _ = std::fs::remove_file(&p);
}

/// Invoice fields get their own sheet; a fixed field shows the value used and the
/// original; a flag on `field/<key>` shows both in the Review sheet.
#[test]
fn fields_sheet_and_field_flags() {
    let mut d = doc(vec![]);
    d.fields = vec![
        model::Field { key: "invoice_no".into(), raw: "INV-0042".into(), ..Default::default() },
        model::Field {
            key: "total".into(),
            raw: "118,000".into(),
            value: Some(model::Value::Money { minor: "118000".into(), scale: 0 }),
            fix: Some(model::Fix {
                original: "118,000".into(),
                value: model::Value::Money { minor: "115000".into(), scale: 0 },
                raw: "115,000".into(),
                reason: "inv_total_mismatch".into(),
                by: model::FixBy::User,
            }),
            ..Default::default()
        },
    ];
    let mut f = Flag::new("invoice", "inv_total_mismatch").on_table("field/total");
    f.id = "f0".into();
    d.flags.push(f);
    let mut out = Vec::new();
    exporter_xlsx::Xlsx.export(&d, &ExportOpts { lang: Lang::Ar, review: true, images: None }, &mut out).unwrap();
    let wbx = part(&out, "xl/workbook.xml");
    assert!(wbx.contains("name=\"الحقول\""), "{wbx}");
    let shared = part(&out, "xl/sharedStrings.xml");
    assert!(shared.contains("رقم الفاتورة") && shared.contains("INV-0042") && shared.contains("118,000") && shared.contains("115,000"));
    // Typed money for the fixed total.
    let fields = part(&out, "xl/worksheets/sheet1.xml");
    assert!(fields.contains("<v>115000</v>"), "{fields}");
}

/// A letter (blocks, no tables): its lines go to a Text sheet as plain strings.
#[test]
fn letter_text_sheet() {
    use model::{Block, BlockAlign, BlockKind};
    let b = |kind, text: &str| Block { page: 0, kind, text: text.into(), bbox: None, align: BlockAlign::Start, table: None, crop_ref: None };
    let mut d = doc(vec![]);
    d.blocks = vec![b(BlockKind::Letterhead, "وزارة التجربة"), b(BlockKind::Paragraph, "=1+1 نص الكتاب\nالسطر الثاني")];
    let mut out = Vec::new();
    exporter_xlsx::Xlsx.export(&d, &ExportOpts { lang: Lang::Ar, review: false, images: None }, &mut out).unwrap();
    assert!(part(&out, "xl/workbook.xml").contains("name=\"النص\""));
    let s = part(&out, "xl/worksheets/sheet1.xml");
    assert!(!s.contains("<f>"), "text is never a formula");
    assert!(part(&out, "xl/sharedStrings.xml").contains("السطر الثاني"));
}

/// Info notes read "Note / ملاحظة" in the Review sheet, not "no decision".
#[test]
fn info_notes_are_notes() {
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["25,000"], &["1,0O0"]])]);
    let mut n = Flag::new("numbers", "num_sep_default").on_table("t0").info();
    n.id = "f0".into();
    let mut o = Flag::new("numbers", "num_unparsed").at(&model::CellRef::new("t0", "r1", "a")).arg("raw", "1,0O0");
    o.id = "f1".into();
    d.flags = vec![n, o];
    let mut out = Vec::new();
    exporter_xlsx::Xlsx.export(&d, &ExportOpts { lang: Lang::Ar, review: true, images: None }, &mut out).unwrap();
    let shared = part(&out, "xl/sharedStrings.xml");
    let open = model::walk::t("st_open", Lang::Ar);
    assert!(shared.contains("ملاحظة"), "{shared}");
    assert!(shared.contains(&open), "the real open flag keeps its status");
}

/// Review sheet off: a fixed cell keeps its original as a note and needs no sheet; a fixed word
/// has no cell to carry a note, so a short Review sheet keeps it.
#[test]
fn review_off_keeps_the_original_of_a_fixed_word() {
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["25,000"], &["31,000"]])]);
    d.pages = vec![model::Page {
        i: 0,
        dpi: 150,
        width: 40,
        height: 30,
        words: vec![model::Word { text: "125,00".into(), bbox: [0, 0, 9, 9], fix: None }],
        ..Default::default()
    }];
    model::user_edit(&mut d, "t0/r0/a", "26,000".into(), model::Value::Money { minor: "26000".into(), scale: 0 }).unwrap();
    let build = |d: &model::Document| {
        let mut out = Vec::new();
        exporter_xlsx::Xlsx.export(d, &ExportOpts { lang: Lang::En, review: false, images: None }, &mut out).unwrap();
        out
    };
    let out = build(&d);
    let sheet = format!("name=\"{}\"", model::walk::t("exp_review", Lang::En));
    assert!(!part(&out, "xl/workbook.xml").contains(&sheet));
    assert!(part(&out, "xl/comments1.xml").contains("25,000"), "the cell note");
    model::user_edit(&mut d, "word/0/0", "125,000".into(), model::Value::Text { s: "125,000".into() }).unwrap();
    let out = build(&d);
    assert!(part(&out, "xl/workbook.xml").contains(&sheet));
    let strings = part(&out, "xl/sharedStrings.xml");
    assert!(strings.contains("125,00<") && strings.contains("125,000<"), "{strings}");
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

/// The text sheet shows the fix, on the word it was made on, with the original in a note on that
/// line; a line with an unfixed flagged word is amber with its reason.
#[test]
fn a_fixed_word_is_in_the_text_sheet_with_its_original() {
    let mut d = letter_with_word_fix();
    let mut f = model::Flag::new("pipeline", "pipe_text_unclear").arg("raw", "x");
    f.id = "f9".into();
    f.cell = Some("word/0/0".into());
    d.flags.push(f);
    let mut out = Vec::new();
    exporter_xlsx::Xlsx.export(&d, &ExportOpts { lang: Lang::En, review: false, images: None }, &mut out).unwrap();
    let strings = part(&out, "xl/sharedStrings.xml");
    assert!(strings.contains("المبلغ 150 ثم 160"), "{strings}");
    let note = part(&out, "xl/comments1.xml");
    assert!(note.contains("Original: 150") && note.contains("160"), "{note}");
}

/// A page that was not read says which page, in the Review sheet, with the sheet on or off.
#[test]
fn a_page_flag_is_listed_with_its_page() {
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["25,000"]])]);
    let mut f = model::Flag::new("pipeline", "pipe_page_unread").arg("page", 3);
    f.id = "f0".into();
    d.flags.push(f);
    for review in [true, false] {
        let mut out = Vec::new();
        exporter_xlsx::Xlsx.export(&d, &ExportOpts { lang: Lang::En, review, images: None }, &mut out).unwrap();
        let strings = part(&out, "xl/sharedStrings.xml");
        assert!(strings.contains(">Page 3<"), "{strings}");
    }
}

fn export_ar(d: &model::Document) -> Vec<u8> {
    let mut out = Vec::new();
    exporter_xlsx::Xlsx.export(d, &ExportOpts { lang: Lang::Ar, review: false, images: None }, &mut out).unwrap();
    out
}

/// Excel keeps 15 digits of a number: an amount with more (decimals included) is text with a
/// note, and its column total is the exact sum as text, never a SUM that would skip it.
#[test]
fn amounts_past_15_digits_are_text_with_a_note() {
    // 15 digits fit: 999,999,999,999,999 and 9,999,999,999,999.99 stay numbers.
    let mut tb = table(
        "t0",
        Shape::TotalsOnly,
        &[("d", Role::Details), ("a", Role::Amount), ("b", Role::Amount)],
        &[&["x", "1,234,567,890,123,456", "999,999,999,999,999"], &["y", "1,000", "9,999,999,999,999.99"]],
    );
    tb.printed_total = Some(total("12,345,678,901,234,567", "a"));
    let out = export_ar(&doc(vec![tb]));
    let s1 = part(&out, "xl/worksheets/sheet1.xml");
    let shared = part(&out, "xl/sharedStrings.xml");
    assert!(shared.contains("1,234,567,890,123,456"), "the long amount as printed, as text");
    assert!(!s1.contains("<v>1234567890123456</v>") && !s1.contains("1.234567890123456E"), "{s1}");
    assert!(s1.contains("<v>999999999999999</v>"), "15 digits stay a number: {s1}");
    assert!(s1.contains("<v>9999999999999.99</v>"), "{s1}");
    // Column a: exact sum as text, no formula. Column b: its sum is 16 digits, so text too.
    assert!(!s1.contains("<f>"), "no SUM over a column Excel cannot hold exactly: {s1}");
    assert!(shared.contains("1234567890124456"), "exact sum of a: {shared}");
    assert!(shared.contains("1009999999999998.99"), "exact sum of b: {shared}");
    // The printed total is text too.
    assert!(shared.contains("12,345,678,901,234,567"));
    let notes = part(&out, "xl/comments1.xml");
    let why = model::walk::t("xlsx_long_number", Lang::Ar);
    assert!(why.contains("١٥"), "{why}");
    // The long cell, the two sums and the printed total.
    assert_eq!(notes.matches(why.as_str()).count(), 4, "{notes}");
}

#[test]
fn fifteen_digit_amounts_keep_their_sum_formula() {
    let tb = table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["100,000,000,000,000"], &["899,999,999,999,999"]]);
    let out = export_ar(&doc(vec![tb]));
    let s1 = part(&out, "xl/worksheets/sheet1.xml");
    assert!(s1.contains("<f>SUM(A2:A3)</f><v>999999999999999</v>"), "{s1}");
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(&out)).unwrap();
    assert!(z.by_name("xl/comments1.xml").is_err(), "nothing to explain");
}

#[test]
fn a_long_field_value_is_text_with_a_note() {
    let mut d = doc(vec![]);
    d.fields = vec![model::Field {
        key: "total".into(),
        raw: "1,000,000,000,000,000".into(),
        value: Some(model::Value::Money { minor: "1000000000000000".into(), scale: 0 }),
        ..Default::default()
    }];
    let out = export_ar(&d);
    let s1 = part(&out, "xl/worksheets/sheet1.xml");
    assert!(!s1.contains("<v>1000000000000000</v>"), "{s1}");
    assert!(part(&out, "xl/sharedStrings.xml").contains("1,000,000,000,000,000"));
    assert!(part(&out, "xl/comments1.xml").contains(&model::walk::t("xlsx_long_number", Lang::Ar)));
}
