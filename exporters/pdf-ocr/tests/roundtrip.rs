//! The hidden text layer must give back the original text: pdftotext round trip, fonts
//! embedded with ToUnicode, and the text must not change how the page looks.

use std::process::Command;

use exporter_pdf_ocr::PdfOcr;
use model::build::{doc, table};
use model::{CropRef, ExportOpts, Exporter, Images, Lang, Page, Role, Shape, Word};

/// A white "scan" with grey bars where the words are.
struct Fake(Vec<u8>);
impl Images for Fake {
    fn crop_png(&self, _: &CropRef) -> Option<Vec<u8>> {
        None
    }
    fn page_png(&self, page: u32) -> Option<Vec<u8>> {
        (page == 0).then(|| self.0.clone())
    }
}

const W: u32 = 1240; // A4 at 150 dpi
const H: u32 = 1754;

fn scan(bars: &[[u32; 4]]) -> Vec<u8> {
    let mut g = image::GrayImage::from_pixel(W, H, image::Luma([255]));
    for b in bars {
        for x in b[0]..b[0] + b[2] {
            for y in b[1] + b[3] / 4..b[1] + b[3] * 3 / 4 {
                g.put_pixel(x, y, image::Luma([90]));
            }
        }
    }
    let mut out = Vec::new();
    g.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

fn tool(name: &str) -> bool {
    Command::new(name).arg("-v").output().is_ok()
}

fn export(d: &model::Document, png: Vec<u8>) -> Vec<u8> {
    let f = Fake(png);
    let mut out = Vec::new();
    PdfOcr.export(d, &ExportOpts { lang: Lang::Ar, review: false, images: Some(&f) }, &mut out).unwrap();
    out
}

fn pdftotext(pdf: &[u8], tag: &str) -> Option<String> {
    if !tool("pdftotext") {
        eprintln!("pdftotext missing: skipped");
        return None;
    }
    let dir = std::env::temp_dir().join(format!("ic-pdf-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("t.pdf");
    std::fs::write(&p, pdf).unwrap();
    let o = Command::new("pdftotext").args(["-enc", "UTF-8"]).arg(&p).arg("-").output().unwrap();
    assert!(o.status.success());
    if tool("pdffonts") {
        let f = String::from_utf8_lossy(&Command::new("pdffonts").arg(&p).output().unwrap().stdout).to_string();
        // Every font embedded (emb yes), subset, with a ToUnicode map (uni yes).
        let rows: Vec<&str> = f.lines().skip(2).collect();
        assert!(!rows.is_empty(), "{f}");
        for r in rows {
            let cols: Vec<&str> = r.split_whitespace().collect();
            let n = cols.len();
            assert_eq!(&cols[n - 5..n - 2], &["yes", "yes", "yes"], "emb/sub/uni: {r}");
        }
    }
    if tool("pdftoppm") {
        // The text layer is invisible: the rendered page matches the scan.
        let o = Command::new("pdftoppm").args(["-r", "150", "-gray", "-png", "-singlefile"]).arg(&p).arg(dir.join("r")).output().unwrap();
        assert!(o.status.success());
        let r = image::open(dir.join("r.png")).unwrap().to_luma8();
        let dark = r.pixels().filter(|p| p.0[0] < 40).count();
        assert_eq!(dark, 0, "visible text drawn on the page");
    }
    let _ = std::fs::remove_dir_all(&dir);
    // pdftotext wraps RTL runs in its own embedding marks (U+202A..U+202C): not ours.
    Some(String::from_utf8_lossy(&o.stdout).chars().filter(|c| !matches!(c, '\u{202A}'..='\u{202E}')).collect())
}

#[test]
fn page_words_round_trip() {
    let words: Vec<Word> = [
        ("إيداع", [700, 100, 90, 30]),
        ("نقدي", [605, 100, 85, 30]),
        ("٥٨٩٬٠٠٠", [455, 100, 140, 30]),
        ("589,000", [100, 200, 130, 30]),
        ("IQD", [250, 200, 60, 30]),
        ("=HYPERLINK(\"x\")", [100, 300, 300, 30]),
    ]
    .into_iter()
    .map(|(t, b)| Word { text: t.into(), bbox: b, ..Default::default() })
    .collect();
    let bars: Vec<[u32; 4]> = words.iter().map(|w| w.bbox).collect();
    let mut d = doc(vec![]);
    d.pages = vec![Page { i: 0, dpi: 150, width: W, height: H, words, ..Default::default() }];
    let Some(text) = pdftotext(&export(&d, scan(&bars)), "w") else { return };
    // Line grouping and base direction differ between pdftotext builds (the Windows runner's
    // poppler joins these lines), so check what matters: every word comes back intact, digits
    // and separators unchanged, and nothing extra appears.
    let mut got: Vec<&str> = text.split_whitespace().collect();
    let mut want = vec!["إيداع", "نقدي", "٥٨٩٬٠٠٠", "589,000", "IQD", "=HYPERLINK(\"x\")"];
    got.sort_unstable();
    want.sort_unstable();
    assert_eq!(got, want, "{text}");
}

#[test]
fn cell_boxes_round_trip_without_page_words() {
    let mut tb =
        table("t0", Shape::NoTotal, &[("details", Role::Details), ("amount", Role::Amount)], &[&["Transfer to شركة النور", "-125,000"], &["سحب نقدي", "٢٥٠"]]);
    let boxes = [[[400, 100, 500, 40], [100, 100, 250, 40]], [[400, 160, 500, 40], [100, 160, 250, 40]]];
    for (r, bb) in tb.rows.iter_mut().zip(boxes) {
        for (c, b) in r.cells.iter_mut().zip(bb) {
            c.crop_ref = Some(CropRef { page: 0, bbox: b, sha256: None });
        }
    }
    let mut d = doc(vec![tb]);
    d.pages = vec![Page { i: 0, dpi: 150, width: W, height: H, ..Default::default() }];
    let Some(text) = pdftotext(&export(&d, scan(&[])), "c") else { return };
    // pdftotext may start the mixed line with either run (same visual line); each run is intact.
    for want in ["Transfer to", "شركة النور", "-125,000", "سحب نقدي", "٢٥٠"] {
        assert!(text.contains(want), "missing {want:?} in {text:?}");
    }
}

#[test]
fn no_page_images_is_an_error() {
    let mut d = doc(vec![]);
    d.pages = vec![Page { i: 0, dpi: 150, width: W, height: H, ..Default::default() }];
    let mut out = Vec::new();
    let e = PdfOcr.export(&d, &ExportOpts { lang: Lang::Ar, review: false, images: None }, &mut out).unwrap_err();
    assert_eq!(e, "pdf_no_pages");
}

fn fixed_cell_doc() -> model::Document {
    let mut tb = table("t0", Shape::NoTotal, &[("details", Role::Details), ("amount", Role::Amount)], &[&["سحب نقدي", "1,250"], &["إيداع", "3,000"]]);
    let boxes = [[[400, 100, 500, 40], [100, 100, 250, 40]], [[400, 160, 500, 40], [100, 160, 250, 40]]];
    for (r, bb) in tb.rows.iter_mut().zip(boxes) {
        for (c, b) in r.cells.iter_mut().zip(bb) {
            c.crop_ref = Some(CropRef { page: 0, bbox: b, sha256: None });
        }
    }
    let mut d = doc(vec![tb]);
    let word = |t: &str, b: [u32; 4]| Word { text: t.into(), bbox: b, ..Default::default() };
    let words = vec![
        word("سحب", [700, 105, 100, 30]),
        word("نقدي", [590, 105, 100, 30]),
        word("1,250", [200, 105, 130, 30]),
        word("إيداع", [700, 165, 100, 30]),
        word("3,000", [200, 165, 130, 30]),
        // Outside any table.
        word("1,250", [100, 400, 130, 30]),
    ];
    d.pages = vec![Page { i: 0, dpi: 150, width: W, height: H, words, ..Default::default() }];
    d
}

fn fix_amount(d: &mut model::Document) {
    let row = d.tables[0].rows[0].id.clone();
    model::user_edit(d, &format!("t0/{row}/amount"), "1,750".into(), model::Value::Money { minor: "1750".into(), scale: 0 }).unwrap();
}

/// A fixed cell is in the text layer at its own box, and only its words give way.
#[test]
fn a_cell_fix_replaces_only_that_cells_words_in_the_layer() {
    let mut d = fixed_cell_doc();
    let before = exporter_pdf_ocr::page_words(&d, &d.pages[0]);
    assert_eq!(before.iter().filter(|w| w.0 == "1,250").count(), 2);
    fix_amount(&mut d);
    let w = exporter_pdf_ocr::page_words(&d, &d.pages[0]);
    let at = |t: &str| w.iter().filter(|x| x.0 == t).map(|x| x.1).collect::<Vec<_>>();
    assert_eq!(at("1,750"), vec![[100.0, 100.0, 250.0, 40.0]], "at the cell's box");
    assert_eq!(at("1,250"), vec![[100.0, 400.0, 130.0, 30.0]], "the same number outside the cell stays");
    assert_eq!(at("3,000").len(), 1, "other cells stay");
    assert_eq!(at("سحب").len(), 1, "other columns stay");
    assert_eq!(w.len(), before.len());
}

/// A word in the box that is not one of the cell's stays in the layer.
#[test]
fn a_word_that_is_not_the_cells_stays() {
    let mut d = fixed_cell_doc();
    d.pages[0].words.push(Word { text: "ملاحظة".into(), bbox: [150, 110, 40, 20], ..Default::default() });
    fix_amount(&mut d);
    let w = exporter_pdf_ocr::page_words(&d, &d.pages[0]);
    assert!(w.iter().any(|x| x.0 == "ملاحظة"));
    assert!(w.iter().any(|x| x.0 == "1,750"));
}

/// The list of fixes has the original beside the value used, for cells, words and fields.
#[test]
fn the_list_of_fixes_keeps_every_original() {
    let mut d = fixed_cell_doc();
    assert!(exporter_pdf_ocr::fix_rows(&d, Lang::En).is_empty(), "nothing fixed: no list");
    d.pages[0].words[5].text = "1,25O".into();
    fix_amount(&mut d);
    model::user_edit(&mut d, "word/0/5", "1,250".into(), model::Value::Text { s: "1,250".into() }).unwrap();
    let rows = exporter_pdf_ocr::fix_rows(&d, Lang::En);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0][..3], ["Page 1, row 1".to_string(), "1,250".to_string(), "1,750".to_string()]);
    assert_eq!(rows[1][..3], ["Word on page 1".to_string(), "1,25O".to_string(), "1,250".to_string()]);
}

/// The file: the page's hidden text has the fix and not the original, the page's picture is not
/// touched, and a last page shows both.
#[test]
fn a_fix_round_trips_with_its_original_on_a_last_page() {
    let mut d = fixed_cell_doc();
    let bars: Vec<[u32; 4]> = d.pages[0].words.iter().map(|w| w.bbox).collect();
    fix_amount(&mut d);
    // pdftotext() renders page 1 only and checks no visible text is on it.
    let Some(text) = pdftotext(&export(&d, scan(&bars)), "f") else { return };
    let (first, rest) = text.split_once('\u{c}').expect("more than one page");
    assert!(first.contains("1,750"), "{first}");
    assert_eq!(first.matches("1,250").count(), 1, "only the one outside the cell: {first}");
    assert!(rest.contains("1,750") && rest.contains("1,250"), "{rest}");
}

/// Nothing fixed: the document keeps exactly its own pages.
#[test]
fn no_fix_no_extra_page() {
    let d = fixed_cell_doc();
    let bars: Vec<[u32; 4]> = d.pages[0].words.iter().map(|w| w.bbox).collect();
    let Some(text) = pdftotext(&export(&d, scan(&bars)), "n") else { return };
    assert_eq!(text.matches('\u{c}').count(), 1, "one page: {text}");
}
