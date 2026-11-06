//! Searchable-PDF round trip: a converted document, exported as a searchable PDF and read
//! back, must give the same rows and no extra flags. Needs pdfium (`PDFIUM_DIR` or next
//! to the test binary); skips (passes) without it.

extern crate check_agreement;
extern crate check_balance;
extern crate check_completeness;
extern crate check_dates;
extern crate check_numbers;
extern crate check_serials;
extern crate check_totals;
extern crate exporter_pdf_ocr;

use std::io::Cursor;
use std::path::PathBuf;

use image::{GrayImage, Luma};
use model::{CropRef, Document, ExportOpts, Images, Lang, Mode, RowKind, Source, SourceKind, TextChar};
use pipeline::{Options, PageData, convert};

fn lib_dir() -> Option<PathBuf> {
    let name = if cfg!(windows) { "pdfium.dll" } else { "libpdfium.so" };
    let mut c: Vec<PathBuf> = std::env::var_os("PDFIUM_DIR").map(PathBuf::from).into_iter().collect();
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
        c.push(d.clone());
        c.extend(d.parent().map(|p| p.to_path_buf()));
    }
    c.into_iter().find(|d| d.join(name).is_file())
}

/// A ruled RTL statement page with a text layer: serial | details | amount, a header row,
/// `n` data rows and a printed total. Synthetic data only.
fn page(n: u32) -> (PageData, u32) {
    let (w, h) = (1240u32, 1754u32);
    let mut img = GrayImage::from_pixel(w, h, Luma([255]));
    let xs = [100u32, 400, 900, 1100];
    let (rh, y0) = (44u32, 100u32);
    let rows = n + 2;
    for r in 0..=rows {
        for x in xs[0]..=xs[3] {
            for t in 0..2 {
                img.put_pixel(x, y0 + r * rh + t, Luma([0]));
            }
        }
    }
    for &x in &xs {
        for y in y0..=y0 + rows * rh + 1 {
            for t in 0..2 {
                img.put_pixel(x + t, y, Luma([0]));
            }
        }
    }
    let mut chars = Vec::new();
    let mut put = |r: u32, c: usize, logical: &str| {
        let rtl = logical.chars().any(|ch| ('\u{0621}'..='\u{064A}').contains(&ch));
        let visual: String = if rtl { logical.chars().rev().collect() } else { logical.to_string() };
        let mut x = xs[c] as f32 + 20.0;
        for ch in visual.chars() {
            chars.push(TextChar { ch, bbox: [x, (y0 + r * rh + 12) as f32, 9.0, 18.0] });
            // Ink under each glyph, so the page image is a real page (grid and text).
            for yy in y0 + r * rh + 15..y0 + r * rh + 27 {
                for xx in x as u32 + 1..x as u32 + 8 {
                    img.put_pixel(xx, yy, Luma([40]));
                }
            }
            x += 10.0;
        }
    };
    put(0, 0, "المبلغ");
    put(0, 1, "التفاصيل");
    put(0, 2, "ت");
    let mut total = 0u64;
    for i in 1..=n {
        let a = 1000 + u64::from(i) * 250;
        total += a;
        put(i, 0, &format!("{},{:03}.00", a / 1000, a % 1000));
        put(i, 1, if i % 2 == 0 { "اجور نقل" } else { "قرطاسية" });
        put(i, 2, &i.to_string());
    }
    put(rows - 1, 1, "المجموع");
    put(rows - 1, 0, &format!("{},{:03}.00", total / 1000, total % 1000));
    (PageData { i: 0, dpi: 150, image: img, chars }, n)
}

struct Pages(Vec<GrayImage>);

impl Images for Pages {
    fn crop_png(&self, _c: &CropRef) -> Option<Vec<u8>> {
        None
    }
    fn page_png(&self, page: u32) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        self.0.get(page as usize)?.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
        Some(out)
    }
}

fn opts(kind: SourceKind) -> Options {
    Options { mode: Mode::Fast, source: Source { sha256: "0".repeat(64), kind, pages: 1, locked: false, name: Some("roundtrip.pdf".into()) } }
}

fn data_rows(d: &Document) -> usize {
    d.tables.iter().map(|t| t.rows.iter().filter(|r| r.kind == RowKind::Data).count()).sum()
}

fn open_flags(d: &Document) -> Vec<String> {
    d.flags.iter().filter(|f| f.is_open()).map(|f| format!("{} {} {:?}", f.check, f.reason, f.cell)).collect()
}

#[test]
fn searchable_pdf_reads_back_the_same_rows() {
    let Some(dir) = lib_dir() else {
        eprintln!("skip: pdfium not found (set PDFIUM_DIR)");
        return;
    };
    let (p, n) = page(30);
    let (doc, images) = convert(&[p], &opts(SourceKind::Text));
    assert_eq!(data_rows(&doc), n as usize, "source rows");
    let ex = model::exporter("pdf").expect("pdf-ocr exporter linked");
    let mut pdf_bytes = Vec::new();
    let pages = Pages(images);
    ex.export(&doc, &ExportOpts { lang: Lang::Ar, review: false, images: Some(&pages) }, &mut pdf_bytes).expect("export");
    let back = pdf::decode(&pdf_bytes, None, &dir).expect("decode");
    let (doc2, _) = convert(&back.pages, &opts(back.kind));
    if std::env::var_os("ROUNDTRIP_DEBUG").is_some() {
        for d in [&doc, &doc2] {
            for t in &d.tables {
                eprintln!("cols {:?}", t.columns.iter().map(|c| (c.key.clone(), c.header.clone())).collect::<Vec<_>>());
                for r in t.rows.iter().take(3) {
                    eprintln!("  {} {:?} {:?}", r.id, r.kind, r.cells.iter().map(|c| c.raw.clone()).collect::<Vec<_>>());
                }
            }
            eprintln!("words {:?}", d.pages[0].words.iter().take(8).map(|w| (w.text.clone(), w.bbox)).collect::<Vec<_>>());
        }
        let p = &back.pages[0];
        eprintln!(
            "decoded dpi {} size {}x{} chars {}: {:?}",
            p.dpi,
            p.image.width(),
            p.image.height(),
            p.chars.len(),
            p.chars.iter().take(12).map(|c| (c.ch, c.bbox)).collect::<Vec<_>>()
        );
    }
    assert_eq!(data_rows(&doc2), data_rows(&doc), "rows after the round trip; flags: {:?}", open_flags(&doc2));
    let (f1, f2) = (open_flags(&doc), open_flags(&doc2));
    assert!(f2.len() <= f1.len(), "extra flags after the round trip:\nbefore {f1:#?}\nafter {f2:#?}");
    let raws = |d: &Document| -> Vec<String> { d.tables.iter().flat_map(|t| t.rows.iter().flat_map(|r| r.cells.iter().map(|c| c.raw.clone()))).collect() };
    assert_eq!(raws(&doc2), raws(&doc), "cell text after the round trip");
    let heads = |d: &Document| -> Vec<Option<String>> { d.tables.iter().flat_map(|t| t.columns.iter().map(|c| c.header.clone())).collect() };
    assert_eq!(heads(&doc2), heads(&doc), "printed headers survive (they were missing from Page.words: 31 rows)");
}

/// A one-page digital PDF: each line printed in Helvetica at (72, y), going down the page.
fn digital_pdf(lines: &[&str]) -> Vec<u8> {
    let mut content = String::from("BT /F1 12 Tf 14 TL 72 720 Td ");
    for l in lines {
        content.push_str(&format!("({l}) Tj T* "));
    }
    content.push_str("ET");
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offs = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

/// Real glyphs under pdfium's real boxes, narrow ones included: nothing is outside the layer.
#[test]
fn a_digital_pdf_has_no_writing_outside_its_text() {
    let Some(dir) = lib_dir() else {
        eprintln!("skip: pdfium not found (set PDFIUM_DIR)");
        return;
    };
    let lines = [
        "Invoice No: INV-27609",
        "Invoice date: 23/04/2023",
        "Tax at 5 percent comes to 338,400.00 IQD",
        "Rate 1 : 1 . 1 / 1",
        "Total due 3,722,400.00 IQD only",
        "1",
        "i l . , : ; ! 1",
    ];
    let back = pdf::decode(&digital_pdf(&lines), None, &dir).expect("decode");
    assert!(!back.pages[0].chars.is_empty());
    let (d, _) = convert(&back.pages, &opts(back.kind));
    let text: Vec<&str> = d.blocks.iter().flat_map(|b| b.text.lines()).collect();
    assert!(text.contains(&"Total due 3,722,400.00 IQD only"), "{text:?}");
    assert!(!open_flags(&d).iter().any(|f| f.contains("pipe_text_not_in_layer")), "{:?}", open_flags(&d));
}

/// A real PDF: its table has text, and a number under the table exists only in the page's picture.
/// What pdfium gives makes it a text page, so nothing reads that line: it needs an open flag.
#[test]
fn a_number_only_in_the_picture_of_a_text_pdf_gets_a_flag() {
    let Some(dir) = lib_dir() else {
        eprintln!("skip: pdfium not found (set PDFIUM_DIR)");
        return;
    };
    let (mut p, _) = page(5);
    for i in 0..6 {
        for y in 900..930 {
            for x in 300 + i * 26..318 + i * 26 {
                p.image.put_pixel(x, y, Luma([0]));
            }
        }
    }
    // Only the table's text goes into the PDF: the pictured number is on no word.
    let (doc, images) = convert(&[p], &opts(SourceKind::Text));
    let ex = model::exporter("pdf").expect("pdf-ocr exporter linked");
    let mut pdf_bytes = Vec::new();
    ex.export(&doc, &ExportOpts { lang: Lang::Ar, review: false, images: Some(&Pages(images)) }, &mut pdf_bytes).expect("export");
    let back = pdf::decode(&pdf_bytes, None, &dir).expect("decode");
    assert!(!back.pages[0].chars.is_empty(), "a text page, as far as the pipeline can tell");
    let (doc2, _) = convert(&back.pages, &opts(back.kind));
    let holes: Vec<_> = doc2.flags.iter().filter(|f| f.reason == "pipe_text_not_in_layer" && f.is_open()).collect();
    assert_eq!(holes.len(), 1, "flags: {:?}", open_flags(&doc2));
    assert_ne!(doc2.summary.state, model::State::Consistent);
}
