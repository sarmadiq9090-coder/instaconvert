use std::io::Read;
use std::process::Command;

use model::build::{doc, table, total};
use model::{Dir, ExportOpts, Exporter, Flag, Lang, Role, Shape};

fn parts(bytes: &[u8]) -> Vec<(String, String)> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut s = String::new();
            let _ = f.read_to_string(&mut s);
            (f.name().unwrap().to_string(), s)
        })
        .collect()
}

fn sample(rows: usize) -> model::Document {
    let mut raw: Vec<[String; 3]> = Vec::new();
    for i in 0..rows {
        let d = if i == 1 { "=HYPERLINK(\"http://x\",\"click\")".to_string() } else { format!("إيداع نقدي {i}") };
        raw.push([format!("{:02}/01/2026", i % 28 + 1), d, format!("{},000", i + 1)]);
    }
    let refs: Vec<Vec<&str>> = raw.iter().map(|r| r.iter().map(String::as_str).collect()).collect();
    let rr: Vec<&[&str]> = refs.iter().map(Vec::as_slice).collect();
    let mut tb = table("t0", Shape::TotalsOnly, &[("date", Role::Date), ("details", Role::Details), ("amount", Role::Amount)], &rr);
    tb.printed_total = Some(total("1000", "amount"));
    let mut d = doc(vec![tb]);
    d.source.name = Some("كشف تجريبي.pdf".into());
    let mut f = Flag::new("x", "tot_mismatch").at(&model::CellRef::new("t0", "r0", "amount")).arg("diff", "5");
    f.id = "f0".into();
    d.flags.push(f);
    d
}

fn export(d: &model::Document, lang: Lang) -> Vec<u8> {
    let mut out = Vec::new();
    exporter_pptx::Pptx.export(d, &ExportOpts { lang, review: true, images: None }, &mut out).unwrap();
    out
}

#[test]
fn slides_per_page_visual_order_no_fields_or_links() {
    let mut d = sample(20);
    // Rows 0..15 on page 0, the rest on page 1: page 0 needs 2 slides (14 per slide), page 1 one.
    for (i, r) in d.tables[0].rows.iter_mut().enumerate() {
        r.page = u32::from(i >= 15);
    }
    let out = export(&d, Lang::Ar);
    let ps = parts(&out);
    let slides: Vec<_> = ps.iter().filter(|(n, _)| n.starts_with("ppt/slides/slide")).collect();
    assert_eq!(slides.len(), 4, "2 slides for page 1, 1 for page 2, 1 review");
    let s1 = &ps.iter().find(|(n, _)| n == "ppt/slides/slide1.xml").unwrap().1;
    // RTL table: the amount column (last logical) is written first (leftmost visual).
    let a = s1.find("1,000").unwrap();
    let dd = s1.find("إيداع نقدي").unwrap();
    let date = s1.find("01/01/2026").unwrap();
    assert!(a < dd && dd < date, "visual order amount|details|date");
    assert!(!s1.contains(r#"<a:tblPr rtl="1""#));
    assert!(s1.contains(r#"<a:pPr algn="r" rtl="1"/>"#));
    assert!(s1.contains("FFE8B3"), "open flag shaded");
    assert!(ps.iter().any(|(_, s)| s.contains("=HYPERLINK")), "injected text is plain text");
    for (n, s) in &ps {
        assert!(!s.contains("<a:fld") && !s.contains("hlinkClick") && !s.contains("TargetMode=\"External\""), "{n}");
    }
}

#[test]
fn ltr_table_keeps_logical_order_and_empty_doc_has_a_slide() {
    let mut d = sample(2);
    d.tables[0].dir = Dir::Ltr;
    let ps = parts(&export(&d, Lang::En));
    let s1 = &ps.iter().find(|(n, _)| n == "ppt/slides/slide1.xml").unwrap().1;
    assert!(s1.find("01/01/2026").unwrap() < s1.find("1,000").unwrap());
    let empty = doc(vec![]);
    let ps = parts(&export(&empty, Lang::Ar));
    assert!(ps.iter().any(|(n, _)| n == "ppt/slides/slide1.xml"));
}

/// Opens the file with python-pptx and LibreOffice when they are installed (Linux dev
/// boxes); skipped otherwise.
#[test]
fn opens_in_python_pptx_and_libreoffice() {
    let dir = std::env::temp_dir().join(format!("ic-pptx-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("t.pptx");
    std::fs::write(&p, export(&sample(3), Lang::Ar)).unwrap();
    let py = "import sys\nfrom pptx import Presentation\np=Presentation(sys.argv[1])\ns=p.slides[0]\nt=[sh for sh in s.shapes if sh.has_table][0].table\nprint(len(p.slides), t.cell(1,0).text, '|', t.cell(1,2).text)";
    match Command::new("python3").args(["-I", "-c", py]).arg(&p).output() {
        Ok(o) if o.status.success() => {
            let s = String::from_utf8_lossy(&o.stdout);
            assert_eq!(s.trim(), "2 1,000 | 01/01/2026", "{s}");
        }
        // The Store's python3 stub on Windows answers "Python was not found": no Python either.
        Ok(o) if String::from_utf8_lossy(&o.stderr).contains("Python was not found") => eprintln!("python3 missing: skipped"),
        Ok(o) if String::from_utf8_lossy(&o.stderr).contains("No module named") => eprintln!("python-pptx missing: skipped"),
        Ok(o) => panic!("python-pptx failed: {}", String::from_utf8_lossy(&o.stderr)),
        Err(_) => eprintln!("python3 missing: skipped"),
    }
    if let Ok(o) = Command::new("soffice").args(["--headless", "--convert-to", "pdf", "--outdir"]).arg(&dir).arg(&p).env("HOME", &dir).output() {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let pdf = std::fs::read(dir.join("t.pdf")).expect("LibreOffice produced a PDF");
        assert!(pdf.starts_with(b"%PDF"));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

struct Stamp;
impl model::Images for Stamp {
    fn crop_png(&self, c: &model::CropRef) -> Option<Vec<u8>> {
        let g = image::GrayImage::from_pixel(c.bbox[2].max(1), c.bbox[3].max(1), image::Luma([120]));
        let mut out = Vec::new();
        g.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
        Some(out)
    }
    fn page_png(&self, _: u32) -> Option<Vec<u8>> {
        None
    }
}

/// A synthetic official letter with boxes (page pixels at 150 dpi, A4 = 1240×1754).
fn letter() -> model::Document {
    use model::{Block, BlockAlign, BlockKind, CropRef, Page};
    let b = |kind, text: &str, bbox: [u32; 4], align| Block { page: 0, kind, text: text.into(), bbox: Some(bbox), align, table: None, crop_ref: None };
    let tb = table("t0", Shape::NoTotal, &[("serial", Role::Serial), ("details", Role::Details)], &[&["1", "تجهيز قرطاسية"], &["2", "صيانة أجهزة"]]);
    let mut d = doc(vec![tb]);
    d.pages = vec![Page { i: 0, dpi: 150, width: 1240, height: 1754, ..Default::default() }];
    let mut t = b(BlockKind::Table, "", [120, 700, 1000, 150], BlockAlign::Start);
    t.table = Some("t0".into());
    let mut stamp = b(BlockKind::Stamp, "", [150, 1350, 260, 260], BlockAlign::End);
    stamp.crop_ref = Some(CropRef { page: 0, bbox: [150, 1350, 260, 260], sha256: None });
    d.blocks = vec![
        b(BlockKind::Letterhead, "جمهورية العراق\nوزارة التجربة", [400, 60, 440, 120], BlockAlign::Center),
        b(BlockKind::RefLine, "العدد: ٤٥/ت/٢٠٢٦", [800, 220, 340, 40], BlockAlign::Start),
        b(BlockKind::RefLine, "التاريخ: 2026/11/04", [800, 270, 340, 40], BlockAlign::Start),
        b(BlockKind::Heading, "م/ طلب تجهيز", [450, 360, 340, 50], BlockAlign::Center),
        b(BlockKind::Paragraph, "نود إعلامكم بأن اللجنة المختصة قد أنهت أعمالها.", [120, 450, 1000, 200], BlockAlign::Justify),
        t,
        b(BlockKind::Signature, "المدير العام", [150, 1250, 300, 60], BlockAlign::End),
        stamp,
    ];
    d
}

#[test]
fn letter_is_one_a4_slide_with_blocks_in_place() {
    let d = letter();
    let mut out = Vec::new();
    exporter_pptx::Pptx.export(&d, &ExportOpts { lang: Lang::Ar, review: false, images: Some(&Stamp) }, &mut out).unwrap();
    let ps = parts(&out);
    let get = |n: &str| ps.iter().find(|(k, _)| k == n).map(|x| x.1.clone()).unwrap_or_default();
    assert!(get("ppt/presentation.xml").contains(r#"<p:sldSz cx="7560000" cy="10692000"/>"#), "A4 portrait");
    assert_eq!(ps.iter().filter(|(n, _)| n.starts_with("ppt/slides/slide")).count(), 1);
    let s = get("ppt/slides/slide1.xml");
    assert!(s.contains("<p:pic>") && get("ppt/slides/_rels/slide1.xml.rels").contains("../media/image1.png"));
    assert!(ps.iter().any(|(n, _)| n == "ppt/media/image1.png"));
    let pa = |k: &str| {
        let i = s.find(k).unwrap();
        s[s[..i].rfind("<a:p>").unwrap()..i].to_string()
    };
    assert!(pa("وزارة التجربة").contains(r#"algn="ctr""#));
    assert!(pa("نود إعلامكم").contains(r#"algn="just" rtl="1""#));
    assert!(pa("المدير العام").contains(r#"algn="l""#), "end of an Arabic line is the left");
    assert!(s.contains("صيانة أجهزة"), "table in place");
    let dir = std::env::var_os("IC_TEST_OUT").map(std::path::PathBuf::from);
    if let Some(dir) = dir {
        std::fs::write(dir.join("letter.pptx"), &out).unwrap();
    }
}

/// A table placed on a letter/invoice page keeps its printed total and amount in words
/// (they were dropped: only the statement slides had them).
#[test]
fn table_on_a_letter_page_keeps_total_and_words() {
    use model::{PrintedTotal, build::total};
    let mut d = letter();
    d.tables[0].printed_total = Some(total("1,500,000", "details"));
    d.tables[0].words =
        Some(PrintedTotal { raw: "فقط مليون وخمسمائة ألف دينار لا غير".into(), minor: None, scale: 0, col: None, crop_ref: None });
    let mut out = Vec::new();
    exporter_pptx::Pptx.export(&d, &ExportOpts { lang: Lang::Ar, review: false, images: None }, &mut out).unwrap();
    let s = parts(&out).into_iter().find(|(k, _)| k == "ppt/slides/slide1.xml").unwrap().1;
    let (tbl, tot, words) = (s.find("صيانة أجهزة").unwrap(), s.find("1,500,000").expect("printed total"), s.find("مليون وخمسمائة").expect("words"));
    assert!(tbl < tot && tot < words, "under the table, in order");
}

/// Info notes read "Note" on the Review slide and are not shaded as open.
#[test]
fn info_notes_are_notes() {
    let mut d = sample(3);
    let mut n = Flag::new("numbers", "num_sep_default").on_table("t0").info();
    n.id = "f9".into();
    d.flags.push(n);
    let ps = parts(&export(&d, Lang::En));
    let review = ps.iter().map(|(_, x)| x.as_str()).find(|x| x.contains(">Note<")).expect("a Note on the review slide");
    assert!(review.contains(&model::walk::t("st_open", Lang::En)), "the real flag stays open");
}

/// With the Review option off a fix still shows its original on a Review slide; a document with
/// no fix gets no such slide.
#[test]
fn review_off_keeps_the_original_of_a_fix() {
    let all = |d: &model::Document| {
        let mut out = Vec::new();
        exporter_pptx::Pptx.export(d, &ExportOpts { lang: Lang::En, review: false, images: None }, &mut out).unwrap();
        parts(&out).into_iter().filter(|(k, _)| k.starts_with("ppt/slides/slide")).map(|(_, v)| v).collect::<Vec<_>>()
    };
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["25,000"], &["31,000"]])]);
    assert_eq!(all(&d).len(), 1);
    model::user_edit(&mut d, "t0/r0/a", "26,000".into(), model::Value::Money { minor: "26000".into(), scale: 0 }).unwrap();
    let slides = all(&d);
    assert_eq!(slides.len(), 2, "one more slide");
    assert!(slides[0].contains(">26,000<") && !slides[0].contains(">25,000<"));
    assert!(slides[1].contains(">25,000<") && slides[1].contains(">26,000<"), "{}", slides[1]);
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

/// The fix is in the slide's text, highlighted like a fixed cell; the original is on a Review slide.
#[test]
fn a_fixed_word_is_highlighted_in_the_text() {
    let d = letter_with_word_fix();
    for review in [true, false] {
        let mut out = Vec::new();
        exporter_pptx::Pptx.export(&d, &ExportOpts { lang: Lang::En, review, images: None }, &mut out).unwrap();
        let slides: Vec<String> = parts(&out).into_iter().filter(|(k, _)| k.starts_with("ppt/slides/slide")).map(|(_, v)| v).collect();
        assert!(slides[0].contains(r#"<a:highlight><a:srgbClr val="D9F2EF"/></a:highlight>"#), "{}", slides[0]);
        assert!(slides[0].contains(">160<"), "{}", slides[0]);
        assert!(slides[1].contains(">150<") && slides[1].contains(">160<") && slides[1].contains("Word on page 1"), "{}", slides[1]);
    }
}

/// With nothing else to carry it, the last page of a letter says how much is open.
#[test]
fn a_letter_slide_gives_the_open_count() {
    let mut d = letter_with_word_fix();
    d.summary.open = 2;
    d.summary.match_bar = "mb_open".into();
    let mut out = Vec::new();
    exporter_pptx::Pptx.export(&d, &ExportOpts { lang: Lang::En, review: false, images: None }, &mut out).unwrap();
    let slides: Vec<String> = parts(&out).into_iter().filter(|(k, _)| k.starts_with("ppt/slides/slide")).map(|(_, v)| v).collect();
    assert!(slides[0].contains("2 flags need review"), "{}", slides[0]);
}
