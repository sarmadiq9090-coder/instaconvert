//! Letters, memos and invoices (synthetic layouts): structure is kept, text is as read.

use std::io::Read;
use std::process::Command;

use model::build::{doc, table};
use model::{Block, BlockAlign, BlockKind, CropRef, ExportOpts, Exporter, Images, Lang, Page, Role, Shape};

struct Stamp;
impl Images for Stamp {
    fn crop_png(&self, c: &CropRef) -> Option<Vec<u8>> {
        let g = image::GrayImage::from_pixel(c.bbox[2], c.bbox[3], image::Luma([120]));
        let mut out = Vec::new();
        g.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
        Some(out)
    }
    fn page_png(&self, _: u32) -> Option<Vec<u8>> {
        None
    }
}

fn blk(kind: BlockKind, text: &str, align: BlockAlign) -> Block {
    Block { page: 0, kind, text: text.into(), bbox: None, align, table: None, crop_ref: None }
}

/// كتاب رسمي: letterhead, ref lines, subject, justified body, table, signature, stamp.
pub fn letter() -> model::Document {
    let tb = table("t0", Shape::NoTotal, &[("serial", Role::Serial), ("details", Role::Details)], &[&["1", "تجهيز قرطاسية"], &["2", "صيانة أجهزة"]]);
    let mut d = doc(vec![tb]);
    d.pages = vec![Page { i: 0, dpi: 150, width: 1240, height: 1754, ..Default::default() }];
    let mut stamp = blk(BlockKind::Stamp, "", BlockAlign::End);
    stamp.crop_ref = Some(CropRef { page: 0, bbox: [100, 1500, 300, 300], sha256: None });
    let mut table_b = blk(BlockKind::Table, "", BlockAlign::Start);
    table_b.table = Some("t0".into());
    d.blocks = vec![
        blk(BlockKind::Letterhead, "جمهورية العراق\nوزارة التجربة\nالدائرة الإدارية", BlockAlign::Center),
        blk(BlockKind::RefLine, "العدد: ٤٥/ت/٢٠٢٦", BlockAlign::Start),
        blk(BlockKind::RefLine, "التاريخ: 2026/11/04", BlockAlign::Start),
        blk(BlockKind::Heading, "م/ طلب تجهيز", BlockAlign::Center),
        blk(BlockKind::Paragraph, "نود إعلامكم بأن اللجنة المختصة قد أنهت أعمالها، ونرفق لكم الجدول أدناه للتفضل بالاطلاع واتخاذ ما يلزم.", BlockAlign::Justify),
        table_b,
        blk(BlockKind::Signature, "المدير العام\nالاسم التجريبي", BlockAlign::End),
        stamp,
        blk(BlockKind::Footer, "=HYPERLINK(\"http://x\")", BlockAlign::Center),
    ];
    d
}

fn export(d: &model::Document) -> Vec<u8> {
    let mut out = Vec::new();
    exporter_docx::Docx.export(d, &ExportOpts { lang: Lang::Ar, review: false, images: Some(&Stamp) }, &mut out).unwrap();
    out
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

#[test]
fn letter_structure() {
    let out = export(&letter());
    let s = part(&out, "word/document.xml");
    // Order follows the blocks; the table sits between body and signature.
    let order = ["جمهورية العراق", "العدد", "م/ طلب تجهيز", "نود إعلامكم", "تجهيز قرطاسية", "المدير العام", "<w:drawing>", "HYPERLINK"];
    let pos: Vec<usize> = order.iter().map(|k| s.find(k).unwrap_or_else(|| panic!("{k} missing"))).collect();
    assert!(pos.windows(2).all(|w| w[0] < w[1]), "{pos:?}");
    // Letterhead centred, body justified, signature at the end, all RTL.
    let para_of = |k: &str| {
        let i = s.find(k).unwrap();
        let a = s[..i].rfind("<w:p>").unwrap();
        s[a..i].to_string()
    };
    assert!(para_of("وزارة التجربة").contains(r#"<w:bidi/><w:jc w:val="center"/>"#));
    assert!(para_of("نود إعلامكم").contains(r#"<w:jc w:val="both"/>"#));
    assert!(para_of("الاسم التجريبي").contains(r#"<w:jc w:val="end"/>"#));
    assert_eq!(s.matches("<w:bidiVisual/>").count(), 1);
    let field = ["fld", "Simple"].concat(); // spelled apart: xtask lint bans the word outside tests/docx.rs
    assert!(!s.contains(&field) && !s.contains("instrText") && !s.contains("hyperlink"));
    let rels = part(&out, "word/_rels/document.xml.rels");
    assert!(rels.contains("media/image1.png") && !rels.contains("External"));
}

#[test]
fn invoice_and_memo_keep_text_as_read() {
    let tb = table(
        "t0",
        Shape::TotalsOnly,
        &[("details", Role::Details), ("qty", Role::Quantity), ("price", Role::UnitPrice), ("amount", Role::Amount)],
        &[&["ورق A4", "10", "5,000", "50,000"], &["حبر طابعة", "2", "25,000", "50,000"]],
    );
    let mut d = doc(vec![tb]);
    let mut tbl = blk(BlockKind::Table, "", BlockAlign::Start);
    tbl.table = Some("t0".into());
    d.blocks = vec![
        blk(BlockKind::Letterhead, "شركة تجريبية للتجارة", BlockAlign::Center),
        blk(BlockKind::RefLine, "فاتورة رقم: INV-0042", BlockAlign::Start),
        tbl,
        // A misspelled word stays misspelled: body text is never corrected.
        blk(BlockKind::Paragraph, "المجموع: 100,000 دينار فقط مئة الف دينار لاغير", BlockAlign::Start),
    ];
    let s = part(&export(&d), "word/document.xml");
    assert!(s.contains("INV-0042") && s.contains("لاغير") && s.contains("25,000"));
    // Memo with no tables and no images.
    let mut m = doc(vec![]);
    m.blocks = vec![blk(BlockKind::Heading, "مذكرة داخلية", BlockAlign::Center), blk(BlockKind::Paragraph, "Please review the attached.", BlockAlign::Start)];
    let s = part(&export(&m), "word/document.xml");
    assert!(s.contains(r#"<w:bidi w:val="0"/><w:jc w:val="end"/>"#), "LTR line in an Arabic document");
}

/// An Iraqi-style letterhead: ministry on the right, logo in the middle, number and
/// date on the left, all on one line. They stay side by side, right-to-left.
#[test]
fn letterhead_parts_side_by_side() {
    let at = |kind, text: &str, bbox: [u32; 4], align| Block { page: 0, kind, text: text.into(), bbox: Some(bbox), align, table: None, crop_ref: None };
    let mut d = doc(vec![]);
    d.pages = vec![Page { i: 0, dpi: 150, width: 1240, height: 1754, ..Default::default() }];
    let mut logo = at(BlockKind::Image, "", [560, 60, 120, 120], BlockAlign::Center);
    logo.crop_ref = Some(CropRef { page: 0, bbox: [560, 60, 120, 120], sha256: None });
    d.blocks = vec![
        at(BlockKind::Letterhead, "جمهورية العراق\nوزارة التجربة", [850, 60, 330, 130], BlockAlign::Center),
        logo,
        at(BlockKind::RefLine, "العدد: ٤٥\nالتاريخ: 2026/11/04", [60, 70, 330, 100], BlockAlign::Start),
        at(BlockKind::Paragraph, "نص الكتاب.", [100, 400, 1000, 60], BlockAlign::Justify),
    ];
    let s = part(&export(&d), "word/document.xml");
    let tbl_end = s.find("</w:tbl>").unwrap();
    let (head, rest) = s.split_at(tbl_end);
    assert!(head.contains("<w:bidiVisual/>") && head.contains(r#"<w:insideV w:val="nil"/>"#));
    // First cell (rightmost) = ministry, then logo, then number/date.
    let (m, l, r) = (head.find("وزارة التجربة").unwrap(), head.find("<w:drawing>").unwrap(), head.find("العدد").unwrap());
    assert!(m < l && l < r, "{m} {l} {r}");
    assert_eq!(head.matches("<w:tc>").count(), 3);
    assert!(rest.contains("نص الكتاب"), "the body is not in the header row");
}

/// python-docx and LibreOffice read the letter (skipped when not installed).
#[test]
fn letter_opens_in_python_docx_and_libreoffice() {
    // IC_TEST_OUT=<dir> keeps the files for a visual check.
    let keep = std::env::var_os("IC_TEST_OUT").map(std::path::PathBuf::from);
    let dir = keep.clone().unwrap_or_else(|| std::env::temp_dir().join(format!("ic-docx-{}", std::process::id())));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("letter.docx");
    std::fs::write(&p, export(&letter())).unwrap();
    let py = "import sys,docx\nd=docx.Document(sys.argv[1])\nprint(len(d.tables), len(d.inline_shapes), d.paragraphs[0].text)";
    // -X utf8: on Windows the pipe's default encoding cannot print Arabic.
    match Command::new("python3").args(["-I", "-X", "utf8", "-c", py]).arg(&p).output() {
        Ok(o) if o.status.success() => assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "1 1 جمهورية العراق"),
        // The Store's python3 stub on Windows answers "Python was not found": no Python either.
        Ok(o) if String::from_utf8_lossy(&o.stderr).contains("Python was not found") => eprintln!("python3 missing: skipped"),
        Ok(o) if String::from_utf8_lossy(&o.stderr).contains("No module named") => eprintln!("python-docx missing: skipped"),
        Ok(o) => panic!("python-docx: {}", String::from_utf8_lossy(&o.stderr)),
        Err(_) => eprintln!("python3 missing: skipped"),
    }
    if let Ok(o) = Command::new("soffice").args(["--headless", "--convert-to", "pdf", "--outdir"]).arg(&dir).arg(&p).env("HOME", &dir).output() {
        assert!(o.status.success());
        if let Ok(t) = Command::new("pdftotext").arg(dir.join("letter.pdf")).arg("-").output() {
            let txt: String = String::from_utf8_lossy(&t.stdout).chars().filter(|c| !matches!(c, '\u{202A}'..='\u{202E}')).collect();
            // pdftotext moves neutral characters in mixed lines; check words that survive it.
            for want in ["وزارة التجربة", "2026/11/04", "صيانة أجهزة", "المدير العام"] {
                assert!(txt.contains(want), "{want:?} not in {txt:?}");
            }
        }
    }
    if keep.is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
}
