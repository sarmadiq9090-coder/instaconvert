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
